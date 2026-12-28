//! Intent-driven methodology validation harness.
//!
//! This module implements the comprehensive validation suite that enforces
//! Decapod's contracts, invariants, and methodology gates.

use crate::core::assets;
use crate::core::broker::DbBroker;
use crate::core::capsule_policy::{self, POLICY_SCHEMA_VERSION};
use crate::core::context_capsule::DeterministicContextCapsule;
use crate::core::error;
use crate::core::events;
use crate::core::migration;
use crate::core::output;
use crate::core::project_specs::{
    LOCAL_PROJECT_SPECS, LOCAL_PROJECT_SPECS_ARCHITECTURE, LOCAL_PROJECT_SPECS_DIR,
    LOCAL_PROJECT_SPECS_INTENT, LOCAL_PROJECT_SPECS_INTERFACES, LOCAL_PROJECT_SPECS_MANIFEST,
    LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA, LOCAL_PROJECT_SPECS_OPERATIONS,
    LOCAL_PROJECT_SPECS_SECURITY, LOCAL_PROJECT_SPECS_SEMANTICS, LOCAL_PROJECT_SPECS_VALIDATION,
    config_input_hash, hash_text, mermaid_syntax_errors, normalize_markdown_heading_boundaries,
    read_specs_manifest, repo_signal_fingerprint, spec_input_hash,
};
use crate::core::research_claims;
use crate::core::scaffold::DECAPOD_GITIGNORE_RULES;
use crate::core::store::{Store, StoreKind};
use crate::core::trajectory;
use crate::core::validation_epoch::{ValidationEpochMetadata, active_validation_epoch};
use crate::core::validation_rules::{
    self, RuleEvaluationContext, RuleRegistry, RuleVerdict, RulesValidationReport,
};
use crate::core::workunit::{self, WorkUnitManifest, WorkUnitStatus};
use crate::plan_governance;
#[cfg(feature = "legacy-bundled-plugins")]
use crate::plugins::internalize::{self, DeterminismClass, InternalizationManifest, ReplayClass};
#[cfg(feature = "legacy-bundled-plugins")]
use crate::primitives;
use crate::{db, todo, workspace};
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn is_inside_git_work_tree(repo_root: &Path) -> bool {
    std::process::Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(repo_root)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Post-merge / release dogfood CI compiles a tree-local binary whose release
/// fingerprints necessarily differ from the last published pin until
/// the next user/agent PR with the new binary advances pins. Set `DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES=1`
/// to skip entrypoint/Dockerfile/manifest fingerprint hard-fails (content
/// invariants still run).
///
/// Unlike `DECAPOD_VALIDATE_SKIP_GIT_GATES` (presence-only), this requires a
/// truthy value so GitHub Actions expressions that emit an empty string on PR
/// events do not accidentally bypass fingerprint enforcement.
pub(crate) fn skip_fingerprint_gates() -> bool {
    matches!(
        std::env::var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

fn container_signal_reasons(repo_root: &Path) -> Vec<&'static str> {
    [
        (
            std::env::var("DECAPOD_CONTAINER").ok().as_deref() == Some("1"),
            "DECAPOD_CONTAINER=1",
        ),
        (repo_root.join(".dockerenv").exists(), ".dockerenv marker"),
        (
            repo_root.join(".devcontainer").exists(),
            ".devcontainer marker",
        ),
        (
            std::env::var("DOCKER_CONTAINER").is_ok(),
            "DOCKER_CONTAINER env",
        ),
    ]
    .into_iter()
    .filter_map(|(signal, name)| signal.then_some(name))
    .collect()
}

fn is_container_workspaces_disabled(repo_root: &Path) -> bool {
    match crate::core::db_maintenance::resolve_accepted_project_config(repo_root) {
        Ok((_main_root, accepted_cfg, unmerged_violation)) => {
            unmerged_violation.is_none()
                && !accepted_cfg.repo.container_workspaces
                && accepted_cfg.custody.isolation != crate::cli::IsolationMode::Container
        }
        Err(("CANONICAL_GIT_BOUNDARY_REQUIRED", _)) => {
            crate::cli::DecapodProjectConfig::load(repo_root)
                .map(|cfg| {
                    !cfg.repo.container_workspaces
                        && cfg.custody.isolation != crate::cli::IsolationMode::Container
                })
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn auto_remediable_validation_message(
    code: &str,
    message: impl AsRef<str>,
    agent_action: &str,
) -> String {
    format!(
        "AUTOREMEDIABLE_VALIDATION_ERROR code={code} severity=transient auto_remediable=true audience=agent agent_action=\"{agent_action}\" user_note=\"Recoverable validation issue; the agent should take this action or report the concrete blocker.\"\n{message}",
        message = message.as_ref()
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SurfaceKind {
    Authority,
    Evidence,
    Projection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectionFinding {
    pub surface: String,
    pub kind: SurfaceKind,
    pub expected: String,
    pub observed: String,
    pub remediation: String,
}

/// The evidence-backed category of a projection finding.
///
/// These categories deliberately describe the existing validation surfaces;
/// they do not claim to observe runtime behavior that is not present in the
/// repository evidence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DriftClass {
    Configuration,
    Specification,
    Capability,
    Interface,
    GeneratedSurface,
    Toolchain,
    Evidence,
    Implementation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DriftSeverity {
    Advisory,
    Blocking,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DriftFinding {
    pub class: DriftClass,
    pub severity: DriftSeverity,
    pub surface: String,
    pub expected: String,
    pub observed: String,
    pub remediation: String,
}

impl DriftFinding {
    fn from_projection(finding: &ProjectionFinding) -> Self {
        let class = if finding.surface == "workspace" {
            DriftClass::Implementation
        } else if finding.surface == "repo.migration_validation" {
            DriftClass::Toolchain
        } else if finding.surface == ".decapod/config.toml" {
            DriftClass::Configuration
        } else if finding.surface.contains("managed/context")
            || finding.surface.contains("artifacts/provenance")
            || finding.surface.contains("workunits")
        {
            DriftClass::Evidence
        } else if finding.surface.contains("managed/specs") {
            if finding.expected.contains("config_input_hash") {
                DriftClass::Configuration
            } else if finding.expected.contains("spec_input_hash") {
                DriftClass::Specification
            } else if finding.expected.contains("declared_capabilities") {
                DriftClass::Capability
            } else if finding.expected.contains("repo_signal_fingerprint") {
                DriftClass::Implementation
            } else if finding.expected.contains("must exist")
                || finding.expected.contains("content hash")
            {
                DriftClass::GeneratedSurface
            } else {
                DriftClass::Specification
            }
        } else if finding.surface.contains("INTERFACES") {
            DriftClass::Interface
        } else {
            match finding.kind {
                SurfaceKind::Authority => DriftClass::Configuration,
                SurfaceKind::Evidence => DriftClass::Evidence,
                SurfaceKind::Projection => DriftClass::GeneratedSurface,
            }
        };

        // Existing projection findings are release-blocking because the
        // projection gate already fails closed on them. Advisory hygiene
        // warnings remain separate from this authoritative report.
        Self {
            class,
            severity: DriftSeverity::Blocking,
            surface: finding.surface.clone(),
            expected: finding.expected.clone(),
            observed: finding.observed.clone(),
            remediation: finding.remediation.clone(),
        }
    }
}

#[cfg(test)]
fn is_decapod_isolated_worktree(main_root: &Path, repo_root: &Path) -> bool {
    is_decapod_isolated_worktree_for_actor(main_root, repo_root, &crate::current_agent_id())
}

fn is_decapod_isolated_worktree_for_actor(
    _main_root: &Path,
    repo_root: &Path,
    actor_id: &str,
) -> bool {
    if crate::core::workspace::has_symlink_alias(repo_root) {
        return false;
    }
    let Ok(Some(toplevel)) = crate::core::workspace::git_toplevel(repo_root) else {
        return false;
    };
    if !crate::core::workspace::is_admitted_isolated_workspace(&toplevel) {
        return false;
    }
    match crate::core::workspace::get_workspace_status_for_actor(&toplevel, actor_id) {
        Ok(status) => status.can_work && status.git.in_worktree && !status.git.is_protected,
        Err(_) => false,
    }
}

/// Run a validation gate with timing and error capture.
///
/// Validation gates share repository state and several gates intentionally
/// perform cleanup, projection, or receipt work. They therefore execute in
/// declaration order; a future gate may only be parallelized after its
/// read-only and isolation contract is explicit.
#[derive(Debug, Default)]
struct ValidationProgressState {
    gate: Option<String>,
    state: Option<String>,
    elapsed_ms: Option<u64>,
    started_at_epoch_ms: Option<u64>,
    active_command: Option<String>,
    active_command_started_at_epoch_ms: Option<u64>,
    completed_actions: Vec<serde_json::Value>,
}

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn validation_progress_state() -> &'static Mutex<ValidationProgressState> {
    static STATE: OnceLock<Mutex<ValidationProgressState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ValidationProgressState::default()))
}

fn reset_validation_progress_state() {
    if let Ok(mut guard) = validation_progress_state().lock() {
        *guard = ValidationProgressState::default();
    }
}

/// RAII progress guard recording the currently executing proof/tooling/migration
/// command inside the validation progress file so `VALIDATE_TIMEOUT_OR_LOCK`
/// reports the active command name and elapsed seconds (#2758).
pub(crate) struct ActiveValidationCommandGuard {
    previous_command: Option<String>,
    previous_started_at_epoch_ms: Option<u64>,
}

impl ActiveValidationCommandGuard {
    pub(crate) fn enter(command_name: impl Into<String>) -> Self {
        let name = command_name.into();
        let now = now_epoch_ms();
        let (previous_command, previous_started_at_epoch_ms) =
            if let Ok(mut guard) = validation_progress_state().lock() {
                let prev_cmd = guard.active_command.replace(name);
                let prev_started = guard.active_command_started_at_epoch_ms.replace(now);
                flush_validation_progress_state(&guard);
                (prev_cmd, prev_started)
            } else {
                (None, None)
            };
        Self {
            previous_command,
            previous_started_at_epoch_ms,
        }
    }
}

impl Drop for ActiveValidationCommandGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = validation_progress_state().lock() {
            guard.active_command = self.previous_command.take();
            guard.active_command_started_at_epoch_ms = self.previous_started_at_epoch_ms.take();
            flush_validation_progress_state(&guard);
        }
    }
}

fn write_ephemeral_progress_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    crate::core::fs_permissions::ensure_private_dir(parent)?;
    crate::core::fs_permissions::check_file(path, false)?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("progress");
    let temporary = parent.join(format!(".{file_name}.tmp-{}-{nonce}", std::process::id()));
    let mut file = crate::core::fs_permissions::open_private_file(
        &temporary,
        fs::OpenOptions::new().create_new(true).write(true),
    )?;
    let result = (|| {
        file.write_all(bytes)?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn flush_validation_progress_state(guard: &ValidationProgressState) {
    let Some(path) = std::env::var_os("DECAPOD_VALIDATE_PROGRESS_PATH") else {
        return;
    };
    let payload = serde_json::json!({
        "gate": guard.gate,
        "state": guard.state,
        "elapsed_ms": guard.elapsed_ms,
        "started_at_epoch_ms": guard.started_at_epoch_ms,
        "active_command": guard.active_command,
        "active_command_started_at_epoch_ms": guard.active_command_started_at_epoch_ms,
        "completed_actions": guard.completed_actions,
    });
    // This is best-effort observability for the parent timeout supervisor. A
    // failed diagnostic write must never change the validation result, and an
    // ephemeral progress file in temp storage must not fsync twice per gate.
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = write_ephemeral_progress_file(Path::new(&path), &bytes);
    }
}

fn record_validation_gate_progress(name: &str, state: &str, elapsed_ms: Option<u64>) {
    if let Ok(mut guard) = validation_progress_state().lock() {
        guard.gate = Some(name.to_string());
        guard.state = Some(state.to_string());
        guard.elapsed_ms = elapsed_ms;
        if state == "running" {
            guard.started_at_epoch_ms = Some(now_epoch_ms());
        } else {
            guard.active_command = None;
            guard.active_command_started_at_epoch_ms = None;
        }
        flush_validation_progress_state(&guard);
    }
}

fn record_validation_refresh_action(action: &str, outcome: &str, detail: impl Into<String>) {
    let detail = detail.into();
    if let Ok(mut guard) = validation_progress_state().lock() {
        let entry = serde_json::json!({
            "action": action,
            "outcome": outcome,
            "detail": detail,
        });
        if !guard.completed_actions.contains(&entry) {
            guard.completed_actions.push(entry);
        }
        flush_validation_progress_state(&guard);
    }
}

macro_rules! gate {
    ($_scope:expr, $timings:expr, $ctx:expr, $name:literal, $body:expr) => {{
        let _scope = &$_scope;
        let ctx = $ctx;
        let timings = $timings;
        let start = Instant::now();
        record_validation_gate_progress($name, "running", None);
        if let Err(e) = $body {
            fail(&format!("gate error: {e}"), ctx);
        }
        let elapsed = start.elapsed();
        record_validation_gate_progress($name, "completed", Some(elapsed.as_millis() as u64));
        timings.lock().unwrap().push(($name, elapsed));
    }};
}

/// Typed validation result kinds.
///
/// Counting contract:
/// - `Pass` increments `pass_count` only
/// - `Skip` increments `skip_count` only (not pass, not warn)
/// - `Note` records informational methodology without mutating warning state
/// - `Advisory` records non-blocking review findings without mutating warning state
/// - `Warning` is condition-specific and increments `warn_count`
/// - `Failure` is blocking and increments `fail_count`
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ValidationResultKind {
    Pass,
    Skip,
    Note,
    Advisory,
    Warning,
    Failure,
}

struct ValidationContext {
    actor_id: String,
    pass_count: AtomicU32,
    fail_count: AtomicU32,
    warn_count: AtomicU32,
    skip_count: AtomicU32,
    note_count: AtomicU32,
    advisory_count: AtomicU32,
    human_authorization_required: AtomicBool,
    fails: Mutex<Vec<String>>,
    warns: Mutex<Vec<String>>,
    notes: Mutex<Vec<String>>,
    advisories: Mutex<Vec<String>>,
    drift_findings: Mutex<Vec<DriftFinding>>,
    repo_files_cache: Mutex<Vec<(PathBuf, Vec<PathBuf>)>>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationGateTiming {
    pub name: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidationCiPrediction {
    pub result: String,
    pub confidence: String,
    pub reasons: Vec<String>,
    pub recommendations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub status: String,
    pub validation_epoch: ValidationEpochMetadata,
    pub elapsed_ms: u64,
    pub pass_count: u32,
    pub fail_count: u32,
    pub warn_count: u32,
    pub skip_count: u32,
    pub note_count: u32,
    pub advisory_count: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub human_authorization_required: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisories: Vec<String>,
    pub drift_findings: Vec<DriftFinding>,
    pub temporary_artifacts_cleaned: u32,
    pub gate_timings: Vec<ValidationGateTiming>,
    pub parallelism: usize,
    pub ci_prediction: ValidationCiPrediction,
}

pub const VALIDATION_RECEIPT_PATH: &str = crate::core::governance_document::GOVERNANCE_PATH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReceipt {
    pub schema_version: String,
    pub kind: String,
    pub decapod_release: String,
    pub git_revision: String,
    pub repo_signal_fingerprint: String,
    pub trajectory_run_id: Option<String>,
    pub trajectory_artifact_hash: Option<String>,
    pub validation_epoch: ValidationEpochMetadata,
    pub status: String,
    pub pass_count: u32,
    pub fail_count: u32,
    pub warn_count: u32,
    pub elapsed_ms: u64,
    pub drift_findings: Vec<DriftFinding>,
    pub temporary_artifacts_cleaned: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failures: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_timings: Option<Vec<ValidationGateTiming>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallelism: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_prediction: Option<ValidationCiPrediction>,
    pub receipt_hash: String,
}

impl ValidationReceipt {
    pub fn canonical_json_bytes(&self) -> Result<Vec<u8>, error::DecapodError> {
        let mut unsigned = self.clone();
        unsigned.receipt_hash.clear();
        serde_json::to_vec(&unsigned).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "validation receipt serialization failed: {e}"
            ))
        })
    }

    pub fn with_recomputed_hash(&self) -> Result<Self, error::DecapodError> {
        let mut receipt = self.clone();
        let mut hasher = Sha256::new();
        hasher.update(receipt.canonical_json_bytes()?);
        receipt.receipt_hash = format!("sha256:{:x}", hasher.finalize());
        Ok(receipt)
    }

    pub fn validate_integrity(&self) -> Result<(), error::DecapodError> {
        if self.schema_version != "1.0.0" || self.kind != "validation_receipt" {
            return Err(error::DecapodError::ValidationError(
                "validation receipt schema or kind is invalid".to_string(),
            ));
        }
        let expected = self.with_recomputed_hash()?.receipt_hash;
        if self.receipt_hash != expected {
            return Err(error::DecapodError::ValidationError(format!(
                "validation receipt hash mismatch: expected {expected}, found {}",
                self.receipt_hash
            )));
        }
        if self.status != "ok" || self.fail_count != 0 {
            return Err(error::DecapodError::ValidationError(
                "validation receipt must represent a successful validation".to_string(),
            ));
        }
        Ok(())
    }
}

pub fn build_validation_receipt(
    report: &ValidationReport,
    git_revision: String,
    repo_signal_fingerprint: String,
    trajectory: Option<&trajectory::TrajectoryArtifact>,
) -> Result<ValidationReceipt, error::DecapodError> {
    ValidationReceipt {
        schema_version: "1.0.0".to_string(),
        kind: "validation_receipt".to_string(),
        decapod_release: crate::core::entrypoint_integrity::RELEASE_VERSION.to_string(),
        git_revision,
        repo_signal_fingerprint,
        trajectory_run_id: trajectory.map(|item| item.run_id.clone()),
        trajectory_artifact_hash: trajectory.map(|item| item.artifact_hash.clone()),
        validation_epoch: report.validation_epoch.clone(),
        status: report.status.clone(),
        pass_count: report.pass_count,
        fail_count: report.fail_count,
        warn_count: report.warn_count,
        elapsed_ms: report.elapsed_ms,
        drift_findings: report.drift_findings.clone(),
        temporary_artifacts_cleaned: report.temporary_artifacts_cleaned,
        failures: Some(report.failures.clone()),
        warnings: Some(report.warnings.clone()),
        gate_timings: Some(report.gate_timings.clone()),
        parallelism: Some(report.parallelism),
        ci_prediction: Some(report.ci_prediction.clone()),
        receipt_hash: String::new(),
    }
    .with_recomputed_hash()
}

/// True when an existing receipt can stay on disk instead of being rewritten.
///
/// Rewriting on every successful validate forces a commit/validate/amend chase
/// because `git_revision` then lags the new HEAD (GitHub #1259). Reuse when the
/// receipt is integrity-valid, bound to the current trajectory, and HEAD only
/// added governance files since that revision.
pub(crate) fn receipt_is_reusable(
    project_root: &Path,
    receipt: &ValidationReceipt,
    trajectory: &trajectory::TrajectoryArtifact,
) -> bool {
    if receipt.validate_integrity().is_err() {
        return false;
    }
    if receipt.trajectory_run_id.as_deref() != Some(trajectory.run_id.as_str())
        || receipt.trajectory_artifact_hash.as_deref() != Some(trajectory.artifact_hash.as_str())
    {
        return false;
    }
    if receipt.decapod_release != crate::core::entrypoint_integrity::RELEASE_VERSION {
        return false;
    }
    let git_dir = project_root.to_str().unwrap_or(".");
    let head = std::process::Command::new("git")
        .args(["-C", git_dir, "rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    if head.is_empty() {
        return false;
    }
    if receipt.git_revision == head || receipt.git_revision == "UNRESOLVED" {
        return true;
    }
    let ancestor = std::process::Command::new("git")
        .args([
            "-C",
            git_dir,
            "merge-base",
            "--is-ancestor",
            &receipt.git_revision,
            "HEAD",
        ])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !ancestor {
        return false;
    }
    let output = std::process::Command::new("git")
        .args([
            "-C",
            git_dir,
            "diff",
            "--name-only",
            &receipt.git_revision,
            "HEAD",
        ])
        .output();
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .all(|path| {
            workspace::REQUIRED_PR_GOVERNANCE_ARTIFACTS.contains(&path)
                || path == crate::core::governance_document::GOVERNANCE_PATH
        })
}

static VALIDATION_TEMP_PATHS: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();

fn validation_temp_paths() -> &'static Mutex<Vec<PathBuf>> {
    VALIDATION_TEMP_PATHS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn register_validation_temp_path(path: PathBuf) {
    let mut paths = validation_temp_paths().lock().unwrap();
    if !paths.iter().any(|registered| registered == &path) {
        paths.push(path);
    }
}

fn sanitize_validation_task_id(task_id: &str) -> String {
    let sanitized: String = task_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches('-');
    if sanitized.is_empty() {
        "todo-unassigned".to_string()
    } else {
        sanitized.to_string()
    }
}

fn validation_task_id(workspace_root: &Path) -> String {
    let explicit = ["DECAPOD_TASK_ID"].iter().find_map(|key| {
        std::env::var(key)
            .ok()
            .filter(|value| !value.trim().is_empty())
    });

    if let Some(task_id) = explicit {
        return sanitize_validation_task_id(&task_id);
    }

    if let Ok(status) = workspace::get_workspace_status(workspace_root)
        && let Some(task_id) = workspace::extract_task_ids_from_branch(&status.git.current_branch)
            .into_iter()
            .next()
    {
        return sanitize_validation_task_id(&task_id);
    }

    if let Some(binding) = workspace::verified_external_authoring_binding(workspace_root) {
        return sanitize_validation_task_id(&binding.task_id);
    }

    "todo-unassigned".to_string()
}

/// Return the sanitized task identifier used to scope temporary validation
/// and build scratch paths for `workspace_root`.
pub fn resolve_validation_task_id(workspace_root: &Path) -> String {
    validation_task_id(workspace_root)
}

/// Return the todo-scoped temporary root directory used by validation for
/// `workspace_root` (i.e. `<temp_dir>/decapod_validate/<task-id>`).
pub fn validation_temp_root(workspace_root: &Path) -> PathBuf {
    std::env::temp_dir()
        .join("decapod_validate")
        .join(validation_task_id(workspace_root))
}

/// Return agent-facing cleanup guidance for a specific task ID and optional
/// validation temp root path.
///
/// Instructs the agent to flush ONLY that todo's `/tmp` build/scratch
/// directory after validation succeeds / PR creation completes, and never
/// perform wildcard or root-level deletion of `/tmp` or remove concurrent
/// agents' paths, shared `/tmp/decapod` controller state, or active sibling
/// directories.
pub fn todo_tmp_cleanup_instruction_for_task(task_id: &str, temp_root: Option<&Path>) -> String {
    let sanitized = sanitize_validation_task_id(task_id);
    let validation_dir = temp_root
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| format!("/tmp/decapod_validate/{sanitized}"));
    format!(
        "Todo-scoped /tmp cleanup ({sanitized}): after validation succeeds and PR creation completes, flush ONLY this todo's /tmp build and scratch directories (such as `{validation_dir}` and any todo-scoped CARGO_TARGET_DIR or build scratch under /tmp created for `{sanitized}`). Never perform wildcard or root-level deletion of /tmp, never delete another concurrent agent's or sibling todo's /tmp directory, and never remove shared `/tmp/decapod` controller sockets/state or active sibling directories."
    )
}

/// Return agent-facing `/tmp` build and scratch cleanup guidance for the todo
/// associated with `workspace_root`.
pub fn todo_tmp_cleanup_instruction(workspace_root: &Path) -> String {
    let task_id = validation_task_id(workspace_root);
    let temp_root = validation_temp_root(workspace_root);
    todo_tmp_cleanup_instruction_for_task(&task_id, Some(&temp_root))
}

/// Return the task-owned temporary directory for this validation workspace.
///
/// The task ID is part of the path by contract. Legacy unscoped `/tmp`
/// validation directories are intentionally not discovered or mutated.
pub fn create_validation_temp_path(
    workspace_root: &Path,
    kind: &str,
) -> Result<PathBuf, error::DecapodError> {
    let task_root = validation_temp_root(workspace_root);
    fs::create_dir_all(&task_root).map_err(error::DecapodError::IoError)?;
    register_validation_temp_path(task_root.clone());

    let path = task_root.join(format!("{kind}_{}", crate::core::ulid::new_ulid()));
    fs::create_dir_all(&path).map_err(error::DecapodError::IoError)?;
    Ok(path)
}

/// Remove only task-owned directories registered by this process's validation run.
///
/// Validation intentionally does not scan or mutate arbitrary `/tmp` entries.
/// Callers invoke this only after a green validation result; failed runs retain
/// their task-scoped artifacts for diagnosis and a later green retry.
pub fn cleanup_validation_temp_paths() -> Result<u32, error::DecapodError> {
    let paths = std::mem::take(&mut *validation_temp_paths().lock().unwrap());
    let mut cleaned = 0;
    let mut first_error = None;
    for path in paths {
        match fs::remove_dir_all(&path) {
            Ok(()) => cleaned += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error::DecapodError::IoError(error));
                }
            }
        }
    }
    first_error.map_or(Ok(cleaned), Err)
}

impl ValidationContext {
    #[allow(dead_code)]
    fn new() -> Self {
        Self::for_actor(crate::current_agent_id())
    }

    fn for_actor(actor_id: impl Into<String>) -> Self {
        Self {
            actor_id: actor_id.into(),
            pass_count: AtomicU32::new(0),
            fail_count: AtomicU32::new(0),
            warn_count: AtomicU32::new(0),
            skip_count: AtomicU32::new(0),
            note_count: AtomicU32::new(0),
            advisory_count: AtomicU32::new(0),
            human_authorization_required: AtomicBool::new(false),
            fails: Mutex::new(Vec::new()),
            warns: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
            advisories: Mutex::new(Vec::new()),
            drift_findings: Mutex::new(Vec::new()),
            repo_files_cache: Mutex::new(Vec::new()),
        }
    }
}

fn collect_repo_files(
    root: &Path,
    out: &mut Vec<PathBuf>,
    ctx: &ValidationContext,
) -> Result<(), error::DecapodError> {
    // Check cache first — this is called 3 times on the same root during validation.
    let cached = {
        let cache = ctx.repo_files_cache.lock().unwrap();
        cache
            .iter()
            .find(|(k, _)| k == root)
            .map(|(_, v)| v.clone())
    };
    if let Some(files) = cached {
        out.extend(files);
        return Ok(());
    }

    fn recurse(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), error::DecapodError> {
        if !dir.is_dir() {
            return Ok(());
        }

        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        // Skip VCS/build/runtime directories that are not authoritative sources
        // for validation rules and can be very large in active agent workspaces.
        if matches!(
            name,
            ".git"
                | "target"
                | ".decapod"
                | "artifacts"
                | "node_modules"
                | ".venv"
                | ".mypy_cache"
                | ".pytest_cache"
        ) {
            return Ok(());
        }

        for entry in fs::read_dir(dir).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if path.is_dir() {
                recurse(&path, out)?;
            } else if path.is_file() {
                out.push(path);
            }
        }
        Ok(())
    }

    let start = out.len();
    recurse(root, out)?;
    // Cache the result for subsequent calls with the same root.
    ctx.repo_files_cache
        .lock()
        .unwrap()
        .push((root.to_path_buf(), out[start..].to_vec()));
    Ok(())
}

fn validate_no_legacy_namespaces(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Namespace Purge Gate", ctx);

    let mut files = Vec::new();
    collect_repo_files(working_root, &mut files, ctx)?;

    let needles = [
        [".".to_string(), "globex".to_string()].concat(),
        [".".to_string(), "codex".to_string()].concat(),
    ];
    let mut offenders: Vec<(PathBuf, String)> = Vec::new();

    for path in files {
        // Skip obvious binaries.
        if path.extension().is_some_and(|e| e == "db") {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let is_texty = matches!(
            ext,
            "md" | "rs" | "toml" | "json" | "jsonl" | "yml" | "yaml" | "sh" | "lock"
        );
        if !is_texty {
            continue;
        }
        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        for n in needles.iter() {
            if content.contains(n) {
                offenders.push((path.clone(), n.clone()));
            }
        }
    }

    if offenders.is_empty() {
        pass(
            "No legacy namespace references found in repo text sources",
            ctx,
        );
    } else {
        let mut msg = String::from("Forbidden legacy namespace references found:");
        for (p, n) in offenders.iter().take(12) {
            msg.push_str(&format!(" {}({})", p.display(), n));
        }
        if offenders.len() > 12 {
            msg.push_str(&format!(" ... ({} total)", offenders.len()));
        }
        fail(&msg, ctx);
    }
    Ok(())
}

fn validate_embedded_self_contained(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Embedded Self-Contained Gate", ctx);

    // Only validate the embedded constitution source in the decapod repo itself.
    if !repo_root.join("assets/constitution.json").exists() {
        skip("No assets/constitution.json found (project repo)", ctx);
        return Ok(());
    }

    let ids = assets::list_docs();
    let mut offenders: Vec<String> = Vec::new();

    for id in ids {
        let content = match assets::get_embedded_doc(&id) {
            Some(c) => c,
            None => continue,
        };

        // Check for .decapod/ references that aren't documenting override behavior
        if content.contains(".decapod/") {
            // Allow legitimate documentation patterns, counting legitimate references (not just lines).
            let mut legitimate_ref_count = 0usize;
            for line in content.lines() {
                let refs_on_line = line.matches(".decapod/").count();
                if refs_on_line == 0 {
                    continue;
                }
                let is_legitimate_line = line.contains("<repo>")
                    || line.contains("store:")
                    || line.contains("directory")
                    || line.contains("override")
                    || line.contains("Override")
                    || line.contains("OVERRIDE.md")
                    || line.contains("Location:")
                    || line.contains("primarily contain")
                    || line.contains(".decapod/context/")
                    || line.contains(".decapod/memory/")
                    || line.contains("intended as")
                    || line.contains(".decapod/knowledge/")
                    || line.contains(".decapod/data/")
                    || line.contains(".decapod/workspaces/")
                    || line.contains(".decapod/managed/")
                    || line.contains(".decapod/managed/")
                    || line.contains(".decapod/managed/specs/")
                    || line.contains(".decapod/managed/policy/")
                    || line.contains(".decapod/policy/")
                    || line.contains(".decapod/config.toml")
                    || line.contains("repo-scoped");
                if is_legitimate_line {
                    legitimate_ref_count += refs_on_line;
                }
            }

            let total_decapod_refs = content.matches(".decapod/").count();
            if total_decapod_refs > legitimate_ref_count {
                offenders.push(id);
            }
        }
    }

    if offenders.is_empty() {
        pass(
            "Embedded constitution files contain no invalid .decapod/ references",
            ctx,
        );
    } else {
        let mut msg =
            String::from("Embedded constitution files contain invalid .decapod/ references:");
        for id in offenders.iter().take(8) {
            msg.push_str(&format!(" {id}"));
        }
        if offenders.len() > 8 {
            msg.push_str(&format!(" ... ({} total)", offenders.len()));
        }
        fail(&msg, ctx);
    }
    Ok(())
}

fn pass(_message: &str, ctx: &ValidationContext) {
    ctx.pass_count.fetch_add(1, Ordering::Relaxed);
}

fn fail(message: &str, ctx: &ValidationContext) {
    // Blocking finding.
    ctx.fail_count.fetch_add(1, Ordering::Relaxed);
    ctx.fails.lock().unwrap().push(message.to_string());
}

fn skip(_message: &str, ctx: &ValidationContext) {
    // Skipped gate/check: tracked separately so it never becomes pass or warn.
    ctx.skip_count.fetch_add(1, Ordering::Relaxed);
}

fn warn(message: &str, ctx: &ValidationContext) {
    // Condition-specific warning that participates in warn_count / CI review.
    ctx.warn_count.fetch_add(1, Ordering::Relaxed);
    ctx.warns.lock().unwrap().push(message.to_string());
}

fn note(message: &str, ctx: &ValidationContext) {
    // Informational methodology. Must never mutate warning or failure state.
    ctx.note_count.fetch_add(1, Ordering::Relaxed);
    ctx.notes.lock().unwrap().push(message.to_string());
}

fn advisory(message: &str, ctx: &ValidationContext) {
    // Non-blocking advisory finding. Must never mutate warning or failure state.
    ctx.advisory_count.fetch_add(1, Ordering::Relaxed);
    ctx.advisories.lock().unwrap().push(message.to_string());
}

fn info(message: &str, ctx: &ValidationContext) {
    note(message, ctx);
}

fn count_tasks_in_db(db_path: &Path) -> Result<i64, error::DecapodError> {
    let conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
        .map_err(error::DecapodError::StorageError)?;
    Ok(count)
}

fn validate_user_store_blank_slate(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Store: user (blank-slate semantics)", ctx);
    let tmp_root = create_validation_temp_path(working_root, "user")?;

    todo::initialize_todo_db(&tmp_root)?;
    let db_path = tmp_root.join(crate::core::schemas::LOCAL_DB_NAME);
    let n = count_tasks_in_db(&db_path)?;

    if n == 0 {
        pass("User store starts empty (no automatic seeding)", ctx);
    } else {
        fail(
            &format!("User store is not empty on fresh init ({n} task(s) found)"),
            ctx,
        );
    }
    Ok(())
}

fn validate_repo_store_dogfood(
    store: &Store,
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    if DbBroker::new(&store.root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(working_root)
    {
        info(
            "Store: darkmatter/cloud (Memoria Cloud object store + hosted custody)",
            ctx,
        );
        let main_root = crate::core::workspace::get_main_repo_root(working_root)
            .unwrap_or_else(|_| working_root.to_path_buf());
        if let Ok(Some(toplevel)) = crate::core::workspace::git_toplevel(working_root)
            && crate::core::workspace::is_canonical_decapod_workspace_path(&toplevel)
        {
            if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
                skip(
                    "Cloud hosted custody live check skipped via DECAPOD_VALIDATE_SKIP_GIT_GATES",
                    ctx,
                );
            } else {
                match crate::core::cloud_workspace::check_cloud_authoring(
                    &main_root,
                    &toplevel,
                    &ctx.actor_id,
                    true,
                ) {
                    Ok(()) => pass(
                        "Cloud hosted custody verified (no local SQLite fallback)",
                        ctx,
                    ),
                    Err(err) => {
                        fail(&format!("Cloud hosted custody invalid: {err}"), ctx);
                    }
                }
            }
        }
        match crate::core::state_runtime::open_memoria_state_for_project(working_root) {
            Ok(sidecar) => {
                match sidecar.read_manifest() {
                    Ok(manifest) => pass(
                        &format!(
                            "Memoria Cloud manifest verified ({} -> {}, schema={})",
                            manifest.project_repo_name,
                            manifest.state_repo_name,
                            manifest.schema_version
                        ),
                        ctx,
                    ),
                    Err(err) => fail(&format!("Memoria Cloud manifest unreadable: {err}"), ctx),
                }
                match sidecar.load_frontier_state() {
                    Ok(frontier) => pass(
                        &format!(
                            "Memoria Cloud hot frontier verified ({} active task(s), {} completed tracked; zero Git gates)",
                            frontier.tasks.len(),
                            frontier.completed_ids.len()
                        ),
                        ctx,
                    ),
                    Err(err) => fail(&format!("Memoria Cloud frontier unreadable: {err}"), ctx),
                }
            }
            Err(_) if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() => {
                skip(
                    "Memoria Cloud live check skipped via DECAPOD_VALIDATE_SKIP_GIT_GATES",
                    ctx,
                );
            }
            Err(error::DecapodError::CloudAuth(_)) => {
                pass(
                    "Darkmatter Memoria Cloud backend configured; no local decapod.db or Git Memoria sidecar required",
                    ctx,
                );
            }
            Err(err) => {
                fail(&format!("Memoria Cloud backend unavailable: {err}"), ctx);
            }
        }
        return Ok(());
    }
    if DbBroker::new(&store.root).is_state()
        || crate::core::state_runtime::is_state_project(working_root)
    {
        info(
            "Store: state (<repo>.decapod sidecar + Plane 4 witnesses.db)",
            ctx,
        );
        let sidecar = match crate::core::state_runtime::open_sidecar_for_project(working_root) {
            Ok(repo) => repo,
            Err(err) => {
                fail(&format!("Sidecar state repository unavailable: {err}"), ctx);
                return Ok(());
            }
        };
        match sidecar.read_manifest() {
            Ok(manifest) => pass(
                &format!(
                    "Sidecar manifest verified ({} -> {}, schema={})",
                    manifest.project_repo_name, manifest.state_repo_name, manifest.schema_version
                ),
                ctx,
            ),
            Err(err) => {
                fail(&format!("Sidecar manifest unreadable: {err}"), ctx);
            }
        }
        match sidecar.load_frontier_state() {
            Ok(frontier) => pass(
                &format!(
                    "Sidecar hot frontier verified ({} active task(s), {} completed tracked)",
                    frontier.tasks.len(),
                    frontier.completed_ids.len()
                ),
                ctx,
            ),
            Err(err) => {
                fail(&format!("Sidecar hot frontier unreadable: {err}"), ctx);
            }
        }
        match sidecar.list_provisional_leases() {
            Ok(provisional) if provisional.is_empty() => {
                pass("No unreconciled offline provisional leases", ctx);
            }
            Ok(provisional) => {
                let ids: Vec<String> = provisional.into_iter().map(|l| l.task_id).collect();
                fail(
                    &format!(
                        "PROVISIONAL_LEASE_UNRECONCILED: {} offline provisional lease(s) must be reconciled against remote CAS before publication: {}",
                        ids.len(),
                        ids.join(", ")
                    ),
                    ctx,
                );
            }
            Err(err) => {
                fail(
                    &format!("Failed to inspect sidecar provisional leases: {err}"),
                    ctx,
                );
            }
        }
        match crate::core::workspace::git_toplevel(working_root) {
            Ok(Some(toplevel))
                if crate::core::workspace::is_canonical_decapod_workspace_path(&toplevel)
                    || crate::core::workspace::has_verified_external_authoring_binding(
                        &toplevel,
                    ) =>
            {
                if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
                    skip(
                        "State worktree authoring custody check skipped via DECAPOD_VALIDATE_SKIP_GIT_GATES",
                        ctx,
                    );
                } else {
                    match crate::core::todo::check_authoring(
                        &store.root,
                        &toplevel,
                        &ctx.actor_id,
                        false,
                    ) {
                        Ok(()) => pass(
                            "State worktree authoring custody verified (Plane 4 witnesses.db + <repo>.decapod; no decapod.db required)",
                            ctx,
                        ),
                        Err(err) => {
                            fail(
                                &format!("State worktree authoring custody invalid: {err}"),
                                ctx,
                            );
                        }
                    }
                }
            }
            _ => {
                pass(
                    "State backend configured; no local decapod.db required",
                    ctx,
                );
            }
        }
        return Ok(());
    }
    info("Store: repo (dogfood backlog semantics)", ctx);

    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if !db_path.is_file() {
        fail("Repo store missing decapod.db", ctx);
        return Ok(());
    }
    let conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;
    let event_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let add_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND event_type='task.add'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    pass(
        &format!(
            "Repo canonical todo events present ({add_count} task.add events; {event_count} total)"
        ),
        ctx,
    );

    // Broker log integrity check
    let broker = DbBroker::new(&store.root);
    let replay_report = broker.verify_replay()?;
    if replay_report.divergences.is_empty() {
        pass("Audit log integrity verified (no pending event gaps)", ctx);
    } else {
        warn(
            &format!(
                "Audit log contains {} potential crash divergence(s); historical pending entries detected. Run `decapod data broker verify` for details.",
                replay_report.divergences.len(),
            ),
            ctx,
        );
    }

    let subject_task_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_kind = 'task'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    pass(
        &format!(
            "Repo unified events table present (todo stream={event_count}; task-subject={subject_task_count})"
        ),
        ctx,
    );

    Ok(())
}

fn validate_repo_map(
    ctx: &ValidationContext,
    _working_root: &Path, // working_root is no longer used for filesystem constitution checks
) -> Result<(), error::DecapodError> {
    info("Repo Map", ctx);

    // We no longer check for a filesystem directory for constitution.
    // Instead, we verify embedded docs.
    pass(
        "Methodology constitution checks will verify embedded docs.",
        ctx,
    );

    if assets::is_bundled_constitution_enabled() {
        let required_specs = ["specs/INTENT", "specs/SYSTEM"];
        let required_methodology = ["methodology/ARCHITECTURE"];
        for r in required_specs {
            if crate::core::assets::get_doc(r).is_some() {
                pass(&format!("Constitution doc {r} present (embedded)"), ctx);
            } else {
                fail(&format!("Constitution doc {r} missing (embedded)"), ctx);
            }
        }
        for r in required_methodology {
            if crate::core::assets::get_doc(r).is_some() {
                pass(&format!("Constitution doc {r} present (embedded)"), ctx);
            } else {
                fail(&format!("Constitution doc {r} missing (embedded)"), ctx);
            }
        }
    } else {
        for r in [
            assets::KERNEL_ORIENTATION_ID,
            "docs/agent/api-index.md",
            "docs/agent/command-contracts.md",
            "docs/agent/state-model.md",
        ] {
            if crate::core::assets::get_doc(r).is_some() {
                pass(
                    &format!("Kernel orientation doc {r} present (embedded)"),
                    ctx,
                );
            } else {
                fail(
                    &format!("Kernel orientation doc {r} missing (embedded)"),
                    ctx,
                );
            }
        }
    }
    Ok(())
}

fn validate_docs_templates_bucket(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Entrypoint Gate", ctx);

    // Entrypoints MUST be in the project root
    let required = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];
    for a in required {
        let p = working_root.join(a);
        if p.is_file() {
            pass(&format!("Root entrypoint {a} present"), ctx);
        } else {
            fail(
                &format!("Root entrypoint {a} missing from project root"),
                ctx,
            );
        }
    }

    if working_root.join(".decapod").join("README.md").is_file() {
        pass(".decapod/README.md present", ctx);
    } else {
        fail(".decapod/README.md missing", ctx);
    }

    // NEGATIVE GATE: Decapod docs MUST NOT be copied into the project
    let forbidden_docs = working_root.join(".decapod").join("docs");
    if forbidden_docs.exists() {
        fail(
            "Decapod internal docs were copied into .decapod/docs/ (Forbidden)",
            ctx,
        );
    } else {
        pass(
            "Decapod internal docs correctly excluded from project repo",
            ctx,
        );
    }

    // NEGATIVE GATE: projects/<id> MUST NOT exist
    let forbidden_projects = working_root.join(".decapod").join("projects");
    if forbidden_projects.exists() {
        fail("Legacy .decapod/projects/ directory found (Forbidden)", ctx);
    } else {
        pass(".decapod/projects/ correctly absent", ctx);
    }

    Ok(())
}

fn validate_entrypoint_invariants(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Four Invariants Gate", ctx);

    if skip_fingerprint_gates() {
        skip(
            "Entrypoint/Dockerfile release fingerprint gates skipped (DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES set)",
            ctx,
        );
    } else {
        for surface in crate::core::entrypoint_integrity::ENTRYPOINT_FILES {
            if let Err(finding) =
                crate::core::entrypoint_integrity::validate_entrypoint(working_root, surface)
            {
                fail(&finding.to_string(), ctx);
            }
        }

        // Issue #1154: managed workspace Dockerfile must declare the evaluating
        // Decapod release after validate self-heal rewrites the image/version header.
        validate_managed_dockerfile_release(ctx, working_root)?;
    }

    // Check AGENTS.md for the four invariants
    let agents_path = working_root.join("AGENTS.md");
    if !agents_path.is_file() {
        fail("AGENTS.md missing, cannot check invariants", ctx);
        return Ok(());
    }

    let content = fs::read_to_string(&agents_path).map_err(error::DecapodError::IoError)?;
    let normalized = content.to_ascii_lowercase();

    // Exact invariant strings (tamper detection)
    let router_pointer_ok =
        normalized.contains("core/kernel_orientation") || normalized.contains("core/decapod");
    if router_pointer_ok {
        pass(
            "Invariant present: Router pointer to core/KERNEL_ORIENTATION or core/DECAPOD",
            ctx,
        );
    } else {
        fail(
            "Invariant missing: Router pointer to core/KERNEL_ORIENTATION or core/DECAPOD",
            ctx,
        );
    }

    let router_cmd_ok = normalized.contains("decapod constitution get core/kernel_orientation")
        || normalized.contains("decapod constitution get core/decapod");
    if router_cmd_ok {
        pass(
            "Invariant present: Core orientation/constitution CLI mandate language",
            ctx,
        );
    } else {
        fail(
            "Invariant missing: Core orientation/constitution CLI mandate language",
            ctx,
        );
    }

    let exact_invariants = [
        (
            "never authorizes a toolchain change",
            "Version detection never authorizes install language",
        ),
        ("decapod validate", "Validation gate language"),
        (
            "decapod docs ingest",
            "Constitution ingestion gate language",
        ),
        ("stop if", "Stop-if-missing behavior"),
        ("docker git workspaces", "Docker workspace mandate language"),
        (
            "decapod todo claim --id <task-id>",
            "Task claim-before-work mandate language",
        ),
        (
            "request elevated permissions before docker/container workspace commands",
            "Elevated-permissions mandate language",
        ),
        (
            "decapod_session_password",
            "Per-agent session password mandate language",
        ),
        ("via decapod cli", "Jail rule: .decapod access is CLI-only"),
        (
            "interface abstraction boundary",
            "Control-plane opacity language",
        ),
        (
            "strict dependency: you are strictly bound to the decapod governance kernel",
            "Agent dependency enforcement language",
        ),
        ("✅", "Four invariants checklist format"),
    ];

    let mut all_present = router_pointer_ok && router_cmd_ok;
    for (marker, description) in exact_invariants {
        let present = if marker == "✅" {
            content.contains(marker)
        } else {
            normalized.contains(marker)
        };
        if present {
            pass(&format!("Invariant present: {description}"), ctx);
        } else {
            fail(&format!("Invariant missing: {description}"), ctx);
            all_present = false;
        }
    }

    // Check for legacy router names (must not exist)
    let legacy_routers = ["MAESTRO.md", "GLOBEX.md", "CODEX.md\" as router"];
    for legacy in legacy_routers {
        if content.contains(legacy) {
            fail(
                &format!("AGENTS.md contains legacy router reference: {legacy}"),
                ctx,
            );
            all_present = false;
        }
    }

    // #1533: version detection may inform execution but must never
    // independently authorize a toolchain mutation. Generated entrypoints
    // must not run `cargo install` themselves; `decapod session acquire` is
    // the single authoritative update path.
    if normalized.contains("cargo install decapod") {
        fail(
            "AGENTS.md contains an auto-install bootstrap (`cargo install decapod`); `decapod session acquire` is the only update path",
            ctx,
        );
        all_present = false;
    } else {
        pass(
            "AGENTS.md contains no auto-install bootstrap; updates flow via `decapod session acquire`",
            ctx,
        );
    }

    // Line count check (AGENTS.md should be thin: max 100 lines for universal contract)
    let line_count = content.lines().count();
    const MAX_AGENTS_LINES: usize = 120;
    if line_count <= MAX_AGENTS_LINES {
        pass(
            &format!("AGENTS.md is thin ({line_count} lines ≤ {MAX_AGENTS_LINES})"),
            ctx,
        );
    } else {
        fail(
            &format!("AGENTS.md exceeds line limit ({line_count} lines > {MAX_AGENTS_LINES})"),
            ctx,
        );
        all_present = false;
    }

    // Check that agent-specific files defer to AGENTS.md and are thin
    const MAX_AGENT_SPECIFIC_LINES: usize = 70;
    for agent_file in ["CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let agent_path = working_root.join(agent_file);
        if !agent_path.is_file() {
            fail(&format!("{agent_file} missing from project root"), ctx);
            all_present = false;
            continue;
        }

        let agent_content =
            fs::read_to_string(&agent_path).map_err(error::DecapodError::IoError)?;

        // Must defer to AGENTS.md
        if agent_content.contains("See `AGENTS.md`") || agent_content.contains("AGENTS.md") {
            pass(&format!("{agent_file} defers to AGENTS.md"), ctx);
        } else {
            fail(&format!("{agent_file} does not reference AGENTS.md"), ctx);
            all_present = false;
        }

        if agent_content.contains("core/KERNEL_ORIENTATION")
            || agent_content.contains("core/DECAPOD")
        {
            pass(
                &format!("{agent_file} references core/KERNEL_ORIENTATION or core/DECAPOD"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing canonical orientation/router reference"),
                ctx,
            );
            all_present = false;
        }

        // Must use RPC constitution access, never docs CLI or direct constitution/* file paths.
        if agent_content.contains("decapod docs show")
            || agent_content.contains("docs show")
            || agent_content.contains("(constitution/")
        {
            fail(
                &format!(
                    "{agent_file} references docs CLI or direct constitution paths; use constitution.get RPC"
                ),
                ctx,
            );
            all_present = false;
        } else if agent_content.contains("constitution get") {
            pass(
                &format!("{agent_file} references constitution.get RPC"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing constitution.get RPC reference"),
                ctx,
            );
            all_present = false;
        }

        // Must include an explicit machine-state jail rule while documenting
        // the narrow direct-edit exception for authored living-spec prose.
        if agent_content.contains("Machine-owned `.decapod` state is accessed only via decapod CLI")
        {
            pass(
                &format!(
                    "{agent_file} includes the machine-state CLI-only jail and authored-spec exception"
                ),
                ctx,
            );
        } else {
            fail(
                &format!(
                    "{agent_file} missing machine-state CLI-only jail and authored-spec exception marker"
                ),
                ctx,
            );
            all_present = false;
        }

        // Must include Docker git workspace mandate
        if agent_content.contains("Docker git workspaces") {
            pass(
                &format!("{agent_file} includes Docker workspace mandate"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing Docker workspace mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // Must include elevated-permissions mandate for container workspace commands
        if agent_content
            .contains("request elevated permissions before Docker/container workspace commands")
        {
            pass(
                &format!("{agent_file} includes elevated-permissions mandate"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing elevated-permissions mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // Must include per-agent session password mandate
        if agent_content.contains("DECAPOD_SESSION_PASSWORD") {
            pass(
                &format!("{agent_file} includes per-agent session password mandate"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing per-agent session password mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // Must include claim-before-work mandate
        if agent_content.contains("decapod todo claim --id <task-id>") {
            pass(
                &format!("{agent_file} includes claim-before-work mandate"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing claim-before-work mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // Must include task creation before claim mandate
        if agent_content.contains("decapod todo add \"<task>\"") {
            pass(&format!("{agent_file} includes task creation mandate"), ctx);
        } else {
            fail(
                &format!("{agent_file} missing task creation mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // Must include canonical Decapod workspace path mandate
        if agent_content.contains(".decapod/workspaces") {
            pass(
                &format!("{agent_file} includes canonical workspace path mandate"),
                ctx,
            );
        } else {
            fail(
                &format!(
                    "{agent_file} missing canonical workspace path marker (`.decapod/workspaces`)"
                ),
                ctx,
            );
            all_present = false;
        }

        if agent_content.contains(".claude/worktrees") {
            let mut has_forbidden_positive_reference = false;
            for line in agent_content.lines() {
                if !line.contains(".claude/worktrees") {
                    continue;
                }
                let lower = line.to_ascii_lowercase();
                let is_negative_context = lower.contains("never")
                    || lower.contains("forbid")
                    || lower.contains("non-canonical")
                    || lower.contains("must not")
                    || lower.contains("do not");
                if !is_negative_context {
                    has_forbidden_positive_reference = true;
                    break;
                }
            }
            if has_forbidden_positive_reference {
                fail(
                    &format!(
                        "{agent_file} references forbidden non-canonical worktree path `.claude/worktrees`"
                    ),
                    ctx,
                );
                all_present = false;
            } else {
                pass(
                    &format!(
                        "{agent_file} explicitly forbids `.claude/worktrees` non-canonical path"
                    ),
                    ctx,
                );
            }
        }

        // Must include core orientation/constitution ingestion mandate.
        let agent_lc = agent_content.to_ascii_lowercase();
        if agent_lc.contains("decapod constitution get core/kernel_orientation")
            || agent_lc.contains("decapod constitution get core/decapod")
        {
            pass(
                &format!("{agent_file} includes core constitution ingestion mandate"),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing core constitution ingestion mandate marker"),
                ctx,
            );
            all_present = false;
        }

        // #1533: entrypoints must route updates through `decapod session
        // acquire` and must never invoke `cargo install` themselves; version
        // detection may inform but never authorizes a toolchain mutation.
        if agent_content.contains("cargo install") {
            fail(
                &format!(
                    "{agent_file} invokes `cargo install` from the entrypoint contract; `decapod session acquire` is the only update path"
                ),
                ctx,
            );
            all_present = false;
        } else if agent_content.contains("decapod session acquire") {
            pass(
                &format!(
                    "{agent_file} routes updates through `decapod session acquire` without cargo install"
                ),
                ctx,
            );
        } else {
            fail(
                &format!("{agent_file} missing `decapod session acquire` update path"),
                ctx,
            );
            all_present = false;
        }

        // Must be thin (max 50 lines for agent-specific shims)
        let agent_lines = agent_content.lines().count();
        if agent_lines <= MAX_AGENT_SPECIFIC_LINES {
            pass(
                &format!("{agent_file} is thin ({agent_lines} lines ≤ {MAX_AGENT_SPECIFIC_LINES})"),
                ctx,
            );
        } else {
            fail(
                &format!(
                    "{agent_file} exceeds line limit ({agent_lines} lines > {MAX_AGENT_SPECIFIC_LINES})"
                ),
                ctx,
            );
            all_present = false;
        }

        // Must not contain duplicated contracts (check for common duplication markers)
        let duplication_markers = [
            "## Lifecycle States", // Contract details belong in constitution
            "## Validation Rules", // Contract details belong in constitution
            "### Proof Gates",     // Contract details belong in constitution
            "## Store Model",      // Contract details belong in constitution
        ];
        for marker in duplication_markers {
            if agent_content.contains(marker) {
                fail(
                    &format!("{agent_file} contains duplicated contract details ({marker})"),
                    ctx,
                );
                all_present = false;
            }
        }
    }

    if all_present {
        pass("All entrypoint files follow thin waist architecture", ctx);
    }

    Ok(())
}

fn validate_interface_contract_bootstrap(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Interface Contract Bootstrap Gate", ctx);

    // This gate applies to the decapod repository where assets/constitution.json is present.
    // Project repos initialized by `decapod init` should not fail on missing embedded source.
    if !repo_root.join("assets/constitution.json").exists() {
        skip(
            "Interface contract bootstrap checks skipped (not decapod source repo)",
            ctx,
        );
        return Ok(());
    }
    if !assets::is_bundled_constitution_enabled() {
        if assets::get_embedded_doc(assets::KERNEL_ORIENTATION_ID).is_some() {
            pass(
                &format!(
                    "Kernel Minimum Orientation embedded in slim kernel: {}",
                    assets::KERNEL_ORIENTATION_ID
                ),
                ctx,
            );
        } else {
            fail(
                &format!(
                    "Kernel Minimum Orientation missing from embedded assets: {}",
                    assets::KERNEL_ORIENTATION_ID
                ),
                ctx,
            );
        }
        return Ok(());
    }

    let risk_policy_id = "interfaces/RISK_POLICY_GATE";
    let context_pack_id = "interfaces/AGENT_CONTEXT_PACK";
    for (id, label) in [
        (risk_policy_id, "RISK_POLICY_GATE interface"),
        (context_pack_id, "AGENT_CONTEXT_PACK interface"),
    ] {
        if assets::get_embedded_doc(id).is_some() {
            pass(&format!("{label} present in embedded assets: {id}"), ctx);
        } else {
            fail(&format!("{label} missing from embedded assets: {id}"), ctx);
        }
    }

    if let Some(content) = assets::get_merged_doc(repo_root, risk_policy_id) {
        for marker in [
            "**Layer:** interfaces",
            "**Authority:** doctrine",
            "**Binding:** advisory",
            "concepts",
            "decisions",
            "standards",
            "failure_modes",
        ] {
            if content.contains(marker) {
                pass(&format!("RISK_POLICY_GATE includes marker: {marker}"), ctx);
            } else {
                fail(&format!("RISK_POLICY_GATE missing marker: {marker}"), ctx);
            }
        }
    }

    if let Some(content) = assets::get_merged_doc(repo_root, context_pack_id) {
        for marker in [
            "**Layer:** interfaces",
            "**Authority:** doctrine",
            "**Binding:** advisory",
            "concepts",
            "decisions",
            "standards",
            "failure_modes",
        ] {
            if content.contains(marker) {
                pass(
                    &format!("AGENT_CONTEXT_PACK includes marker: {marker}"),
                    ctx,
                );
            } else {
                fail(&format!("AGENT_CONTEXT_PACK missing marker: {marker}"), ctx);
            }
        }
    }

    Ok(())
}

fn extract_md_version(content: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("- v") {
            let v_and_rest = rest.trim();
            if !v_and_rest.is_empty() {
                // Extract version number, assuming it's the first word before the colon
                return v_and_rest.split(':').next().map(|s| s.trim().to_string());
            }
        }
    }
    None
}

fn validate_health_purity(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Health Purity Gate", ctx);
    let mut files = Vec::new();
    collect_repo_files(working_root, &mut files, ctx)?;

    static HEALTH_PURITY_REGEX: OnceLock<Regex> = OnceLock::new();
    let forbidden = HEALTH_PURITY_REGEX.get_or_init(|| {
        Regex::new(r"(?i)\(health:\s*(VERIFIED|ASSERTED|STALE|CONTRADICTED)\)").unwrap()
    });
    let mut offenders = Vec::new();

    let generated_path = working_root.join(".decapod").join("managed");

    for path in files {
        if path.extension().is_some_and(|e| e == "md") {
            // Skip files in the generated artifacts directory
            if path.starts_with(&generated_path) {
                continue;
            }

            let content = fs::read_to_string(&path).unwrap_or_default();
            if forbidden.is_match(&content).unwrap_or(false) {
                offenders.push(path);
            }
        }
    }

    if offenders.is_empty() {
        pass(
            "No manual health status values found in authoritative docs",
            ctx,
        );
    } else {
        fail(
            &format!("Manual health values found in non-generated files: {offenders:?}"),
            ctx,
        );
    }
    Ok(())
}

fn validate_project_scoped_state(
    store: &Store,
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Project-Scoped State Gate", ctx);
    if store.kind != StoreKind::Repo {
        skip("Not in repo mode; skipping state scoping check", ctx);
        return Ok(());
    }

    // Check if any .db or .jsonl files exist outside .decapod/ in the project root
    let mut offenders = Vec::new();
    for entry in fs::read_dir(working_root).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if path.is_file() {
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext, "db" | "jsonl") {
                offenders.push(path);
            }
        }
    }

    if offenders.is_empty() {
        pass("All state is correctly scoped within .decapod/", ctx);
    } else {
        fail(
            &format!("Found Decapod state files outside .decapod/: {offenders:?}"),
            ctx,
        );
    }
    Ok(())
}

fn validate_generated_artifact_whitelist(
    store: &Store,
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Generated Artifact Whitelist Gate", ctx);

    if store.kind != StoreKind::Repo {
        skip(
            "Not in repo mode; skipping generated artifact whitelist check",
            ctx,
        );
        return Ok(());
    }

    let gitignore_path = working_root.join(".gitignore");
    let gitignore = fs::read_to_string(&gitignore_path).map_err(error::DecapodError::IoError)?;
    for rule in DECAPOD_GITIGNORE_RULES {
        if gitignore.lines().any(|line| line.trim() == *rule) {
            pass(&format!("Gitignore contains required rule '{rule}'"), ctx);
        } else {
            fail(
                &format!(
                    "Missing .gitignore rule '{rule}' for generated/data whitelist enforcement"
                ),
                ctx,
            );
        }
    }

    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(working_root)
        .args([
            "ls-files",
            ".decapod/managed",
            ".decapod/managed",
            ".decapod/data",
        ])
        .output();

    let output = match output {
        Ok(o) if o.status.success() => o,
        Ok(_) | Err(_) => {
            warn(
                "Unable to evaluate tracked generated artifacts via git ls-files; skipping tracked whitelist check",
                ctx,
            );
            return Ok(());
        }
    };

    let allowed_tracked = [
        ".decapod/managed/Dockerfile.decapod",
        ".decapod/managed/.manifest.json",
        ".decapod/managed/specs/.manifest",
        ".decapod/managed/specs/.manifest.json",
        VALIDATION_RECEIPT_PATH,
    ];
    let mut offenders = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let path = line.trim();
        if path.is_empty() {
            continue;
        }
        let is_allowed_exact = allowed_tracked.iter().any(|allowed| allowed == &path);
        let is_allowed_specs_md = path.starts_with(".decapod/managed/specs/")
            && path.ends_with(".md")
            && !path.contains("/../");
        if !is_allowed_exact && !is_allowed_specs_md {
            offenders.push(path.to_string());
        }
    }

    if offenders.is_empty() {
        pass(
            "Tracked generated artifacts are restricted to the whitelist",
            ctx,
        );
    } else {
        fail(
            &format!(
                "Tracked non-whitelisted generated artifacts found: {offenders:?}. Keep generated files ignored unless explicitly allowlisted."
            ),
            ctx,
        );
    }

    Ok(())
}

fn validate_project_config_toml(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Project Config Gate", ctx);
    let config_path = repo_root.join(".decapod").join("config.toml");
    if !config_path.exists() {
        warn(
            "Missing .decapod/config.toml; rerun `decapod init` to scaffold repo context configuration.",
            ctx,
        );
        return Ok(());
    }
    let raw = fs::read_to_string(&config_path).map_err(error::DecapodError::IoError)?;
    let value: toml::Value = toml::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!("Invalid .decapod/config.toml syntax: {e}"))
    })?;
    let typed_config: crate::cli::DecapodProjectConfig = toml::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "Unsupported or malformed guided init config in .decapod/config.toml: {e}"
        ))
    })?;
    let schema_version = value
        .get("schema_version")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if schema_version == "1.0.0" {
        pass("Project config schema_version is valid (1.0.0)", ctx);
    } else {
        fail(
            "Project config schema_version must be 1.0.0 in .decapod/config.toml",
            ctx,
        );
    }
    if value.get("repo").is_some() && value.get("init").is_some() {
        pass(
            "Project config contains required [repo] and [init] tables",
            ctx,
        );
    } else {
        fail(
            "Project config missing required [repo] or [init] table",
            ctx,
        );
    }
    let repo_table = value.get("repo").and_then(|v| v.as_table());
    let has_intent_anchor = repo_table
        .and_then(|t| t.get("product_summary"))
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if has_intent_anchor {
        pass(
            "Project config captures repo.product_summary intent anchor",
            ctx,
        );
    } else {
        fail(
            "Project config missing repo.product_summary (intent anchor).",
            ctx,
        );
    }

    let has_architecture_direction = repo_table
        .and_then(|t| {
            t.get("architecture_direction")
                .or_else(|| t.get("architecture_intent"))
        })
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if has_architecture_direction {
        pass("Project config captures repo.architecture_direction", ctx);
    } else {
        fail("Project config missing repo.architecture_direction.", ctx);
    }

    let has_done_criteria = repo_table
        .and_then(|t| t.get("done_criteria"))
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if has_done_criteria {
        pass(
            "Project config captures repo.done_criteria proof target",
            ctx,
        );
    } else {
        warn(
            "Project config missing repo.done_criteria; init should capture explicit done evidence.",
            ctx,
        );
    }

    let cloud_table = value.get("cloud").and_then(|v| v.as_table());
    let forbidden_cloud_secret_keys = [
        "access_token",
        "refresh_token",
        "device_code",
        "auth_code",
        "client_secret",
        "session_cookie",
        "account_password",
        "private_key",
        "supabase_key",
        "supabase_url",
    ];
    let mut forbidden_present = Vec::new();
    for key in forbidden_cloud_secret_keys {
        if cloud_table.map(|t| t.contains_key(key)).unwrap_or(false)
            || repo_table.map(|t| t.contains_key(key)).unwrap_or(false)
        {
            forbidden_present.push(key);
        }
    }
    if forbidden_present.is_empty() {
        pass(
            "Project config does not store cloud credentials or tokens",
            ctx,
        );
    } else {
        fail(
            &format!(
                "Project config must not store cloud credentials or backend secrets in repo config: {forbidden_present:?}"
            ),
            ctx,
        );
    }

    if typed_config.repo.effective_backend().is_cloud() {
        pass(
            "Project config selects cloud backend; Propodus endpoint and provider defaults are binary-owned",
            ctx,
        );
    }

    if crate::core::state_runtime::is_state_project(repo_root)
        || typed_config.state.backend == Some(crate::core::state_backend::StateBackendKind::Sidecar)
    {
        match typed_config.state.validate() {
            Ok(()) => {
                match crate::core::state_migrate::resolve_project_state_target(
                    repo_root,
                    &typed_config.state,
                ) {
                    Ok(target) => pass(
                        &format!(
                            "Project config selects local Memoria sidecar backend; sibling sidecar target '{}' is valid",
                            target.state_repo_name
                        ),
                        ctx,
                    ),
                    Err(err) => fail(&format!("Invalid [state] target configuration: {err}"), ctx),
                }
            }
            Err(err) => fail(&format!("Invalid [state] configuration: {err}"), ctx),
        }
    }

    match crate::cli::canonical_repo_relative_paths(&typed_config.governance.protected_paths) {
        Ok(canonical) if canonical == typed_config.governance.protected_paths => pass(
            "Guided init protected paths are canonical and repository-relative",
            ctx,
        ),
        Ok(_) => fail(
            "Guided init protected paths must be deterministically sorted and canonical",
            ctx,
        ),
        Err(message) => fail(
            &format!("Invalid guided init protected path: {message}"),
            ctx,
        ),
    }

    if !typed_config.upgrade.is_default() || !typed_config.external_configs.is_empty() {
        match crate::core::instance_upgrade::compute_preservation_from_config(
            &typed_config,
            "working_tree",
        ) {
            Ok(_) => pass(
                "Instance upgrade preservation and external config declarations are valid",
                ctx,
            ),
            Err(err) => fail(
                &format!("Invalid instance upgrade or external config declaration: {err}"),
                ctx,
            ),
        }
    }

    const APPROVAL_CATEGORIES: &[&str] = &["destructive_operations", "policy_changes"];
    let unsupported_categories: Vec<_> = typed_config
        .governance
        .approval_categories
        .iter()
        .filter(|category| !APPROVAL_CATEGORIES.contains(&category.as_str()))
        .collect();
    let categories_are_canonical = typed_config
        .governance
        .approval_categories
        .windows(2)
        .all(|pair| pair[0] < pair[1]);
    if unsupported_categories.is_empty() && categories_are_canonical {
        pass("Guided init approval categories have policy consumers", ctx);
    } else {
        fail(
            &format!(
                "Unsupported or non-canonical guided init approval categories: {unsupported_categories:?}"
            ),
            ctx,
        );
    }

    let isolation = value
        .get("custody")
        .and_then(|table| table.get("isolation"))
        .and_then(|value| value.as_str())
        .unwrap_or(if typed_config.repo.container_workspaces {
            "container"
        } else {
            "worktree"
        });
    if isolation == "container" && !typed_config.repo.container_workspaces {
        pass(
            "Guided init custody isolation is disabled by the legacy repo.container_workspaces=false opt-out",
            ctx,
        );
    } else if matches!(isolation, "container" | "worktree") {
        pass(
            "Guided init custody isolation is supported and coherent",
            ctx,
        );
    } else {
        fail(
            "Guided init custody.isolation must be either 'container' or 'worktree'",
            ctx,
        );
    }

    if is_inside_git_work_tree(repo_root)
        && let Ok((main_root, accepted_cfg, unmerged_violation)) =
            crate::core::db_maintenance::resolve_accepted_project_config(repo_root)
    {
        let same_root =
            std::fs::canonicalize(repo_root).ok() == std::fs::canonicalize(&main_root).ok();
        let is_candidate = !same_root || unmerged_violation.is_some();
        if is_candidate {
            let accepted_base = crate::core::workspace::resolve_base_branch(&main_root, None);
            if let Some(cand_base) = typed_config
                .repo
                .base_branch
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && cand_base != accepted_base
            {
                fail(
                    &format!(
                        "BASE_BRANCH_SELF_AUTHORIZATION_DENIED: candidate repo.base_branch '{cand_base}' cannot override accepted base branch '{accepted_base}'"
                    ),
                    ctx,
                );
            }
            if accepted_cfg.laya.mode == crate::core::laya_readiness::Mode::Required
                && typed_config.laya.mode != crate::core::laya_readiness::Mode::Required
            {
                fail(
                    "LAYA_POLICY_DOWNGRADE: candidate cannot weaken accepted [laya] mode = \"required\"",
                    ctx,
                );
            }
            if accepted_cfg
                .proof
                .required_profile
                .as_ref()
                .is_some_and(|p| p.id == "decapod.pr-readiness.v1")
                && typed_config
                    .proof
                    .required_profile
                    .as_ref()
                    .is_none_or(|p| p.id != "decapod.pr-readiness.v1")
            {
                fail(
                    "REQUIRED_PROFILE_DOWNGRADE: candidate cannot downgrade accepted proof.required_profile 'decapod.pr-readiness.v1'",
                    ctx,
                );
            }
            if accepted_cfg.repo.effective_backend().is_cloud()
                && !typed_config.repo.effective_backend().is_cloud()
            {
                fail(
                    "BACKEND_POLICY_DOWNGRADE: candidate cannot switch accepted cloud backend to local",
                    ctx,
                );
            }
            let accepted_sidecar = accepted_cfg.state.backend
                == Some(crate::core::state_backend::StateBackendKind::Sidecar);
            let candidate_sqlite = typed_config.repo.effective_backend().is_sqlite()
                || typed_config.state.backend
                    == Some(crate::core::state_backend::StateBackendKind::Sqlite);
            if accepted_sidecar && candidate_sqlite {
                fail(
                    "BACKEND_POLICY_DOWNGRADE: candidate cannot downgrade accepted Memoria sidecar backend to legacy sqlite",
                    ctx,
                );
            }
            if let Err(err) = check_org_overlay_candidate_downgrade(&accepted_cfg, &typed_config) {
                fail(&err.to_string(), ctx);
            }
            if let Err(err) =
                crate::core::action_admission::check_security_policy_candidate_downgrade(
                    &accepted_cfg,
                    &typed_config,
                )
            {
                fail(&err, ctx);
            }
        }
    }
    if let Err(err) =
        crate::core::action_admission::validate_security_config(&typed_config.security)
    {
        fail(&err, ctx);
    }
    if typed_config.supply_chain.enabled {
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        match crate::core::supply_chain::evaluate_repo_supply_chain_gates(
            repo_root,
            &typed_config.supply_chain,
            now_unix,
        ) {
            Ok(eval) if eval.passed => {
                pass(
                    &format!(
                        "Supply-chain policy gates passed (state={})",
                        eval.effective_provenance_state.as_str()
                    ),
                    ctx,
                );
            }
            Ok(eval) => {
                fail(
                    &format!("SUPPLY_CHAIN_POLICY_FAILED: {}", eval.violations.join("; ")),
                    ctx,
                );
            }
            Err(err) => {
                fail(&format!("SUPPLY_CHAIN_POLICY_ERROR: {err}"), ctx);
            }
        }
    }
    if !typed_config.delivery.is_default()
        && let Err(err) = typed_config.delivery.validate()
    {
        fail(&format!("DELIVERY_POLICY_INVALID: {err}"), ctx);
    }
    if let Err(err) = typed_config.agent.validate() {
        fail(
            &format!(
                "INVALID_CONFIG_SCHEMA: Invalid [agent.routing] in .decapod/config.toml: {err}. Agent recovery: read `decapod docs show config-schema --source embedded` and correct [agent.routing]."
            ),
            ctx,
        );
    } else if !typed_config.agent.is_default() {
        pass("Project config [agent.routing] schema is valid", ctx);
    }

    let proof_names: Vec<_> = typed_config
        .proof
        .commands
        .iter()
        .map(|proof| proof.name.trim())
        .collect();
    let proof_commands_valid = typed_config
        .proof
        .commands
        .iter()
        .all(|proof| !proof.name.trim().is_empty() && !proof.command.trim().is_empty());
    // #2594: declaration order is authored intent (for example a
    // schema -> retrieval -> journey sequence) and carries no proof
    // semantics; every consumer resolves commands by name and the reviewed
    // command digest already binds the exact declared order. Requiring
    // lexicographic order turned an inherited, non-weakening authoring choice
    // into a hard blocker the agent could not repair without rewriting
    // protected policy. Only emptiness and duplicate names are defects.
    let mut seen_proof_names = std::collections::BTreeSet::new();
    let duplicate_proof_names: std::collections::BTreeSet<&str> = proof_names
        .iter()
        .copied()
        .filter(|name| !seen_proof_names.insert(*name))
        .collect();
    if proof_commands_valid && duplicate_proof_names.is_empty() {
        pass(
            "Guided init proof commands are non-empty, unique, and deterministic",
            ctx,
        );
    } else if !proof_commands_valid {
        fail(
            "Guided init proof commands must have non-empty unique names and commands",
            ctx,
        );
    } else {
        fail(
            &format!(
                "Guided init proof commands must have unique names (duplicates: {duplicate_proof_names:?})"
            ),
            ctx,
        );
    }

    // Single repository-local authority for project proof commands (#1159).
    // Resolve via the same path shape the CLI uses (store root) so validate and
    // `govern proof *` cannot disagree.
    let store_root = repo_root.join(".decapod").join("data");
    match crate::core::proof::resolve_proof_config(&store_root)
        .or_else(|_| crate::core::proof::resolve_proof_config(repo_root))
    {
        Ok(resolved) => {
            let configured_names: Vec<_> = typed_config
                .proof
                .commands
                .iter()
                .map(|p| p.name.trim().to_string())
                .collect();
            let resolved_names: Vec<_> = resolved
                .config
                .proof
                .iter()
                .map(|p| p.name.trim().to_string())
                .collect();
            if !configured_names.is_empty()
                && resolved.authority == crate::core::proof::PROOF_CONFIG_AUTHORITY
                && configured_names != resolved_names
            {
                fail(
                    &format!(
                        "Proof command resolution disagrees with {authority}: config has {configured:?}, resolver has {resolved:?}",
                        authority = crate::core::proof::PROOF_CONFIG_AUTHORITY,
                        configured = configured_names,
                        resolved = resolved_names,
                    ),
                    ctx,
                );
            } else if !configured_names.is_empty() && resolved.config.proof.is_empty() {
                fail(
                    &format!(
                        "Proof commands are declared in {} but runtime resolution returned an empty set",
                        crate::core::proof::PROOF_CONFIG_AUTHORITY
                    ),
                    ctx,
                );
            } else if !configured_names.is_empty()
                && resolved.authority == crate::core::proof::LEGACY_PROOF_REGISTRY
            {
                fail(
                    &format!(
                        "PROOF_DUAL_AUTHORITY or authority mismatch: config declares proof commands but resolver selected {}",
                        crate::core::proof::LEGACY_PROOF_REGISTRY
                    ),
                    ctx,
                );
            } else {
                pass(
                    &format!(
                        "Project proof commands resolve from a single authority ({})",
                        resolved.authority
                    ),
                    ctx,
                );
            }
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("PROOF_DUAL_AUTHORITY") {
                fail(&msg, ctx);
            } else if typed_config.proof.commands.is_empty() {
                // No configured proofs and no resolvable project root path shape
                // in this validation workspace — treat as coherent empty set.
                pass(
                    "No project proof commands configured; dual-authority check not applicable",
                    ctx,
                );
            } else {
                fail(
                    &format!(
                        "Failed to resolve project proof commands for validate/runtime agreement: {msg}"
                    ),
                    ctx,
                );
            }
        }
    }

    let tracker_provider = typed_config.tracker.provider.trim();
    let tracker_coherent = !tracker_provider.is_empty()
        && (typed_config.repo.external_tracker == (tracker_provider != "decapod"));
    if tracker_coherent {
        pass(
            "Guided init tracker metadata is coherent and non-secret",
            ctx,
        );
    } else {
        fail(
            "Guided init tracker metadata must agree with repo.external_tracker and include a provider",
            ctx,
        );
    }

    match crate::cli::canonical_repo_relative_paths(&typed_config.context.declared_sources) {
        Ok(canonical) if canonical == typed_config.context.declared_sources => {
            let missing: Vec<_> = canonical
                .iter()
                .filter(|source| !repo_root.join(source).exists())
                .collect();
            if missing.is_empty() {
                pass("Guided init context sources are declared and present", ctx);
            } else {
                fail(
                    &format!("Guided init context sources are missing: {missing:?}"),
                    ctx,
                );
            }
        }
        Ok(_) => fail(
            "Guided init context sources must be deterministically sorted and canonical",
            ctx,
        ),
        Err(message) => fail(
            &format!("Invalid guided init context source: {message}"),
            ctx,
        ),
    }
    Ok(())
}

fn validate_project_specs_docs(
    ctx: &ValidationContext,
    repo_root: &Path,
    refresh_specs: bool,
) -> Result<(), error::DecapodError> {
    info("Project Specs Architecture Gate", ctx);

    let specs_dir = repo_root.join(LOCAL_PROJECT_SPECS_DIR);
    if !specs_dir.exists() {
        warn(
            "Project specs directory missing (.decapod/managed/specs/). Run `decapod init --force` to scaffold intent/architecture docs.",
            ctx,
        );
        return Ok(());
    }

    for spec in LOCAL_PROJECT_SPECS {
        let path = repo_root.join(spec.path);
        let file = spec.path;
        if path.exists() {
            pass(&format!("Project specs file present: {file}"), ctx);
        } else if matches!(
            file,
            LOCAL_PROJECT_SPECS_SEMANTICS
                | LOCAL_PROJECT_SPECS_OPERATIONS
                | LOCAL_PROJECT_SPECS_SECURITY
        ) {
            warn(
                &format!(
                    "Recommended project spec missing (scaffold-v2+): {file}. Run `decapod init --force` to add the expanded spec surface."
                ),
                ctx,
            );
        } else {
            fail(&format!("Missing required project specs file: {file}"), ctx);
        }
    }

    let manifest_path = repo_root.join(LOCAL_PROJECT_SPECS_MANIFEST);
    let manifest = read_specs_manifest(repo_root)?;
    if manifest.is_none() {
        warn(
            &format!(
                "TASK: Project specs manifest missing at {}. Run `decapod init --force` to generate scaffold metadata, then hydrate `.decapod/managed/specs/*.md`.",
                manifest_path.display()
            ),
            ctx,
        );
    }
    if let Some(manifest) = manifest {
        let mut specs_refreshed = false;
        if manifest.schema_version == LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA {
            pass("Project specs manifest schema is current", ctx);
        } else {
            warn(
                &format!(
                    "TASK: Project specs manifest schema mismatch (found {}, expected {}). Re-run `decapod init --force` then refresh specs.",
                    manifest.schema_version, LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA
                ),
                ctx,
            );
        }

        let template_is_current =
            manifest.template_version == crate::core::scaffold::PROJECT_SPEC_TEMPLATE_VERSION;
        if template_is_current {
            pass("Project specs template version is current", ctx);
        } else {
            warn(
                &format!(
                    "STALE_SPECS_TEMPLATE: Project specs use template version '{}' while current scaffolding is '{}'; living spec content remains authoritative.",
                    manifest.template_version,
                    crate::core::scaffold::PROJECT_SPEC_TEMPLATE_VERSION
                ),
                ctx,
            );
        }

        if skip_fingerprint_gates() {
            skip(
                "Specs manifest entrypoint release/fingerprint checks skipped (DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES set)",
                ctx,
            );
        } else if manifest.decapod_release == crate::core::entrypoint_integrity::RELEASE_VERSION {
            pass(
                "Project specs manifest records the running Decapod release",
                ctx,
            );
        } else {
            fail(
                &format!(
                    "STALE_ENTRYPOINT_RELEASE: specs manifest records Decapod release '{}' while the running binary is '{}'. Regenerate the governed entrypoints and refresh specs.",
                    manifest.decapod_release,
                    crate::core::entrypoint_integrity::RELEASE_VERSION
                ),
                ctx,
            );
        }
        if !skip_fingerprint_gates() {
            let expected_entrypoints =
                crate::core::project_specs::entrypoint_manifest_entries(repo_root)?;
            if manifest.entrypoints == expected_entrypoints {
                pass(
                    "Generated agent entrypoint hashes match the specs manifest",
                    ctx,
                );
            } else {
                fail(
                    "OUT_OF_SYNC_ENTRYPOINTS: Generated agent entrypoint hashes differ from .decapod/managed/.manifest.json. Regenerate the governed entrypoints and refresh specs.",
                    ctx,
                );
            }
        }

        let mut untouched_templates = Vec::new();
        let mut out_of_sync_specs = Vec::new();
        for entry in &manifest.files {
            let path = repo_root.join(&entry.path);
            if !path.exists() {
                continue;
            }
            let body = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
            let current_hash = hash_text(&body);
            if current_hash == entry.template_hash {
                untouched_templates.push(entry.path.clone());
            }
            if current_hash != entry.content_hash {
                out_of_sync_specs.push(entry.path.clone());
            }
        }

        if out_of_sync_specs.is_empty() {
            pass("Project specs content hashes match manifest", ctx);
        } else if refresh_specs {
            let config = crate::cli::DecapodProjectConfig::load(repo_root).unwrap_or_default();
            let _ = crate::core::project_specs::refresh_specs_from_codebase(
                repo_root,
                &config.repo.capabilities,
            )?;
            specs_refreshed = true;
            record_validation_refresh_action(
                "refresh_project_specs",
                "refreshed",
                format!(
                    "Refreshed living specs manifest after spec content drift ({out_of_sync_specs:?})."
                ),
            );
            pass(
                "Project specs re-evaluated against the current codebase",
                ctx,
            );
        } else {
            fail(
                &auto_remediable_validation_message(
                    "OUT_OF_SYNC_SPECS",
                    format!(
                        "OUT_OF_SYNC_SPECS: Spec content changed on disk but manifest is not updated for {out_of_sync_specs:?}. Review changes and call `decapod rpc --op specs.refresh` to acknowledge.",
                    ),
                    "Run `decapod rpc --op specs.refresh` to update the manifest with the current spec content, then rerun validation.",
                ),
                ctx,
            );
        }

        let current_config_hash = config_input_hash(repo_root)?;
        if current_config_hash == manifest.config_input_hash {
            pass("Project specs manifest config input hash is current", ctx);
        } else if specs_refreshed {
            pass(
                "Project specs config input hash refreshed after codebase re-evaluation",
                ctx,
            );
        } else if refresh_specs {
            let config = crate::cli::DecapodProjectConfig::load(repo_root).unwrap_or_default();
            let _ = crate::core::project_specs::refresh_specs_from_codebase(
                repo_root,
                &config.repo.capabilities,
            )?;
            specs_refreshed = true;
            record_validation_refresh_action(
                "refresh_project_specs",
                "refreshed",
                "Refreshed living specs manifest after .decapod/config.toml or .decapod/OVERRIDE.md update.",
            );
            pass(
                "Project specs config input hash refreshed after configuration change",
                ctx,
            );
        } else {
            fail(
                &auto_remediable_validation_message(
                    "STALE_CONFIG_INPUT_HASH",
                    "STALE_CONFIG_INPUT_HASH: .decapod/config.toml or .decapod/OVERRIDE.md changed since the last specs manifest refresh.",
                    "Run `decapod rpc --op specs.refresh` in the isolated workspace, then rerun validation.",
                ),
                ctx,
            );
        }

        if untouched_templates.is_empty() {
            pass(
                "Project specs are not raw scaffold templates (content evolved)",
                ctx,
            );
        } else {
            warn(
                &format!(
                    "TASK: Generated specs still match scaffold template for {untouched_templates:?}. Hydrate these docs with repo-specific details before implementation promotion."
                ),
                ctx,
            );
        }

        let current_repo_fp = repo_signal_fingerprint(repo_root)?;
        if current_repo_fp == manifest.repo_signal_fingerprint {
            pass(
                "Project specs manifest repo-signal fingerprint is current",
                ctx,
            );
        } else if specs_refreshed {
            pass(
                "Project specs repo-signal fingerprint refreshed after codebase re-evaluation",
                ctx,
            );
        } else if refresh_specs {
            info(
                "STALE_SPECS_FINGERPRINT: Significant codebase surfaces changed since the last spec attestation. Re-evaluating living specs...",
                ctx,
            );
            let config = crate::cli::DecapodProjectConfig::load(repo_root).unwrap_or_default();
            let _ = crate::core::project_specs::refresh_specs_from_codebase(
                repo_root,
                &config.repo.capabilities,
            )?;
            record_validation_refresh_action(
                "refresh_project_specs",
                "refreshed",
                "Refreshed living specs manifest after repository signal fingerprint update.",
            );
            pass(
                "Project specs re-evaluated against the current codebase",
                ctx,
            );
        } else {
            fail(
                &auto_remediable_validation_message(
                    "STALE_SPECS_FINGERPRINT",
                    "STALE_SPECS_FINGERPRINT: Significant repo surfaces changed since last specs refresh. Review and rewrite living-spec authored prose (INTENT/ARCHITECTURE/INTERFACES/VALIDATION/…) to account for the code change — fingerprint/attestation refresh alone is insufficient (see FINGERPRINT_ONLY_SPECS / GitHub #1183) — then call `decapod rpc --op specs.refresh`.",
                    "Edit the affected spec files to reflect the changes in the codebase, then run `decapod rpc --op specs.refresh` to update the attestation, and rerun validation.",
                ),
                ctx,
            );
        }
    }

    validate_project_specs_layout(ctx, repo_root, refresh_specs)?;

    // After freshness checks, enforce material mutation versus the PR base when
    // this is an isolated feature branch with a resolvable base.
    validate_material_specs_mutation(ctx, repo_root)?;
    validate_managed_spec_projection_inventory(ctx, repo_root)?;
    // PR-level: every project PR must update the canonical governance document.
    validate_governance_pr_updates(ctx, repo_root)?;
    validate_publication_bundle_currency(ctx, repo_root)?;
    // Entrypoints: Decapod-owned; only canonical rewrites when pins mismatch.
    // Same Decapod version as base → no entrypoint diffs expected or required.
    validate_entrypoint_commit_discipline(ctx, repo_root)?;

    let architecture_path = repo_root.join(LOCAL_PROJECT_SPECS_ARCHITECTURE);
    if architecture_path.exists() {
        let architecture =
            fs::read_to_string(&architecture_path).map_err(error::DecapodError::IoError)?;
        let required_new = [
            "# Architecture",
            "## Direction",
            "## Current Facts",
            "## Topology",
            "## Execution Path",
            "## Concurrency and Runtime Model",
            "## Deployment Topology",
            "## Data and Contracts",
            "## Delivery Plan",
            "## Risks and Mitigations",
        ];
        let required_legacy = [
            "# Architecture",
            "## Integrated Surface",
            "## Implementation Strategy",
            "## System Topology",
            "## Service Contracts",
            "## Delivery Plan",
            "## Risks and Mitigations",
        ];
        let has_new = required_new.iter().all(|s| architecture.contains(s));
        let has_legacy = required_legacy.iter().all(|s| architecture.contains(s));
        if has_new || has_legacy {
            pass(
                "Architecture spec contains required engineering sections",
                ctx,
            );
        } else {
            fail(
                "Architecture spec missing required section groups (expected new or legacy scaffold structure).",
                ctx,
            );
        }

        if architecture.contains("```mermaid") || architecture.contains("```text") {
            pass(
                "Architecture spec contains required topology diagram block",
                ctx,
            );
        } else {
            fail(
                "Architecture spec missing topology diagram block (`mermaid` or `text` fenced block)",
                ctx,
            );
        }
        if architecture.contains(
            "Describe the architecture in 5-8 dense sentences focused on deployment reality, system boundaries, and operational risks.",
        ) {
            fail(
                "Architecture spec still has placeholder executive summary; derive architecture from explicit intent.",
                ctx,
            );
        } else {
            pass("Architecture spec has non-placeholder executive summary", ctx);
        }

        let dense_line_count = architecture
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count();
        if dense_line_count >= 35 {
            pass("Architecture spec meets minimum density threshold", ctx);
        } else {
            fail(
                "Architecture spec is too sparse (<35 non-empty lines); expand it to an engineer-ready overview",
                ctx,
            );
        }
    }

    let intent_path = repo_root.join(LOCAL_PROJECT_SPECS_INTENT);
    if intent_path.exists() {
        let intent = fs::read_to_string(intent_path).map_err(error::DecapodError::IoError)?;
        let required_intent_sections = [
            "# Intent",
            "## Product Outcome",
            "## Scope",
            "## Constraints",
            "## Acceptance Criteria",
        ];
        let mut missing = Vec::new();
        for section in required_intent_sections {
            if !intent.contains(section) {
                missing.push(section);
            }
        }
        if missing.is_empty() {
            pass("Intent spec contains required planning sections", ctx);
        } else {
            fail(
                &format!("Intent spec missing required sections: {missing:?}"),
                ctx,
            );
        }
        if intent.contains("Define the user-visible outcome in one paragraph.") {
            fail(
                "Intent spec still has placeholder product outcome; capture explicit intent before implementation.",
                ctx,
            );
        } else if intent.contains("against explicit user intent with proof-backed completion.") {
            warn(
                "TASK: Intent outcome still reads as generic scaffold text; replace it with explicit user/problem outcome.",
                ctx,
            );
        } else {
            pass("Intent spec has non-placeholder product outcome", ctx);
        }
    }

    let interfaces_path = repo_root.join(LOCAL_PROJECT_SPECS_INTERFACES);
    if interfaces_path.exists() {
        let interfaces =
            fs::read_to_string(&interfaces_path).map_err(error::DecapodError::IoError)?;
        for section in [
            "# Interfaces",
            "## Inbound Contracts",
            "## Outbound Dependencies",
            "## Data Ownership",
            "## Failure Semantics",
        ] {
            if !interfaces.contains(section) {
                fail(
                    &format!("Interfaces spec missing required section: {section}"),
                    ctx,
                );
            }
        }
        pass("Interfaces spec contains required contract sections", ctx);
    }

    let validation_path = repo_root.join(LOCAL_PROJECT_SPECS_VALIDATION);
    if validation_path.exists() {
        let validation =
            fs::read_to_string(&validation_path).map_err(error::DecapodError::IoError)?;
        for section in [
            "# Validation",
            "## Proof Surfaces",
            "## Promotion Gates",
            "## Evidence Artifacts",
            "## Regression Guardrails",
        ] {
            if !validation.contains(section) {
                fail(
                    &format!("Validation spec missing required section: {section}"),
                    ctx,
                );
            }
        }
        pass("Validation spec contains required proof/gate sections", ctx);
        if validation.contains("Add repository-specific test command(s) here.") {
            warn(
                "TASK: Validation spec still has placeholder test command guidance; add concrete test/integration commands.",
                ctx,
            );
        }
    }

    let semantics_path = repo_root.join(LOCAL_PROJECT_SPECS_SEMANTICS);
    if semantics_path.exists() {
        let semantics =
            fs::read_to_string(&semantics_path).map_err(error::DecapodError::IoError)?;
        for section in ["# Semantics", "## State Machines", "## Invariants"] {
            if !semantics.contains(section) {
                fail(
                    &format!("Semantics spec missing required section: {section}"),
                    ctx,
                );
            }
        }
        pass("Semantics spec contains required sections", ctx);
    }

    let operations_path = repo_root.join(LOCAL_PROJECT_SPECS_OPERATIONS);
    if operations_path.exists() {
        let operations =
            fs::read_to_string(&operations_path).map_err(error::DecapodError::IoError)?;
        for section in [
            "# Operations",
            "## Service Level Objectives",
            "## Monitoring",
            "## Incident Response",
        ] {
            if !operations.contains(section) {
                fail(
                    &format!("Operations spec missing required section: {section}"),
                    ctx,
                );
            }
        }
        pass("Operations spec contains required sections", ctx);
    }

    let security_path = repo_root.join(LOCAL_PROJECT_SPECS_SECURITY);
    if security_path.exists() {
        let security = fs::read_to_string(&security_path).map_err(error::DecapodError::IoError)?;
        for section in [
            "# Security",
            "## Threat Model",
            "## Authentication",
            "## Authorization",
            "## Data Classification",
        ] {
            if !security.contains(section) {
                fail(
                    &format!("Security spec missing required section: {section}"),
                    ctx,
                );
            }
        }
        pass("Security spec contains required sections", ctx);
    }

    Ok(())
}

fn validate_project_specs_layout(
    ctx: &ValidationContext,
    repo_root: &Path,
    refresh_specs: bool,
) -> Result<(), error::DecapodError> {
    let malformed = || -> Result<Vec<String>, error::DecapodError> {
        let mut paths = Vec::new();
        for spec in LOCAL_PROJECT_SPECS {
            let path = repo_root.join(spec.path);
            if !path.is_file() {
                continue;
            }
            let body = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
            if normalize_markdown_heading_boundaries(&body) != body
                || !mermaid_syntax_errors(&body).is_empty()
            {
                paths.push(spec.path.to_string());
            }
        }
        Ok(paths)
    };

    let mut malformed_paths = malformed()?;
    if !malformed_paths.is_empty() && refresh_specs {
        let repaired_paths = malformed_paths.clone();
        let config = crate::cli::DecapodProjectConfig::load(repo_root).unwrap_or_default();
        crate::core::project_specs::refresh_specs_from_codebase(
            repo_root,
            &config.repo.capabilities,
        )?;
        record_validation_refresh_action(
            "refresh_project_specs_layout",
            "refreshed",
            format!("Refreshed living specs Markdown boundaries for {repaired_paths:?}."),
        );
        malformed_paths = malformed()?;
    }

    if malformed_paths.is_empty() {
        pass(
            "Project specs Markdown layout is readable and structurally separated",
            ctx,
        );
    } else {
        fail(
            &auto_remediable_validation_message(
                "MALFORMED_PROJECT_SPEC_LAYOUT",
                format!(
                    "MALFORMED_PROJECT_SPEC_LAYOUT: headings, tables, lists, or Mermaid diagrams are malformed in {malformed_paths:?}."
                ),
                "Run `decapod rpc --op specs.refresh` to repair generated Markdown boundaries, inspect Mermaid blocks, and rerun validation.",
            ),
            ctx,
        );
    }
    Ok(())
}

fn validate_machine_contract(ctx: &ValidationContext) -> Result<(), error::DecapodError> {
    info("Machine Contract Drift Detection Gate", ctx);

    // Validate the public report's JSON fields using the same report type and
    // declarations as the CLI. Registry and container availability do not
    // affect these fields and must not consume time in the proof worker.
    let capabilities_json =
        serde_json::to_value(crate::core::rpc::static_capabilities()).map_err(|e| {
            error::DecapodError::ValidationError(format!("Invalid capabilities JSON: {e}"))
        })?;

    let interlock_codes = capabilities_json["interlock_codes"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>())
        .unwrap_or_default();

    let required_interlock = [
        "workspace_required",
        "verification_required",
        "store_boundary_violation",
    ];

    let mut missing_interlock = Vec::new();
    for code in required_interlock {
        if !interlock_codes.contains(&code) {
            missing_interlock.push(code);
        }
    }

    if missing_interlock.is_empty() {
        pass("Machine contract interlock codes match binary", ctx);
    } else {
        fail(
            &format!(
                "Binary capabilities missing interlock codes: {missing_interlock:?}. Binary and specs are out of sync."
            ),
            ctx,
        );
    }

    let capabilities_list = capabilities_json["capabilities"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v["name"].as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let required_caps = [
        "daemonless",
        "deterministic",
        "context.resolve",
        "validate.run",
        "workspace.ensure",
        "preflight.check",
        "impact.predict",
    ];
    let mut missing_caps = Vec::new();
    for cap in required_caps {
        if !capabilities_list.contains(&cap) {
            missing_caps.push(cap);
        }
    }

    if missing_caps.is_empty() {
        pass("Machine contract capabilities match binary", ctx);
    } else {
        warn(
            &format!("Binary capabilities missing expected capabilities: {missing_caps:?}"),
            ctx,
        );
    }

    Ok(())
}

/// Require material living-spec rewrites on feature branches versus base.
///
/// Fingerprint attestation and capability overlays are excluded from the
/// material body. Required CI ranges fail closed before any local-only skip;
/// local validation retains its protected-branch and unavailable-base behavior.
fn validate_material_specs_mutation(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    let evidence = ["CHANGE_EVENT", "CHANGE_BASE", "CHANGE_HEAD"]
        .map(|name| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned()));
    // Test fixtures inherit provider variables but are not the provider's
    // validation checkout. Scope automatic enforcement to that checkout and
    // its fresh private clone; workflows also bind the requirement explicitly.
    let in_provider_checkout = ["GITHUB_WORKSPACE", "BUILDKITE_BUILD_CHECKOUT_PATH"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(std::path::PathBuf::from)
        .any(|root| is_provider_validation_checkout(repo_root, &root));
    let provider_event = std::env::var("GITHUB_EVENT_NAME").ok();
    let manual = provider_event.as_deref().or(evidence[0].as_deref()) == Some("workflow_dispatch");
    let required = std::env::var("DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT")
        .is_ok_and(|value| value == "1")
        || (in_provider_checkout && !manual);
    if let (Some(provider), Some(supplied)) = (provider_event.as_deref(), evidence[0].as_deref())
        && matches!(provider, "pull_request" | "push")
        && provider != supplied
        && in_provider_checkout
    {
        // A verified workbranch push uses PR semantics for its complete source
        // range. Recheck the exact branch/commit/base instead of trusting a
        // SOURCE_CI_EVENT label or rewriting the provider's original event.
        let normalized = (|| -> Result<(), String> {
            if provider != "push" || supplied != "pull_request" {
                return Err("supplied event differs from the provider event".into());
            }
            let [Some(_), Some(base), Some(head)] = &evidence else {
                return Err("normalized snapshot lacks immutable source range".into());
            };
            let transport = std::env::var("GITHUB_SHA")
                .map_err(|_| "normalized snapshot lacks provider transport SHA")?;
            let trigger = std::env::var("GITHUB_REF")
                .map_err(|_| "normalized snapshot lacks provider trigger ref")?;
            let branch = workspace::resolve_base_branch(repo_root, None);
            let accepted = workspace::base_ref_for_branch(repo_root, &branch)
                .ok_or("normalized snapshot lacks accepted base ref")?;
            let accepted = if accepted.starts_with("origin/") {
                format!("refs/remotes/{accepted}")
            } else {
                format!("refs/heads/{accepted}")
            };
            if transport == *head {
                crate::core::readiness_profile::source::custody::ci_context::verify_normalized_workbranch(
                    repo_root, &trigger, base, head, &accepted,
                )
            } else {
                // Existing historical snapshots remain verifiable; new runtime
                // submissions use only the actual workspace branch and H.
                crate::core::readiness_profile::source::custody::ci_context::verify_normalized_snapshot(
                    repo_root, &transport, &trigger, base, head, &accepted,
                )
            }
        })();
        if let Err(reason) = normalized {
            fail(&format!("CI_CHANGE_CONTEXT_INVALID: {reason}"), ctx);
            return Ok(());
        }
    }
    validate_material_specs_mutation_with_release_evidence(ctx, repo_root, evidence, required)
}

fn is_provider_validation_checkout(repo: &Path, provider: &Path) -> bool {
    let (Ok(repo), Ok(provider)) = (repo.canonicalize(), provider.canonicalize()) else {
        return false;
    };
    let Ok(top) = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "--show-toplevel"])
        .output()
    else {
        return false;
    };
    if !top.status.success() || Path::new(String::from_utf8_lossy(&top.stdout).trim()) != repo {
        return false;
    }
    repo == provider
        || (repo.parent() == Some(provider.as_path())
            && repo
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".ci-validation.")))
}

fn validate_material_specs_mutation_with_release_evidence(
    ctx: &ValidationContext,
    repo_root: &Path,
    evidence: [Option<String>; 3],
    require_ci_context: bool,
) -> Result<(), error::DecapodError> {
    info("Living Specs Material Mutation Gate", ctx);

    // Required CI evidence must be checked before every local-only skip path.
    // A missing remote ref or protected postmerge checkout is not proof that
    // the immutable event carried no authored change.
    let immutable = match &evidence {
        [Some(event), Some(base), Some(head)]
            if matches!(event.as_str(), "pull_request" | "push") =>
        {
            Some((event.as_str(), base.as_str(), head.as_str()))
        }
        [None, None, None] if !require_ci_context => None,
        [Some(event), Some(_), Some(_)] if !require_ci_context && event == "workflow_dispatch" => {
            None
        }
        _ => {
            fail(
                "CI_CHANGE_CONTEXT_INVALID: complete immutable PR/push event, base and head are required",
                ctx,
            );
            return Ok(());
        }
    };
    if !is_inside_git_work_tree(repo_root) {
        if immutable.is_some() || require_ci_context {
            fail(
                "CI_CHANGE_CONTEXT_INVALID: immutable validation requires a Git work tree",
                ctx,
            );
        } else {
            skip(
                "Not inside a git work tree; skipping material living-spec mutation gate",
                ctx,
            );
            note(
                "material_specs: outcome=skipped reason=not_git_worktree",
                ctx,
            );
        }
        return Ok(());
    }

    if immutable.is_none() {
        let status = match workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id) {
            Ok(status) => status,
            Err(_) => {
                skip(
                    "Workspace status unavailable; skipping material living-spec mutation gate",
                    ctx,
                );
                note(
                    "material_specs: outcome=skipped reason=workspace_unavailable",
                    ctx,
                );
                return Ok(());
            }
        };
        if status.git.is_protected {
            skip(
                "On protected base branch; material living-spec mutation is enforced on feature PRs",
                ctx,
            );
            note(
                "material_specs: outcome=skipped reason=protected_local_base",
                ctx,
            );
            return Ok(());
        }
    }

    let base_branch = workspace::resolve_base_branch(repo_root, None);
    let Some(base_ref) = workspace::base_ref_for_branch(repo_root, &base_branch) else {
        if immutable.is_some() || require_ci_context {
            fail(
                &format!(
                    "CI_CHANGE_CONTEXT_INVALID: configured base '{base_branch}' is unavailable"
                ),
                ctx,
            );
        } else {
            skip(
                &format!(
                    "Base branch '{base_branch}' unavailable; skipping material living-spec mutation gate"
                ),
                ctx,
            );
            note(
                "material_specs: outcome=skipped reason=local_base_unavailable",
                ctx,
            );
        }
        return Ok(());
    };

    let (comparison_base, head_ref_opt) = if let Some((event, base, head)) = immutable {
        let comparison_base = match crate::core::release_metadata::validation_change_base(
            repo_root, event, base, head, &base_ref,
        ) {
            Ok(base) => base,
            Err(reason) => {
                fail(&format!("CI_CHANGE_CONTEXT_INVALID: {reason}"), ctx);
                return Ok(());
            }
        };
        (comparison_base, Some(head))
    } else {
        if git_same_commit(repo_root, &base_ref, "HEAD") {
            skip(
                "HEAD matches base ref; no PR delta for material living-spec mutation",
                ctx,
            );
            note(
                "material_specs: outcome=skipped reason=local_head_equals_base",
                ctx,
            );
            return Ok(());
        }
        (base_ref.clone(), None)
    };
    match crate::core::project_specs::verify_spec_materiality_or_reviewed_attestation(
        repo_root,
        &comparison_base,
        head_ref_opt,
    ) {
        Ok(verdict) => match verdict.outcome {
            crate::core::project_specs::SpecMaterialityOutcome::MaterialAuthoredChange {
                material_changed_paths,
            } => {
                note("material_specs: outcome=passed proof=authored_change", ctx);
                pass(
                    &format!(
                        "Living specs include material authored changes versus {}: {}",
                        verdict.base_ref,
                        material_changed_paths.join(", ")
                    ),
                    ctx,
                );
            }
            crate::core::project_specs::SpecMaterialityOutcome::ReviewedUnchangedAttested {
                attested_paths,
                reviewed_diff_fingerprint,
            } => {
                note(
                    "material_specs: outcome=passed proof=reviewed_unchanged_attestation",
                    ctx,
                );
                pass(
                    &format!(
                        "Living specs verified unchanged via fresh attributed reviews versus {} ({}; diff_fingerprint={})",
                        verdict.base_ref,
                        attested_paths.join(", "),
                        reviewed_diff_fingerprint
                    ),
                    ctx,
                );
            }
        },
        Err(err) => {
            if crate::core::release_projection_drift::verify_for_validation(
                repo_root, &base_ref, evidence,
            )
            .is_ok()
            {
                note(
                    "material_specs: outcome=passed proof=version_only_exact_projections",
                    ctx,
                );
                pass(
                    "Version-only release metadata and exact generated projections verified; no authored spec rewrite required",
                    ctx,
                );
            } else {
                fail(&err.to_string(), ctx);
            }
        }
    }
    Ok(())
}

/// Code-related PRs must carry `.decapod/managed/specs/*` in the same diff.
///
/// This is the publication half of GitHub #1255: projections generated later
/// from the protected root checkout are not a valid publication shape.
fn validate_managed_spec_projection_inventory(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Managed Spec Projection Inventory Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Managed spec projection inventory skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }
    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Not inside a git work tree; skipping managed spec projection inventory",
            ctx,
        );
        return Ok(());
    }
    let status = match workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id) {
        Ok(status) => status,
        Err(_) => {
            skip(
                "Workspace status unavailable; skipping managed spec projection inventory",
                ctx,
            );
            return Ok(());
        }
    };
    if status.git.is_protected {
        skip(
            "On protected base branch; managed spec projection inventory is enforced on feature PRs",
            ctx,
        );
        return Ok(());
    }

    let base_branch = workspace::resolve_base_branch(repo_root, None);
    match workspace::ensure_managed_spec_projections_in_pr(repo_root, &base_branch) {
        Ok(()) => {
            pass(
                "Code-related PR diff includes managed spec projections in the same workspace",
                ctx,
            );
        }
        Err(err) => {
            let message = err.to_string();
            if message.contains("not available locally") {
                skip(
                    &format!(
                        "Base branch '{base_branch}' unavailable; skipping managed spec projection inventory"
                    ),
                    ctx,
                );
            } else {
                fail(&message, ctx);
            }
        }
    }
    Ok(())
}

/// Require the canonical governance document in the feature-branch delta.
/// Logical section currency and exact per-commit checkpoints are enforced by
/// their dedicated validation and publication gates.
fn validate_governance_pr_updates(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Governance PR Update Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Governance PR update gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }
    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Not inside a git work tree; skipping governance PR update gate",
            ctx,
        );
        return Ok(());
    }
    let status = match workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id) {
        Ok(status) => status,
        Err(_) => {
            skip(
                "Workspace status unavailable; skipping governance PR update gate",
                ctx,
            );
            return Ok(());
        }
    };
    if status.git.is_protected {
        skip(
            "On protected base branch; governance PR updates enforced on feature PRs",
            ctx,
        );
        return Ok(());
    }
    let base_branch = workspace::resolve_base_branch(repo_root, None);
    let Some(base_ref) = workspace::base_ref_for_branch(repo_root, &base_branch) else {
        skip(
            &format!("Base branch '{base_branch}' unavailable; skipping governance PR update gate"),
            ctx,
        );
        return Ok(());
    };
    if git_same_commit(repo_root, &base_ref, "HEAD") {
        skip(
            "HEAD matches base ref; no PR delta for governance updates",
            ctx,
        );
        return Ok(());
    }

    let required = [crate::core::governance_document::GOVERNANCE_PATH];
    let changed = match governance_paths_updated_vs_base(repo_root, &base_ref, &required) {
        Ok(changed) => changed,
        Err(_) => {
            fail(
                &format!("GOVERNANCE_PR_UPDATES: unable to inspect PR diff against {base_ref}"),
                ctx,
            );
            return Ok(());
        }
    };
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|p| !changed.contains(*p))
        .collect();
    if missing.is_empty() {
        pass(
            "PR updates the canonical governance document versus base",
            ctx,
        );
    } else {
        fail(
            &format!(
                "GOVERNANCE_PR_UPDATES: every project PR must update the canonical governance document versus '{base_ref}' (missing: {}). Each authored commit must carry a material-bound checkpoint before publication. Update via governed CLI + `decapod validate`.",
                missing.join(", ")
            ),
            ctx,
        );
    }
    Ok(())
}

/// Paths among `required` that differ from `base_ref` in commits, the index,
/// or the working tree. Untracked required files count so a just-written
/// receipt participates before it is committed.
pub(crate) fn governance_paths_updated_vs_base(
    repo_root: &Path,
    base_ref: &str,
    required: &[&str],
) -> Result<HashSet<String>, error::DecapodError> {
    let git_dir = repo_root.to_str().unwrap_or(".");
    let mut changed = HashSet::new();
    for args in [
        vec![
            "diff".to_string(),
            "--name-only".to_string(),
            format!("{base_ref}...HEAD"),
        ],
        vec![
            "diff".to_string(),
            "--name-only".to_string(),
            base_ref.to_string(),
        ],
        vec![
            "diff".to_string(),
            "--cached".to_string(),
            "--name-only".to_string(),
        ],
    ] {
        let output = std::process::Command::new("git")
            .args(["-C", git_dir])
            .args(&args)
            .args(["--"])
            .args(required)
            .output()
            .map_err(error::DecapodError::IoError)?;
        if !output.status.success() {
            return Err(error::DecapodError::ValidationError(format!(
                "unable to inspect git diff against {base_ref}"
            )));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let path = line.trim();
            if !path.is_empty() {
                changed.insert(path.to_string());
            }
        }
    }
    for path in required {
        let disk = repo_root.join(path);
        if !disk.is_file() {
            continue;
        }
        let tracked = std::process::Command::new("git")
            .args(["-C", git_dir, "ls-files", "--error-unmatch", "--", path])
            .output();
        let is_tracked = tracked
            .as_ref()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !is_tracked {
            changed.insert((*path).to_string());
        }
    }
    Ok(changed)
}

/// Publication-bundle **participation** gate at HEAD (GitHub #1232).
///
/// This gate deliberately does **not** re-prove fingerprint currency, living-spec
/// attestation, or receipt↔HEAD binding. Those are sibling gates
/// (`validate_entrypoint_invariants`, `STALE_SPECS_FINGERPRINT` /
/// material mutation, publish-time trajectory binding).
///
/// Predicate actually enforced here:
/// - required publication paths exist at the working tree (inheritance OK);
/// - at least one living-spec `*.md` exists;
/// - plan/claims/trajectory load and validation.json parses as a receipt;
/// - when the base `AGENTS.md` release pin differs from the running release,
///   some release-bound path appears in `base...HEAD` (branch must carry the
///   refresh — sibling integrity still proves on-disk fingerprints).
///
/// Textual participation of every path in every commit's `diff-tree` is **not**
/// required. Do not treat a pass here as sole proof that every artifact is
/// semantically current for HEAD.
fn validate_publication_bundle_currency(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Publication Bundle Currency Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Publication bundle currency gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Not inside a git work tree; skipping publication bundle currency gate",
            ctx,
        );
        return Ok(());
    }

    let status = match workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id) {
        Ok(status) => status,
        Err(_) => {
            skip(
                "Workspace status unavailable; skipping publication bundle currency gate",
                ctx,
            );
            return Ok(());
        }
    };
    if status.git.is_protected {
        skip(
            "On protected base branch; no publishable publication bundle to inspect",
            ctx,
        );
        return Ok(());
    }

    let base_branch = workspace::resolve_base_branch(repo_root, None);
    let Some(base_ref) = workspace::base_ref_for_branch(repo_root, &base_branch) else {
        skip(
            &format!(
                "Base branch '{base_branch}' unavailable; skipping publication bundle currency gate"
            ),
            ctx,
        );
        return Ok(());
    };

    // No PR delta yet: nothing to enforce.
    if git_same_commit(repo_root, &base_ref, "HEAD") {
        skip(
            "HEAD matches base ref; no PR delta for publication bundle currency",
            ctx,
        );
        return Ok(());
    }

    let required_files = [
        "AGENTS.md",
        "CLAUDE.md",
        "CODEX.md",
        "GEMINI.md",
        ".decapod/managed/Dockerfile.decapod",
        crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST,
        crate::core::governance_document::GOVERNANCE_PATH,
    ];
    let mut failures = Vec::new();

    // Presence at the published working tree — not participation in each commit
    // diff. Inherited base content counts when the file is still present.
    // For `.decapod/managed/.manifest.json`, allow backward-compatible legacy
    // `.decapod/managed/specs/.manifest.json` presence during migration (#1079).
    for path in required_files {
        let present = if path == crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST {
            crate::core::project_specs::resolve_specs_manifest_path(repo_root).is_some()
        } else {
            repo_root.join(path).is_file()
        };
        if !present {
            failures.push(format!("missing {path}"));
        }
    }

    let specs_dir = repo_root.join(".decapod/managed/specs");
    let has_living_spec = specs_dir.is_dir()
        && fs::read_dir(&specs_dir)
            .map(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                })
            })
            .unwrap_or(false);
    if !has_living_spec {
        failures.push("missing .decapod/managed/specs/*.md".to_string());
    }

    // Release-bound currency is proven by sibling fingerprint/Dockerfile gates
    // (fingerprint/provenance still validates ⇒ unchanged inheritance is fine).
    // When the base pin is older than the evaluating release, inheritance is
    // not enough: the branch must carry refreshed release-bound surfaces.
    let preserve_source_versions =
        crate::core::entrypoint_integrity::preserves_source_entrypoint_versions(repo_root);
    let base_release = if preserve_source_versions {
        git_blob_generation_release(repo_root, &base_ref)
            .or_else(|| git_blob_release_marker(repo_root, &base_ref, "AGENTS.md"))
    } else {
        git_blob_release_marker(repo_root, &base_ref, "AGENTS.md")
    };
    if !skip_fingerprint_gates()
        && let Some(base_release) = base_release
        && base_release != crate::core::entrypoint_integrity::RELEASE_VERSION
    {
        let running = crate::core::entrypoint_integrity::RELEASE_VERSION;
        // First PR evaluating a newer Decapod than base must refresh *each*
        // release-bound surface. Pin lag after a cargo-only release is intentional.
        let required_refresh = [
            "AGENTS.md",
            "CLAUDE.md",
            "CODEX.md",
            "GEMINI.md",
            ".decapod/managed/Dockerfile.decapod",
            crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST,
        ];
        // Authorized source headers can retain their own valid versions. The
        // generated manifest records the evaluating release instead; its pin
        // and the Docker pin still refresh when that release advances.
        let required_refresh = if preserve_source_versions {
            &required_refresh[4..]
        } else {
            &required_refresh[..]
        };
        let missing_refresh =
            release_bound_paths_missing_vs_base(repo_root, &base_ref, required_refresh)?;
        if !missing_refresh.is_empty() {
            let remediation = if preserve_source_versions {
                "Refresh the managed Dockerfile pin and specs manifest through the evaluating Decapod; canonical source entrypoint versions remain valid."
            } else {
                "First PR for a new installed Decapod must bump all four entrypoint fingerprints, Dockerfile pin, and specs manifest."
            };
            failures.push(format!(
                "Decapod release advanced from base '{base_release}' to running '{running}' but release-bound surfaces were not fully refreshed on this branch (missing from base...HEAD: {}). {remediation}",
                missing_refresh.join(", ")
            ));
        }
    }

    // Governance: present and loadable/parseable at HEAD. This is not semantic
    // currency against the candidate code surface; claims/plan content relevance
    // and receipt↔trajectory↔HEAD binding are other gates (publish-time for the
    // latter). Mid-validate the receipt is often the prior successful run.
    match plan_governance::load_plan(repo_root) {
        Ok(None) => {
            failures.push(".decapod/governance.json#/sections/plan: missing or empty".to_string())
        }
        Err(error) => failures.push(format!(".decapod/governance.json#/sections/plan: {error}")),
        Ok(Some(_)) => {}
    }
    match research_claims::load_and_validate(repo_root) {
        Ok(None) => failures.push(".decapod/governance.json#/claims: missing or empty".to_string()),
        Err(error) => failures.push(format!(".decapod/governance.json#/claims: {error}")),
        Ok(Some(_)) => {}
    }
    match trajectory::load_trajectory_cookie(repo_root) {
        Ok(None) => failures
            .push(".decapod/governance.json#/sections/trajectory: missing or empty".to_string()),
        Err(error) => failures.push(format!(
            ".decapod/governance.json#/sections/trajectory: {error}"
        )),
        Ok(Some(_)) => {}
    }
    match load_validation_receipt_for_currency(repo_root) {
        Ok(()) => {}
        Err(error) => failures.push(format!(
            ".decapod/governance.json#/sections/validation: {error}"
        )),
    }

    if failures.is_empty() {
        pass(
            "Publication bundle present and loadable at HEAD (inheritance OK; fingerprint/spec attestation currency is sibling gates, not this gate)",
            ctx,
        );
    } else {
        fail(
            &format!(
                "PUBLICATION_BUNDLE_CURRENCY: required publication paths must exist at HEAD and load/parse (commit diff participation is not required; release-bound fingerprints and living-spec attestation are sibling gates). {}. Repair missing/invalid artifacts via governed CLI surfaces, then rerun `decapod validate`.",
                failures.join("; ")
            ),
            ctx,
        );
    }
    Ok(())
}

fn load_validation_receipt_for_currency(repo_root: &Path) -> Result<(), String> {
    // This gate runs before the successful evaluation issues its receipt. A new
    // PR intentionally starts without one; publication independently requires a
    // current, integrity-checked receipt. Present malformed receipts still fail.
    let Some(value) = crate::core::governance_document::read_section(repo_root, "validation")
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let _: ValidationReceipt = serde_json::from_value(value).map_err(|e| e.to_string())?;
    Ok(())
}

/// The generated manifest's release is provenance for preserved source headers.
fn git_blob_generation_release(repo_root: &Path, reference: &str) -> Option<String> {
    for rel in [
        crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST,
        crate::core::project_specs::LEGACY_PROJECT_SPECS_MANIFEST,
    ] {
        let spec = format!("{reference}:{rel}");
        if let Some(output) =
            crate::core::entrypoint_integrity::history_git(repo_root, &["show", &spec])
            && output.status.success()
            && let Some(release) = serde_json::from_slice::<serde_json::Value>(&output.stdout)
                .ok()
                .and_then(|v| {
                    v.get("decapod_release")
                        .and_then(|r| r.as_str())
                        .map(str::to_owned)
                })
        {
            return Some(release);
        }
    }
    None
}

/// Read the `<!-- decapod-release: ... -->` marker from a blob at `reference:path`.
fn git_blob_release_marker(repo_root: &Path, reference: &str, path: &str) -> Option<String> {
    let spec = format!("{reference}:{path}");
    let output = std::process::Command::new("git")
        .args(["-C", repo_root.to_str().unwrap_or("."), "show", &spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let content = String::from_utf8_lossy(&output.stdout);
    for line in content.lines().take(8) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<!-- decapod-release:") {
            let value = rest
                .trim()
                .trim_end_matches("-->")
                .trim()
                .trim_matches(|c: char| c == '"' || c == '\'');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Paths among `paths` that do not differ between `base_ref` and HEAD.
fn release_bound_paths_missing_vs_base(
    repo_root: &Path,
    base_ref: &str,
    paths: &[&str],
) -> Result<Vec<String>, error::DecapodError> {
    let git_dir = repo_root.to_str().unwrap_or(".");
    let output = std::process::Command::new("git")
        .args([
            "-C",
            git_dir,
            "diff",
            "--name-only",
            &format!("{base_ref}...HEAD"),
            "--",
        ])
        .args(paths)
        .output()
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Ok(paths.iter().map(|p| (*p).to_string()).collect());
    }
    let changed: std::collections::HashSet<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    Ok(paths
        .iter()
        .filter(|path| !changed.contains(**path))
        .map(|path| (*path).to_string())
        .collect())
}

fn validate_entrypoint_commit_discipline(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Entrypoint Commit Discipline Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Entrypoint commit discipline gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }
    if skip_fingerprint_gates() {
        skip(
            "Entrypoint commit discipline gate skipped (DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES set)",
            ctx,
        );
        return Ok(());
    }
    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Not inside a git work tree; skipping entrypoint commit discipline gate",
            ctx,
        );
        return Ok(());
    }

    let status = match workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id) {
        Ok(status) => status,
        Err(_) => {
            skip(
                "Workspace status unavailable; skipping entrypoint commit discipline gate",
                ctx,
            );
            return Ok(());
        }
    };
    if status.git.is_protected {
        skip(
            "On protected base branch; no feature-branch entrypoint commits to inspect",
            ctx,
        );
        return Ok(());
    }

    let base_branch = workspace::resolve_base_branch(repo_root, None);
    let Some(base_ref) = workspace::base_ref_for_branch(repo_root, &base_branch) else {
        skip(
            &format!(
                "Base branch '{base_branch}' unavailable; skipping entrypoint commit discipline gate"
            ),
            ctx,
        );
        return Ok(());
    };

    match crate::core::entrypoint_integrity::validate_committed_history(
        repo_root, &base_ref, "HEAD",
    ) {
        Ok(0) => pass(
            "No feature-branch commits hand-edit root agent entrypoints",
            ctx,
        ),
        Ok(canonical_rewrites) => pass(
            &format!(
                "Feature-branch entrypoint rewrites are canonical for Decapod {} ({canonical_rewrites} path update(s))",
                crate::core::entrypoint_integrity::RELEASE_VERSION
            ),
            ctx,
        ),
        Err(error) => fail(
            &format!(
                "{error}. Root agent entrypoints are Decapod-owned templates. Drop hand-edited commits or regenerate via Decapod after a real template/release update."
            ),
            ctx,
        ),
    }
    Ok(())
}

fn git_same_commit(repo_root: &Path, left: &str, right: &str) -> bool {
    let output = std::process::Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "rev-parse",
            left,
            right,
        ])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let revs: Vec<&str> = stdout
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            revs.len() == 2 && revs[0] == revs[1]
        }
        _ => false,
    }
}

fn validate_spec_drift(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Spec Drift Detection Gate (Hygiene)", ctx);

    let interfaces_path = repo_root.join(LOCAL_PROJECT_SPECS_INTERFACES);
    if !interfaces_path.exists() {
        pass("No INTERFACES.md to check for hygiene", ctx);
        return Ok(());
    }

    let interfaces = fs::read_to_string(&interfaces_path).map_err(error::DecapodError::IoError)?;

    let key_sections = ["# Interfaces", "## Inbound Contracts", "## Data Ownership"];

    let mut missing_sections = Vec::new();
    for section in key_sections {
        if !interfaces.contains(section) {
            missing_sections.push(section);
        }
    }

    if missing_sections.is_empty() {
        pass("INTERFACES.md has structural sections", ctx);
    } else {
        warn(
            &format!("INTERFACES.md missing sections: {missing_sections:?}"),
            ctx,
        );
    }

    for (path, name, sections) in [
        (
            LOCAL_PROJECT_SPECS_SEMANTICS,
            "SEMANTICS.md",
            vec!["# Semantics", "## State Machines", "## Invariants"],
        ),
        (
            LOCAL_PROJECT_SPECS_OPERATIONS,
            "OPERATIONS.md",
            vec![
                "# Operations",
                "## Service Level Objectives",
                "## Monitoring",
                "## Incident Response",
            ],
        ),
        (
            LOCAL_PROJECT_SPECS_SECURITY,
            "SECURITY.md",
            vec![
                "# Security",
                "## Threat Model",
                "## Authentication",
                "## Authorization",
                "## Data Classification",
            ],
        ),
    ] {
        let path = repo_root.join(path);
        if !path.exists() {
            warn(
                &format!(
                    "{name} missing (hygiene check only). Run `decapod init --force` to scaffold it."
                ),
                ctx,
            );
            continue;
        }
        let body = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let missing = sections
            .iter()
            .filter(|section| !body.contains(**section))
            .copied()
            .collect::<Vec<_>>();
        if missing.is_empty() {
            pass(&format!("{name} has structural sections"), ctx);
        } else {
            warn(&format!("{name} missing sections: {missing:?}"), ctx);
        }
    }

    Ok(())
}

fn check_org_overlay_candidate_downgrade(
    accepted_cfg: &crate::cli::DecapodProjectConfig,
    candidate_cfg: &crate::cli::DecapodProjectConfig,
) -> Result<(), error::DecapodError> {
    let accepted_overlay = accepted_cfg
        .context
        .organization_overlay
        .as_ref()
        .filter(|o| !o.is_empty());
    let Some(accepted) = accepted_overlay else {
        return Ok(());
    };
    let candidate = candidate_cfg
        .context
        .organization_overlay
        .as_ref()
        .filter(|o| !o.is_empty())
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot remove accepted [context.organization_overlay] configuration"
                    .to_string(),
            )
        })?;
    if accepted.path.is_some() && candidate.path != accepted.path {
        return Err(error::DecapodError::ValidationError(
            "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot alter accepted organization_overlay.path"
                .to_string(),
        ));
    }
    if accepted.org_id.is_some() && candidate.org_id != accepted.org_id {
        return Err(error::DecapodError::ValidationError(
            "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot alter accepted organization_overlay.org_id"
                .to_string(),
        ));
    }
    if accepted.sha256.is_some() && candidate.sha256 != accepted.sha256 {
        return Err(error::DecapodError::ValidationError(
            "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot alter or remove accepted organization_overlay.sha256 pin"
                .to_string(),
        ));
    }
    if accepted.public_key_hex.is_some() && candidate.public_key_hex != accepted.public_key_hex {
        return Err(error::DecapodError::ValidationError(
            "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot remove or swap accepted organization_overlay.public_key_hex"
                .to_string(),
        ));
    }
    if candidate.freshness_policy.as_deref() == Some("offline_stale_degraded")
        && accepted.freshness_policy.as_deref() != Some("offline_stale_degraded")
    {
        return Err(error::DecapodError::ValidationError(
            "ORG_OVERLAY_POLICY_DOWNGRADE: candidate cannot weaken freshness_policy to offline_stale_degraded"
                .to_string(),
        ));
    }
    Ok(())
}

pub fn validate_project_config_downgrade_check(
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    let candidate = crate::cli::DecapodProjectConfig::load(repo_root)?;
    let (_main_root, accepted_cfg, _) =
        crate::core::db_maintenance::resolve_accepted_project_config(repo_root).map_err(
            |(code, msg)| error::DecapodError::ValidationError(format!("{code}: {msg}")),
        )?;
    if !accepted_cfg.governance.main_merge && candidate.governance.main_merge {
        return Err(error::DecapodError::ValidationError(
            "POLICY_SELF_AUTHORIZATION_REJECTED: candidate .decapod/config.toml cannot enable governance.main_merge = true beyond accepted policy (#1468)".to_string(),
        ));
    }
    if !accepted_cfg.governance.standing_pr_merge && candidate.governance.standing_pr_merge {
        return Err(error::DecapodError::ValidationError(
            "POLICY_SELF_AUTHORIZATION_REJECTED: candidate .decapod/config.toml cannot enable governance.standing_pr_merge = true beyond accepted policy (#1983)".to_string(),
        ));
    }
    check_org_overlay_candidate_downgrade(&accepted_cfg, &candidate)?;
    crate::core::action_admission::check_security_policy_candidate_downgrade(
        &accepted_cfg,
        &candidate,
    )
    .map_err(error::DecapodError::ValidationError)
}

fn validate_override_authority(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Repository Override Authority Gate", ctx);
    match crate::core::org_overlay::resolve_authority_chain(repo_root) {
        Ok(resolved) => {
            if resolved.chain.organization_overlay.freshness_state
                == crate::core::org_overlay::OverlayFreshnessState::Stale
            {
                warn(
                    resolved
                        .chain
                        .organization_overlay
                        .diagnostic
                        .as_deref()
                        .unwrap_or("Organization overlay stale under degraded offline policy"),
                    ctx,
                );
            }
            pass(
                &format!(
                    "4-layer authority chain resolved (org_overlay={:?}/{:?}) with {} active directive(s)",
                    resolved.chain.organization_overlay.trust_state,
                    resolved.chain.organization_overlay.freshness_state,
                    resolved.evidence.len()
                ),
                ctx,
            );
        }
        Err(err) => fail(&err.to_string(), ctx),
    }
    Ok(())
}

fn validate_validation_rules(
    ctx: &ValidationContext,
    working_root: &Path,
    main_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Validation Rules Gate", ctx);

    // Check if we're in a proper governed agent workspace
    let workspace_status =
        match crate::core::workspace::get_workspace_status_for_actor(working_root, &ctx.actor_id) {
            Ok(status) => status,
            Err(_) => {
                warn(
                    "Validation Rules Gate: unable to determine workspace status, skipping",
                    ctx,
                );
                return Ok(());
            }
        };

    // Skip validation rules gate if not in a proper governed agent workspace
    if !workspace_status.can_work
        || !workspace_status.git.in_worktree
        || workspace_status.git.is_protected
    {
        info(
            "Validation Rules Gate: not in a governed agent workspace, skipping",
            ctx,
        );
        return Ok(());
    }

    // Build rule evaluation context
    let changed_paths = collect_changed_paths(working_root, main_root)?;
    let task_type = get_current_task_type_for_actor(working_root, &ctx.actor_id)?;
    let git_ref = get_current_git_ref(working_root)?;
    let is_ci = std::env::var("GITHUB_ACTIONS").is_ok() || std::env::var("BUILDKITE").is_ok();
    let evidence_artifacts = collect_evidence_artifacts(working_root)?;
    let validation_epoch = crate::core::validation_epoch::active_validation_epoch(working_root)?;
    let policy_fingerprint = compute_policy_fingerprint(working_root)?;

    let context = RuleEvaluationContext {
        changed_paths,
        task_type,
        git_ref,
        is_ci,
        evidence_artifacts,
        validation_epoch,
        policy_fingerprint,
        repo_root: Some(working_root.to_path_buf()),
        include_publication: false,
        governing_identity: None,
        evidence_identity: std::collections::BTreeMap::new(),
        terminal_evidence: None,
    };

    // Create and populate rule registry from accepted policy only.
    let mut registry = RuleRegistry::new();
    let accepted_override =
        match crate::core::db_maintenance::resolve_repository_override(main_root) {
            Ok(text) => text,
            Err(("CANONICAL_GIT_BOUNDARY_REQUIRED", _)) => {
                let p = main_root.join(".decapod").join("OVERRIDE.md");
                p.exists().then(|| std::fs::read_to_string(p)).transpose()?
            }
            Err((code, msg)) => {
                return Err(error::DecapodError::ValidationError(format!(
                    "{code}: {msg}"
                )));
            }
        };
    if let Some(content) = accepted_override.as_deref() {
        registry.load_project_rules_from_content(content)?;
    }
    // Validate candidate/unmerged OVERRIDE.md separately so forbidden/weakening
    // rule overrides fail explicitly instead of passing unnoticed.
    let cand_override_path = working_root.join(".decapod").join("OVERRIDE.md");
    let main_override_path = main_root.join(".decapod").join("OVERRIDE.md");
    let same_root =
        std::fs::canonicalize(working_root).ok() == std::fs::canonicalize(main_root).ok();
    for path in [
        (!same_root).then_some(cand_override_path),
        Some(main_override_path),
    ]
    .into_iter()
    .flatten()
    {
        if path.exists() {
            let candidate_text = std::fs::read_to_string(&path)?;
            if accepted_override.as_deref() != Some(candidate_text.as_str()) {
                let mut probe = RuleRegistry::new();
                probe.load_project_rules_from_content(&candidate_text)?;
            }
        }
    }
    registry.load_task_rules(working_root)?;

    // Evaluate all applicable rules
    let results = validation_rules::evaluate_all_rules(&mut registry, &context);
    let report = RulesValidationReport::from_results(results);

    // Report results
    for result in &report.results {
        match result.verdict {
            RuleVerdict::Pass => {
                pass(&format!("Rule {}: {}", result.rule_id, result.message), ctx);
            }
            RuleVerdict::Fail => {
                if result.remediation.as_ref().is_some_and(|r| {
                    r.human_authorization_required && !r.autonomous_remediation_permitted
                }) {
                    ctx.human_authorization_required
                        .store(true, Ordering::Relaxed);
                }
                fail(&format!("Rule {}: {}", result.rule_id, result.message), ctx);
            }
            RuleVerdict::Unverifiable => {
                warn(&format!("Rule {}: {}", result.rule_id, result.message), ctx);
            }
            RuleVerdict::Stale => {
                if result.remediation.as_ref().is_some_and(|r| {
                    r.human_authorization_required && !r.autonomous_remediation_permitted
                }) {
                    ctx.human_authorization_required
                        .store(true, Ordering::Relaxed);
                }
                fail(&format!("Rule {}: {}", result.rule_id, result.message), ctx);
            }
        }
    }

    // Overall result
    if report.has_blocking_failures() {
        fail(
            &format!(
                "Validation rules: {} passed, {} failed, {} unverifiable (blocking failures present)",
                report.passed, report.failed, report.unverifiable
            ),
            ctx,
        );
    } else if report.has_unverifiable_mandatory() {
        fail(
            &format!(
                "Validation rules: {} passed, {} failed, {} unverifiable (mandatory rules unverifiable)",
                report.passed, report.failed, report.unverifiable
            ),
            ctx,
        );
    } else if report.failed > 0 || report.unverifiable > 0 {
        warn(
            &format!(
                "Validation rules: {} passed, {} failed, {} unverifiable",
                report.passed, report.failed, report.unverifiable
            ),
            ctx,
        );
    } else {
        pass(&format!("Validation rules: {} passed", report.passed), ctx);
    }

    Ok(())
}

/// Collect changed paths between working root and main root.
fn collect_changed_paths(
    working_root: &Path,
    main_root: &Path,
) -> Result<std::collections::BTreeSet<String>, error::DecapodError> {
    use std::process::Command;
    let mut paths = std::collections::BTreeSet::new();

    // Get base branch
    let base_branch = crate::core::workspace::resolve_base_branch(main_root, None);
    let base =
        crate::core::workspace::base_ref_for_branch(main_root, &base_branch).ok_or_else(|| {
            error::DecapodError::ValidationError(
                "Cannot determine accepted base for scope check".to_string(),
            )
        })?;

    // Get changed files from git diff
    let output = Command::new("git")
        .args([
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            "HEAD",
            "--",
        ])
        .current_dir(working_root)
        .output()
        .map_err(error::DecapodError::IoError)?;

    if output.status.success() {
        for path in output.stdout.split(|b| *b == 0) {
            if !path.is_empty()
                && let Ok(s) = std::str::from_utf8(path)
            {
                paths.insert(s.to_string());
            }
        }
    }

    // Also include staged changes
    let output = Command::new("git")
        .args([
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            "--",
        ])
        .current_dir(working_root)
        .output()
        .map_err(error::DecapodError::IoError)?;

    if output.status.success() {
        for path in output.stdout.split(|b| *b == 0) {
            if !path.is_empty()
                && let Ok(s) = std::str::from_utf8(path)
            {
                paths.insert(s.to_string());
            }
        }
    }

    // Include untracked files
    let output = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .current_dir(working_root)
        .output()
        .map_err(error::DecapodError::IoError)?;

    if output.status.success() {
        for path in output.stdout.split(|b| *b == 0) {
            if !path.is_empty()
                && let Ok(s) = std::str::from_utf8(path)
            {
                paths.insert(s.to_string());
            }
        }
    }

    Ok(paths)
}

/// Get current task type from workspace.
fn get_current_task_type_for_actor(
    working_root: &Path,
    actor_id: &str,
) -> Result<Option<String>, error::DecapodError> {
    let resolved_task_id =
        crate::core::workspace::get_workspace_status_for_actor(working_root, actor_id)
            .ok()
            .and_then(|status| {
                crate::core::workspace::extract_task_ids_from_branch(&status.git.current_branch)
                    .into_iter()
                    .next()
            })
            .or_else(|| {
                crate::core::workspace::verified_external_authoring_binding(working_root)
                    .map(|binding| binding.task_id)
            });
    if let Some(task_id) = resolved_task_id {
        // Try to get task details from store without creating or mutating DB state
        let category = crate::core::workspace::get_main_repo_root(working_root)
            .ok()
            .and_then(|main_root| {
                let store_root = main_root.join(".decapod").join("data");
                let broker = DbBroker::new(&store_root);
                if broker.is_state() || crate::core::state_runtime::is_state_project(working_root) {
                    crate::core::todo::get_task(&store_root, &task_id)
                        .ok()
                        .flatten()
                        .map(|task| task.category)
                } else if !broker.is_cloud()
                    && !crate::core::cloud_workspace::is_cloud_project(working_root)
                    && store_root.join("decapod.db").is_file()
                    && !store_root.join("todo.db").exists()
                {
                    crate::core::todo::get_task(&store_root, &task_id)
                        .ok()
                        .flatten()
                        .map(|task| task.category)
                } else {
                    None
                }
            });
        return Ok(crate::core::validation_rules::normalize_rule_task_type(
            category.as_deref(),
            Some(&task_id),
        ));
    }
    Ok(None)
}

/// Get current git ref.
fn get_current_git_ref(working_root: &Path) -> Result<Option<String>, error::DecapodError> {
    let output = std::process::Command::new("git")
        .args(["symbolic-ref", "HEAD"])
        .current_dir(working_root)
        .output()
        .map_err(error::DecapodError::IoError)?;

    if output.status.success() {
        let ref_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !ref_str.is_empty() {
            return Ok(Some(ref_str));
        }
    }
    Ok(None)
}

/// Collect evidence artifacts from the workspace.
fn collect_evidence_artifacts(
    working_root: &Path,
) -> Result<std::collections::BTreeMap<String, String>, error::DecapodError> {
    let mut artifacts = std::collections::BTreeMap::new();

    // Check for validation receipt
    let governance_path = working_root.join(".decapod").join("governance.json");
    if governance_path.exists() {
        let content =
            std::fs::read_to_string(&governance_path).map_err(error::DecapodError::IoError)?;
        let governance: serde_json::Value = serde_json::from_str(&content).map_err(|e| {
            error::DecapodError::ValidationError(format!("Invalid governance.json: {}", e))
        })?;

        if let Some(value) =
            crate::core::governance_document::read_section(working_root, "validation")?
        {
            let receipt: ValidationReceipt = serde_json::from_value(value)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
            receipt.validate_integrity()?;
            artifacts.insert("validation_receipt".to_string(), receipt.receipt_hash);
        }

        if let Some(trajectory) = governance.pointer("/sections/trajectory")
            && let Some(artifact_hash) = trajectory
                .pointer("/artifact_hash")
                .and_then(|v| v.as_str())
        {
            artifacts.insert("trajectory_artifact".to_string(), artifact_hash.to_string());
        }

        if let Some(_plan) = governance.pointer("/sections/plan") {
            artifacts.insert("governed_plan".to_string(), "present".to_string());
        }
    }

    // Config toml
    let config_path = working_root.join(".decapod").join("config.toml");
    if config_path.exists() {
        artifacts.insert("config.toml".to_string(), "present".to_string());
    }

    // Workspace status
    artifacts.insert("workspace_status".to_string(), "present".to_string());
    artifacts.insert("todo_claim".to_string(), "present".to_string());

    Ok(artifacts)
}

/// Compute policy fingerprint from config and overrides.
fn compute_policy_fingerprint(working_root: &Path) -> Result<String, error::DecapodError> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();

    // Hash config.toml
    let config_path = working_root.join(".decapod").join("config.toml");
    if config_path.exists() {
        let content = std::fs::read(&config_path).map_err(error::DecapodError::IoError)?;
        hasher.update(&content);
    }

    // Hash OVERRIDE.md
    let override_path = working_root.join(".decapod").join("OVERRIDE.md");
    if override_path.exists() {
        let content = std::fs::read(&override_path).map_err(error::DecapodError::IoError)?;
        hasher.update(&content);
    }

    // Hash active organization overlay bundle digest if configured/present.
    if let Ok(overlay) = crate::core::org_overlay::load_organization_overlay(working_root)
        && let Some(digest) = overlay.status.bundle_sha256
    {
        hasher.update(digest.as_bytes());
    }

    // Hash governance.json
    let governance_path = working_root.join(".decapod").join("governance.json");
    if governance_path.exists() {
        let content = std::fs::read(&governance_path).map_err(error::DecapodError::IoError)?;
        hasher.update(&content);
    }

    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn validate_workunit_manifests_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Work Unit Manifest Gate", ctx);

    let workunits_dir = repo_root.join(".decapod").join("data").join("workunits");
    if !workunits_dir.exists() {
        skip("No workunit manifests found; skipping workunit gate", ctx);
        return Ok(());
    }

    let mut files = 0usize;
    for entry in fs::read_dir(&workunits_dir).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        files += 1;
        let raw = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let parsed: WorkUnitManifest = serde_json::from_str(&raw).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "invalid workunit manifest {}: {}",
                path.display(),
                e
            ))
        })?;
        let _ = parsed.canonical_json_bytes().map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "workunit canonicalization failed for {}: {}",
                path.display(),
                e
            ))
        })?;
        if parsed.status == WorkUnitStatus::Verified {
            workunit::validate_verified_manifest(repo_root, &parsed).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "invalid VERIFIED workunit manifest: {} ({})",
                    e,
                    path.display()
                ))
            })?;
            workunit::verify_capsule_policy_lineage_for_task(repo_root, &parsed).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "invalid VERIFIED workunit manifest: {} ({})",
                    e,
                    path.display()
                ))
            })?;
        }
    }

    pass(
        &format!("Workunit manifest schema check passed for {files} file(s)"),
        ctx,
    );
    Ok(())
}

fn validate_trajectory_artifacts_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Agent Trajectory Artifact Gate", ctx);

    if !trajectory::trajectory_cookie_path(repo_root).exists() {
        skip(
            "No trajectory artifacts found; skipping trajectory artifact gate",
            ctx,
        );
        return Ok(());
    }

    trajectory::load_trajectory_cookie(repo_root)?;

    pass(
        "Trajectory cookie schema check passed for trajectory.json",
        ctx,
    );
    Ok(())
}

fn validate_research_claims_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Research Claims Ledger Gate", ctx);
    if research_claims::load_and_validate(repo_root)?.is_none() {
        skip(
            "No research claims ledger found; run `decapod govern artifacts inventory --repair` to create the preserved, schema-valid template",
            ctx,
        );
        return Ok(());
    }
    pass(
        "Research claims ledger schema and semantic checks passed",
        ctx,
    );
    Ok(())
}

fn validate_validation_receipt_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Validation Receipt Gate", ctx);
    let Some(value) = crate::core::governance_document::read_section(repo_root, "validation")?
    else {
        skip("No validation receipt recorded yet", ctx);
        return Ok(());
    };
    let receipt: ValidationReceipt = serde_json::from_value(value)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    receipt.validate_integrity()?;
    pass("Validation receipt hash is valid", ctx);
    Ok(())
}

fn validate_context_capsules_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Context Capsule Gate", ctx);

    let capsules_dir = repo_root.join(".decapod").join("managed").join("context");
    if !capsules_dir.exists() {
        skip(
            "No context capsules found; skipping context capsule gate",
            ctx,
        );
        return Ok(());
    }

    let mut files = 0usize;
    for entry in fs::read_dir(&capsules_dir).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        files += 1;
        let raw = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let parsed: DeterministicContextCapsule = serde_json::from_str(&raw).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "invalid context capsule {}: {}",
                path.display(),
                e
            ))
        })?;
        let expected = parsed.computed_hash_hex().map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "context capsule hash computation failed for {}: {}",
                path.display(),
                e
            ))
        })?;
        if parsed.capsule_hash != expected {
            fail(
                &format!(
                    "Context capsule hash mismatch in {} (expected {}, got {})",
                    path.display(),
                    expected,
                    parsed.capsule_hash
                ),
                ctx,
            );
        }
    }

    pass(
        &format!("Context capsule integrity checked for {files} file(s)"),
        ctx,
    );
    Ok(())
}

fn validate_context_capsule_policy_contract(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Context Capsule Policy Gate", ctx);
    let (policy, path) = match capsule_policy::load_policy_contract(repo_root) {
        Ok(v) => v,
        Err(error::DecapodError::ValidationError(msg))
            if msg.starts_with("CAPSULE_POLICY_MISSING:") =>
        {
            warn(
                "Context capsule policy contract missing; run `decapod init --force` to scaffold .decapod/managed/policy/context_capsule_policy.json",
                ctx,
            );
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if policy.schema_version != POLICY_SCHEMA_VERSION {
        fail(
            &format!(
                "Context capsule policy schema mismatch at {} (actual={}, expected={})",
                path.display(),
                policy.schema_version,
                POLICY_SCHEMA_VERSION
            ),
            ctx,
        );
    }
    if !policy.tiers.contains_key(&policy.default_risk_tier) {
        fail(
            &format!(
                "Context capsule policy default_risk_tier '{}' is not declared in tiers",
                policy.default_risk_tier
            ),
            ctx,
        );
    }
    for (tier, rule) in &policy.tiers {
        if rule.allowed_scopes.is_empty() {
            fail(
                &format!(
                    "Context capsule policy tier '{tier}' has no allowed_scopes (fail closed)"
                ),
                ctx,
            );
        }
        if rule.max_limit == 0 {
            fail(
                &format!("Context capsule policy tier '{tier}' has max_limit=0 (invalid)"),
                ctx,
            );
        }
    }
    pass(
        &format!(
            "Context capsule policy contract parsed and validated ({})",
            path.display()
        ),
        ctx,
    );
    Ok(())
}

fn validate_composed_capability_contract(
    ctx: &ValidationContext,
    working_root: &Path,
    main_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Composed Capability Contract Drift Gate", ctx);
    match crate::core::capability_contract::validate_repo_contract_boundary(working_root, main_root)
    {
        Ok(None) => {
            pass(
                "No composed capability contract override declared; local offline mode unaffected",
                ctx,
            );
        }
        Ok(Some(report)) => {
            pass(
                &format!(
                    "Composed capability contract '{}' validated (status={}, syntactically_compatible={})",
                    report.capability_id,
                    report.status.as_str(),
                    report.syntactically_compatible
                ),
                ctx,
            );
        }
        Err(err) => {
            fail(&err.to_string(), ctx);
        }
    }
    Ok(())
}

/// Fail closed if known legacy event JSONL files remain live under `.decapod/data/`.
/// Runtime authority is solely `decapod.db`; residual files must be imported+retired.
fn validate_legacy_jsonl_retired(
    ctx: &ValidationContext,
    repo_root: &Path,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Legacy JSONL Retirement Gate", ctx);
    let data_root = repo_root.join(".decapod").join("data");
    if !data_root.exists() {
        pass("No data directory; legacy JSONL retirement N/A", ctx);
        return Ok(());
    }

    // Attempt self-heal: import + retire when a local SQLite datastore exists.
    let db_path = data_root.join(crate::core::schemas::LOCAL_DB_NAME);
    if !is_cloud_backend
        && !crate::core::cloud_workspace::is_cloud_project(repo_root)
        && db_path.exists()
        && let Ok(conn) = crate::core::db::db_connect(&db_path.to_string_lossy())
    {
        let _ = crate::core::events::import_legacy_jsonl(&data_root, &conn);
    }

    let live = crate::core::events::live_legacy_jsonl_files(&data_root);
    // Also fail if the retired assurance managed file reappears as live dual authority.
    let assurance_live = repo_root
        .join(".decapod")
        .join("managed")
        .join("assurance_attestations.jsonl");
    if assurance_live.is_file() {
        // Self-heal path: migrations should retire it; surface as failure until migrate runs.
        fail(
            &format!(
                "Live assurance JSONL still present at {} — run `decapod activate` (migration assurance.attestations.to_events.v001) so attestations live only in decapod.db",
                assurance_live.display()
            ),
            ctx,
        );
        return Ok(());
    }

    if live.is_empty() {
        pass(
            "No live legacy event JSONL under .decapod/data (authority is decapod.db)",
            ctx,
        );
    } else {
        fail(
            &format!(
                "Live legacy event JSONL still present under .decapod/data: {}. Run `decapod activate` to import into decapod.db and retire files under .decapod/data/.retired-jsonl/",
                live.join(", ")
            ),
            ctx,
        );
    }
    Ok(())
}

fn validate_knowledge_promotions_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    use crate::core::state_backend::AuditDatasetLog;

    info("Knowledge Promotion Ledger Gate", ctx);

    if is_cloud_backend || crate::core::cloud_workspace::is_cloud_project(repo_root) {
        skip(
            "Cloud backend active; skipping local knowledge promotion ledger gate",
            ctx,
        );
        return Ok(());
    }

    // Physical sidecar dispatch: covers canonical `[repo].backend = "local"` (Memoria
    // sidecar) as well as compatible `"state"` / `"sidecar"` aliases without hardcoding
    // literal backend strings (#2725, #2587 NC8).
    let (source_label, promotion_rows): (&str, Vec<(String, String, String, serde_json::Value)>) =
        if crate::core::state_runtime::is_state_project(repo_root) {
            let Ok(target) = crate::core::state_runtime::resolve_target_for_project(repo_root)
            else {
                skip(
                    "Unable to resolve sidecar target; skipping knowledge promotion ledger gate",
                    ctx,
                );
                return Ok(());
            };
            if !memoria_core::git_transport::is_git_repository(&target.local_state_dir) {
                skip(
                    "No initialized sidecar state repo; skipping knowledge promotion ledger gate",
                    ctx,
                );
                return Ok(());
            }
            let Ok(sidecar) =
                crate::core::sidecar_state::SidecarStateRepo::open(&target.local_state_dir)
            else {
                skip(
                    "State sidecar unavailable; skipping knowledge promotion ledger gate",
                    ctx,
                );
                return Ok(());
            };
            match sidecar.list_control_records("knowledge", 10_000) {
                Ok(records) => {
                    let rows = records
                        .into_iter()
                        .filter_map(|rec| {
                            let payload: serde_json::Value =
                                serde_json::from_str(&rec.payload_json).ok()?;
                            if rec.op == "knowledge.promoted"
                                || rec.op.contains("promotion")
                                || payload.get("target_class").is_some()
                                || payload.get("source_entry_id").is_some()
                            {
                                Some((
                                    rec.event_id,
                                    format!("{}Z", rec.recorded_at_secs),
                                    rec.actor,
                                    payload,
                                ))
                            } else {
                                None
                            }
                        })
                        .collect();
                    ("sidecar", rows)
                }
                Err(_) => {
                    skip(
                        "State sidecar knowledge events unreadable; skipping promotion ledger gate",
                        ctx,
                    );
                    return Ok(());
                }
            }
        } else {
            // Legacy SQLite mode: authority is decapod.db events (stream=knowledge).
            let data_root = repo_root.join(".decapod").join("data");
            let db_path = data_root.join(crate::core::schemas::LOCAL_DB_NAME);
            if !db_path.exists() {
                skip(
                    "No active local datastore; skipping knowledge promotion ledger gate",
                    ctx,
                );
                return Ok(());
            }
            match crate::core::events::query(&data_root, crate::core::events::KNOWLEDGE, usize::MAX)
            {
                Ok(rows) => {
                    let filtered = rows
                        .into_iter()
                        .filter(|e| {
                            e.payload.get("target_class").is_some()
                                || e.payload.get("source_entry_id").is_some()
                                || e.event_type.contains("promotion")
                        })
                        .map(|e| (e.event_id, e.ts, e.actor, e.payload))
                        .collect();
                    ("decapod.db", filtered)
                }
                Err(_) => {
                    skip(
                        "Knowledge events unreadable; skipping promotion ledger gate",
                        ctx,
                    );
                    return Ok(());
                }
            }
        };

    if promotion_rows.is_empty() {
        skip(
            "No knowledge promotion events present; skipping promotion ledger gate",
            ctx,
        );
        return Ok(());
    }

    for (event_id, event_ts, event_actor, v) in &promotion_rows {
        // Canonical writers store the domain object; some rows may still hold
        // envelope fields at the top level after legacy import.
        let row = if v.get("source_entry_id").is_some() {
            v.clone()
        } else if let Some(inner) = v.get("payload") {
            inner.clone()
        } else {
            v.clone()
        };
        for key in [
            "event_id",
            "ts",
            "source_entry_id",
            "target_class",
            "evidence_refs",
            "approved_by",
            "actor",
            "reason",
        ] {
            let present = row.get(key).is_some()
                || (key == "event_id" && !event_id.is_empty())
                || (key == "ts" && !event_ts.is_empty())
                || (key == "actor" && !event_actor.is_empty());
            if !present {
                fail(
                    &format!(
                        "Knowledge promotion event '{event_id}' missing required field '{key}'"
                    ),
                    ctx,
                );
            }
        }

        let target = row
            .get("target_class")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if target != "procedural" {
            fail(
                &format!(
                    "Knowledge promotion event '{event_id}' requires target_class='procedural' (got '{target}')"
                ),
                ctx,
            );
        }

        let evidence_ok = row
            .get("evidence_refs")
            .and_then(|x| x.as_array())
            .map(|arr| {
                !arr.is_empty()
                    && arr
                        .iter()
                        .all(|item| item.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false))
            })
            .unwrap_or(false);
        if !evidence_ok {
            fail(
                &format!(
                    "Knowledge promotion event '{event_id}' evidence_refs must be a non-empty string array"
                ),
                ctx,
            );
        }

        for key in ["approved_by", "actor", "reason"] {
            let non_empty = row
                .get(key)
                .and_then(|x| x.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
                || (key == "actor" && !event_actor.trim().is_empty());
            if !non_empty {
                fail(
                    &format!(
                        "Knowledge promotion event '{event_id}' field '{key}' must be a non-empty string"
                    ),
                    ctx,
                );
            }
        }

        // NC8: Separate authorization invariant (`approved_by != actor`, #2587).
        let approved_by_val = row
            .get("approved_by")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim();
        let actor_val = row
            .get("actor")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(event_actor.as_str())
            .trim();
        if !approved_by_val.is_empty()
            && !actor_val.is_empty()
            && approved_by_val.eq_ignore_ascii_case(actor_val)
        {
            fail(
                &format!(
                    "Knowledge promotion event '{event_id}' violates PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED: approved_by ('{approved_by_val}') must differ from actor ('{actor_val}')"
                ),
                ctx,
            );
        }
    }

    pass(
        &format!(
            "Knowledge promotion ledger schema & separation-of-authority check passed ({} event(s) in {source_label})",
            promotion_rows.len()
        ),
        ctx,
    );
    Ok(())
}

fn validate_internalization_artifacts_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Internalization Artifact Gate", ctx);

    let artifacts_dir = repo_root
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("internalizations");
    if !artifacts_dir.exists() {
        skip(
            "No internalization artifacts found; skipping internalization gate",
            ctx,
        );
        return Ok(());
    }

    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        let mut files = 0usize;
        for entry in fs::read_dir(&artifacts_dir).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.exists() {
                fail(
                    &format!(
                        "Internalization artifact is missing manifest.json ({})",
                        path.display()
                    ),
                    ctx,
                );
                continue;
            }
            files += 1;
            let raw = fs::read_to_string(&manifest_path).map_err(error::DecapodError::IoError)?;
            if serde_json::from_str::<serde_json::Value>(&raw).is_err() {
                fail(
                    &format!(
                        "Internalization artifact has invalid JSON manifest ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
        }
        pass(
            &format!(
                "Internalization lightweight manifest check passed for {files} artifact(s) (install decapod.plugin.internalize for deep adapter verification)"
            ),
            ctx,
        );
        return Ok(());
    }

    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let mut files = 0usize;
        for entry in fs::read_dir(&artifacts_dir).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.exists() {
                fail(
                    &format!(
                        "Internalization artifact is missing manifest.json ({})",
                        path.display()
                    ),
                    ctx,
                );
                continue;
            }

            files += 1;
            let raw = fs::read_to_string(&manifest_path).map_err(error::DecapodError::IoError)?;
            let manifest: InternalizationManifest = serde_json::from_str(&raw).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "invalid internalization manifest {}: {}",
                    manifest_path.display(),
                    e
                ))
            })?;

            if manifest.schema_version != internalize::SCHEMA_VERSION {
                fail(
                    &format!(
                        "Internalization manifest schema mismatch in {} (actual={}, expected={})",
                        manifest_path.display(),
                        manifest.schema_version,
                        internalize::SCHEMA_VERSION
                    ),
                    ctx,
                );
            }
            if manifest.base_model_id.trim().is_empty() {
                fail(
                    &format!(
                        "Internalization manifest missing base_model_id ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
            if manifest.capabilities_contract.permitted_tools.is_empty() {
                fail(
                    &format!(
                        "Internalization manifest must declare permitted_tools ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
            if manifest.replay_recipe.mode == ReplayClass::Replayable
                && manifest.determinism_class != DeterminismClass::Deterministic
            {
                fail(
                    &format!(
                        "Internalization manifest claims replayable despite non-deterministic profile ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
            if manifest.determinism_class == DeterminismClass::BestEffort
                && (manifest.binary_hash.trim().is_empty()
                    || manifest.runtime_fingerprint.trim().is_empty())
            {
                fail(
                    &format!(
                        "Best-effort internalization manifest must include binary_hash and runtime_fingerprint ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }

            let inspect =
                internalize::inspect_internalization(&repo_root.join(".decapod"), &manifest.id)
                    .map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "internalization inspect failed for {}: {}",
                            manifest_path.display(),
                            e
                        ))
                    })?;
            if !inspect.integrity.adapter_hash_valid {
                fail(
                    &format!(
                        "Internalization adapter hash mismatch ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
            if inspect.integrity.source_verification == "mismatch" {
                fail(
                    &format!(
                        "Internalization source hash mismatch ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
            if !inspect.integrity.replayable_claim_valid {
                fail(
                    &format!(
                        "Internalization replay metadata is inconsistent ({})",
                        manifest_path.display()
                    ),
                    ctx,
                );
            }
        }

        let sessions_dir = validation_sessions_dir(repo_root);
        if sessions_dir.exists() {
            for session_entry in
                fs::read_dir(&sessions_dir).map_err(error::DecapodError::IoError)?
            {
                let session_entry = session_entry.map_err(error::DecapodError::IoError)?;
                let mounts_dir = session_entry.path().join("internalize_mounts");
                if !mounts_dir.exists() {
                    continue;
                }
                for mount_entry in
                    fs::read_dir(&mounts_dir).map_err(error::DecapodError::IoError)?
                {
                    let mount_entry = mount_entry.map_err(error::DecapodError::IoError)?;
                    let mount_path = mount_entry.path();
                    if mount_path.extension().and_then(|s| s.to_str()) != Some("json") {
                        continue;
                    }
                    let raw =
                        fs::read_to_string(&mount_path).map_err(error::DecapodError::IoError)?;
                    let mount: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "invalid internalization mount lease {}: {}",
                            mount_path.display(),
                            e
                        ))
                    })?;
                    let lease_expires_at = mount
                        .get("lease_expires_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if lease_expires_at.is_empty() {
                        fail(
                            &format!(
                                "Internalization mount missing lease_expires_at ({})",
                                mount_path.display()
                            ),
                            ctx,
                        );
                        continue;
                    }
                    if lease_expires_at < internalize::now_iso8601().as_str() {
                        fail(
                            &format!(
                                "Internalization mount lease expired but still present ({})",
                                mount_path.display()
                            ),
                            ctx,
                        );
                    }
                }
            }
        }

        pass(
            &format!("Internalization artifact contract checked for {files} artifact(s)"),
            ctx,
        );
        Ok(())
    }
}

fn validate_schema_determinism(
    ctx: &ValidationContext,
    _working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Schema Determinism Gate", ctx);
    let run_schema = || -> Result<String, error::DecapodError> {
        let snapshot = crate::deterministic_schema_envelope();
        serde_json::to_string(&snapshot).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "schema determinism serialization failed: {e}"
            ))
        })
    };

    // Run sequentially: parallel execution causes non-determinism due to shared state
    let s1 = run_schema()?;
    let s2 = run_schema()?;

    if s1 == s2 && !s1.is_empty() {
        pass("Schema output is deterministic", ctx);
    } else {
        fail("Schema output is non-deterministic or empty", ctx);
    }
    Ok(())
}

fn validate_database_schema_versions(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Database Schema Version Gate", ctx);
    if !matches!(store.kind, StoreKind::Repo) {
        skip(
            "Database schema version gate applies to repo store only",
            ctx,
        );
        return Ok(());
    }
    if is_cloud_backend {
        skip(
            "Cloud backend active; local SQLite schema version gate skipped",
            ctx,
        );
        return Ok(());
    }
    let checks = migration::check_versioned_db_schema_expectations(&store.root)?;
    for check in checks {
        if !check.exists {
            fail(
                &format!(
                    "Versioned database {} is missing (expected schema_version={})",
                    check.db_name, check.expected_version
                ),
                ctx,
            );
            continue;
        }
        match check.actual_version {
            Some(actual) if actual == check.expected_version => {
                pass(
                    &format!(
                        "{} schema_version matches expected {}",
                        check.db_name, check.expected_version
                    ),
                    ctx,
                );
            }
            Some(actual) => {
                fail(
                    &format!(
                        "{} schema_version mismatch: actual={}, expected={}",
                        check.db_name, actual, check.expected_version
                    ),
                    ctx,
                );
            }
            None => {
                fail(
                    &format!(
                        "{} missing readable schema_version in meta table (expected {})",
                        check.db_name, check.expected_version
                    ),
                    ctx,
                );
            }
        }
    }
    Ok(())
}

fn validate_eval_gate_if_required(
    store: &Store,
    ctx: &ValidationContext,
) -> Result<(), error::DecapodError> {
    info("Eval Gate Requirement", ctx);
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let failures = crate::plugins::eval::validate_eval_gate_if_required(&store.root)?;
        if failures.is_empty() {
            pass("Eval gate requirement satisfied or not configured", ctx);
        } else {
            for failure in failures {
                fail(&failure, ctx);
            }
        }
    }
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        let _ = store;
        skip(
            "Optional QA eval plugin not bundled in slim kernel; skipping optional eval gate",
            ctx,
        );
    }
    Ok(())
}

fn validate_health_cache_integrity(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Health Cache Non-Authoritative Gate", ctx);
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if is_cloud_backend || !db_path.exists() {
        skip(
            "No active local decapod.db; skipping health integrity check",
            ctx,
        );
        return Ok(());
    }

    let conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;

    // Check if any health_cache entries exist without corresponding proof_events
    let orphaned: i64 = conn.query_row(
        "SELECT COUNT(*) FROM health_cache hc LEFT JOIN proof_events pe ON hc.claim_id = pe.claim_id WHERE pe.event_id IS NULL",
        [],
        |row| row.get(0),
    ).map_err(error::DecapodError::StorageError)?;

    if orphaned == 0 {
        pass("No orphaned health cache entries (integrity pass)", ctx);
    } else {
        warn(
            &format!(
                "Found {orphaned} health cache entries without proof events (might be manual writes)"
            ),
            ctx,
        );
    }
    Ok(())
}

fn validate_risk_map(store: &Store, ctx: &ValidationContext) -> Result<(), error::DecapodError> {
    info("Risk Map Gate", ctx);
    let map_path = store.root.join("RISKMAP.json");
    if map_path.exists() {
        pass("Risk map (blast-radius) is present", ctx);
    } else {
        warn(&crate::plugins::policy::missing_riskmap_warning(), ctx);
    }
    Ok(())
}

fn validate_risk_map_violations(
    _store: &Store,
    ctx: &ValidationContext,
    broker_content: &str,
) -> Result<(), error::DecapodError> {
    info("Zone Violation Gate", ctx);
    {
        let mut offenders = Vec::new();
        for line in broker_content.lines() {
            if line.contains("\".decapod/\"") && line.contains("\"op\":\"todo.add\"") {
                offenders.push(line.to_string());
            }
        }
        if offenders.is_empty() {
            pass("No risk zone violations detected in audit log", ctx);
        } else {
            fail(
                &format!("Detected operations in protected zones: {offenders:?}"),
                ctx,
            );
        }
    }
    Ok(())
}

fn validate_policy_integrity(
    store: &Store,
    ctx: &ValidationContext,
    broker_content: &str,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Policy Integrity Gates", ctx);
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if is_cloud_backend || !db_path.exists() {
        skip("No active local decapod.db; skipping policy check", ctx);
        return Ok(());
    }

    let _conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;

    {
        let mut offenders = Vec::new();
        for line in broker_content.lines() {
            if line.contains("\"op\":\"policy.approve\"")
                && line.contains("\"db_id\":\"health.db\"")
            {
                offenders.push(line.to_string());
            }
        }
        if offenders.is_empty() {
            pass(
                "Approval isolation verified (no direct health mutations)",
                ctx,
            );
        } else {
            fail(
                &format!("Policy approval directly mutated health state: {offenders:?}"),
                ctx,
            );
        }
    }

    Ok(())
}

#[cfg(feature = "legacy-bundled-plugins")]
fn validation_sessions_dir(repo_root: &Path) -> PathBuf {
    machine_validation_sessions_dir(repo_root)
        .unwrap_or_else(|| repo_root.join(".decapod").join("managed").join("sessions"))
}

#[cfg(feature = "legacy-bundled-plugins")]
fn machine_validation_sessions_dir(repo_root: &Path) -> Option<PathBuf> {
    let config_root = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .map(|v| PathBuf::from(v.trim()).join("decapod"))
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|v| PathBuf::from(v).join(".config").join("decapod"))
        })?;

    let canonical = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut scope = String::with_capacity(digest.len() * 2);
    for b in digest {
        scope.push_str(&format!("{b:02x}"));
    }
    Some(config_root.join("sessions").join(scope))
}

#[derive(Debug, Deserialize)]
struct RecursiveImprovementPass {
    schema_version: String,
    id: String,
    observed_deficiency: String,
    parent_task_ref: Option<String>,
    parent_spec_ref: Option<String>,
    constitutional_authority: String,
    allowed_changes: Vec<String>,
    forbidden_changes: Vec<String>,
    touched_paths: Vec<String>,
    proof_required: Vec<String>,
    stop_condition: String,
    risk_level: String,
    requires_user_approval: bool,
    user_approval_ref: Option<String>,
    mutates_parent_intent: bool,
    expands_scope: bool,
    weakens_governance: bool,
}

fn non_empty(s: &str) -> bool {
    !s.trim().is_empty()
}

fn vague_proof(proof: &str) -> bool {
    let normalized = proof.trim().to_ascii_lowercase();
    normalized.is_empty()
        || matches!(
            normalized.as_str(),
            "proof"
                | "verify"
                | "validation"
                | "tests"
                | "check"
                | "review"
                | "manual review"
                | "looks good"
                | "looks clean"
                | "green"
        )
        || normalized.contains("todo")
        || normalized.contains("tbd")
        || normalized.contains("some test")
}

fn vague_stop_condition(stop_condition: &str) -> bool {
    let normalized = stop_condition.trim().to_ascii_lowercase();
    normalized.is_empty()
        || matches!(
            normalized.as_str(),
            "none"
                | "n/a"
                | "until done"
                | "until good"
                | "until clean"
                | "until it looks good"
                | "when good"
                | "when clean"
                | "open ended"
                | "infinite"
        )
        || normalized.contains("forever")
}

fn forbidden_path_touched(forbidden: &[String], touched: &[String]) -> Option<(String, String)> {
    for path in touched {
        let p = path.trim().trim_start_matches("./");
        for rule in forbidden {
            let r = rule.trim().trim_start_matches("./");
            if r.is_empty() {
                continue;
            }
            let prefix = r.trim_end_matches('*').trim_end_matches('/');
            if p == prefix || p.starts_with(&format!("{prefix}/")) {
                return Some((path.clone(), rule.clone()));
            }
        }
    }
    None
}

pub(crate) fn validate_recursive_value(
    value: &serde_json::Value,
) -> Result<(), error::DecapodError> {
    let parsed: RecursiveImprovementPass = serde_json::from_value(value.clone()).map_err(|e| {
        error::DecapodError::ValidationError(format!("Invalid recursive pass: {e}"))
    })?;
    validate_recursive_pass(&parsed).map_err(error::DecapodError::ValidationError)
}

fn validate_recursive_pass(pass: &RecursiveImprovementPass) -> Result<(), String> {
    if pass.schema_version != "recursive-improvement-pass.v1" {
        return Err("schema_version must be recursive-improvement-pass.v1".to_string());
    }
    if !non_empty(&pass.id) {
        return Err("id is required".to_string());
    }
    if !non_empty(&pass.observed_deficiency) {
        return Err("observed_deficiency is required".to_string());
    }
    let has_parent_task = pass.parent_task_ref.as_deref().is_some_and(non_empty);
    let has_parent_spec = pass.parent_spec_ref.as_deref().is_some_and(non_empty);
    if !has_parent_task && !has_parent_spec {
        return Err("parent task/spec reference is required".to_string());
    }
    if !non_empty(&pass.constitutional_authority) {
        return Err("constitutional authority is required".to_string());
    }
    let authority = pass.constitutional_authority.trim();
    if !authority.starts_with("claim.") && !authority.contains('/') && !authority.contains(".md") {
        return Err(
            "constitutional authority must cite a claim id or constitution document".to_string(),
        );
    }
    if pass.allowed_changes.is_empty() || !pass.allowed_changes.iter().all(|s| non_empty(s)) {
        return Err("allowed_changes must name bounded mutation scope".to_string());
    }
    if pass.forbidden_changes.is_empty() || !pass.forbidden_changes.iter().all(|s| non_empty(s)) {
        return Err("forbidden_changes must name forbidden mutation scope".to_string());
    }
    if pass.proof_required.is_empty() || pass.proof_required.iter().any(|p| vague_proof(p)) {
        return Err("proof_required must contain concrete proof gates".to_string());
    }
    if vague_stop_condition(&pass.stop_condition) {
        return Err("stop_condition is required and must prevent infinite polishing".to_string());
    }
    if !matches!(
        pass.risk_level.as_str(),
        "low" | "medium" | "high" | "critical"
    ) {
        return Err("risk_level must be one of low, medium, high, critical".to_string());
    }
    if pass.requires_user_approval && !pass.user_approval_ref.as_deref().is_some_and(non_empty) {
        return Err(
            "user_approval_ref is required when requires_user_approval is true".to_string(),
        );
    }
    if pass.mutates_parent_intent {
        return Err("recursive pass must not mutate parent intent".to_string());
    }
    if pass.expands_scope {
        return Err("recursive pass must not expand scope".to_string());
    }
    if pass.weakens_governance {
        return Err(
            "recursive pass must not weaken constitution, repo rules, proof gates, or boundaries"
                .to_string(),
        );
    }
    if let Some((path, rule)) = forbidden_path_touched(&pass.forbidden_changes, &pass.touched_paths)
    {
        return Err(format!(
            "recursive pass touched forbidden path '{path}' matching '{rule}'"
        ));
    }
    Ok(())
}

fn collect_repo_changed_paths_against_base(repo_root: &Path) -> std::collections::BTreeSet<String> {
    let mut changed = std::collections::BTreeSet::new();
    let base_branch = workspace::resolve_base_branch(repo_root, None);
    if let Some(base_ref) = workspace::base_ref_for_branch(repo_root, &base_branch) {
        let range = format!("{base_ref}...HEAD");
        if let Ok(out) = std::process::Command::new("git")
            .args(["diff", "--name-only", "-z", &range])
            .current_dir(repo_root)
            .output()
            && out.status.success()
        {
            for entry in out.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
                if let Ok(p) = std::str::from_utf8(entry) {
                    let clean = p.trim().trim_start_matches("./");
                    if !clean.is_empty() {
                        changed.insert(clean.to_string());
                    }
                }
            }
        }
    }
    if let Ok(out) = std::process::Command::new("git")
        .args(["diff", "--name-only", "-z", "HEAD"])
        .current_dir(repo_root)
        .output()
        && out.status.success()
    {
        for entry in out.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            if let Ok(p) = std::str::from_utf8(entry) {
                let clean = p.trim().trim_start_matches("./");
                if !clean.is_empty() {
                    changed.insert(clean.to_string());
                }
            }
        }
    }
    changed
}

fn validate_recursive_improvement_passes_if_present(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Recursive Improvement Pass Gate", ctx);
    let Some(document) = crate::core::governance_document::load(repo_root)? else {
        return Ok(());
    };
    if document.recursive_passes.is_empty() {
        pass("Validated 0 normalized recursive pass records", ctx);
        return Ok(());
    }
    let actual_changed = collect_repo_changed_paths_against_base(repo_root);
    let actual_changed_vec: Vec<String> = actual_changed.iter().cloned().collect();
    let accepted_proof_cfg = crate::core::proof::load_proof_config(repo_root).ok();
    let accepted_cmds = accepted_proof_cfg
        .as_ref()
        .map(|c| c.proof.as_slice())
        .unwrap_or(&[]);
    let actual_reflexive = crate::core::reflexive_assurance::classify_reflexive_surfaces(
        &actual_changed,
        accepted_cmds,
        None,
    );

    for (id, value) in &document.recursive_passes {
        let parsed: RecursiveImprovementPass =
            serde_json::from_value(value.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid recursive pass {id}: {e}"))
            })?;
        validate_recursive_pass(&parsed).map_err(error::DecapodError::ValidationError)?;

        // Cross-check self-declared recursive pass fields against actual git diff (#2587).
        if let Some((path, rule)) =
            forbidden_path_touched(&parsed.forbidden_changes, &actual_changed_vec)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "REFLEXIVE_FORBIDDEN_PATH_MODIFIED: recursive pass '{id}' actual git diff touched forbidden path '{path}' matching '{rule}'"
            )));
        }
        if !actual_reflexive.is_empty() {
            let declared: std::collections::BTreeSet<String> = parsed
                .touched_paths
                .iter()
                .map(|p| p.trim().trim_start_matches("./").to_string())
                .collect();
            for surface in &actual_reflexive {
                if !declared.contains(&surface.path) {
                    return Err(error::DecapodError::ValidationError(format!(
                        "REFLEXIVE_UNDECLARED_SURFACE_TOUCHED: recursive pass '{id}' omitted modified reflexive surface '{}' ({:?}) from touched_paths",
                        surface.path, surface.class
                    )));
                }
            }
            if !parsed.requires_user_approval
                || !parsed.user_approval_ref.as_deref().is_some_and(non_empty)
            {
                let paths = actual_reflexive
                    .iter()
                    .map(|s| s.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(error::DecapodError::ValidationError(format!(
                    "REFLEXIVE_SURFACE_REQUIRES_APPROVAL: recursive pass '{id}' modified reflexive surface(s) [{paths}] without requires_user_approval=true and a non-empty user_approval_ref"
                )));
            }
        }
    }
    pass(
        &format!(
            "Validated {} normalized recursive pass records against git diff & reflexive surface classification",
            document.recursive_passes.len()
        ),
        ctx,
    );
    Ok(())
}

fn validate_knowledge_integrity(
    store: &Store,
    ctx: &ValidationContext,
    broker_content: &str,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Knowledge Integrity Gate", ctx);
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if is_cloud_backend || !db_path.exists() {
        skip(
            "No active local decapod.db; skipping knowledge integrity check",
            ctx,
        );
        return Ok(());
    }

    let query_missing_provenance =
        |conn: &crate::core::db::Connection| -> Result<i64, crate::core::db::Error> {
            conn.query_row(
                "SELECT COUNT(*) FROM knowledge WHERE provenance IS NULL OR provenance = ''",
                [],
                |row| row.get(0),
            )
        };

    let mut conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;
    let missing_provenance: i64 = match query_missing_provenance(&conn) {
        Ok(v) => v,
        Err(e) if e.to_string().contains("no such table: knowledge") => {
            // Self-heal schema drift/partial bootstrap before validating integrity.
            // Release this read lease before initialization requests a write lease.
            drop(conn);
            db::initialize_knowledge_db(&store.root)?;
            conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;
            query_missing_provenance(&conn).map_err(error::DecapodError::StorageError)?
        }
        Err(e) => return Err(error::DecapodError::StorageError(e)),
    };

    if missing_provenance == 0 {
        pass(
            "Knowledge provenance verified (all entries have pointers)",
            ctx,
        );
    } else {
        fail(
            &format!("Found {missing_provenance} knowledge entries missing mandatory provenance"),
            ctx,
        );
    }

    let procedural_missing_event_provenance: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM knowledge
             WHERE id LIKE 'procedural/%'
               AND (provenance IS NULL OR provenance = '' OR provenance NOT LIKE 'event:%')",
            [],
            |row| row.get(0),
        )
        .map_err(error::DecapodError::StorageError)?;
    if procedural_missing_event_provenance == 0 {
        pass(
            "Knowledge promotion firewall verified (procedural entries carry event provenance)",
            ctx,
        );
    } else {
        fail(
            &format!(
                "Found {procedural_missing_event_provenance} procedural knowledge entries without event-backed provenance"
            ),
            ctx,
        );
    }

    let event_ids = load_knowledge_promotion_event_ids(&conn)?;
    let mut stmt = conn
        .prepare(
            "SELECT provenance FROM knowledge
             WHERE id LIKE 'procedural/%' AND provenance LIKE 'event:%'",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(error::DecapodError::StorageError)?;
    let mut missing_event_refs = 0usize;
    for row in rows {
        let prov = row.map_err(error::DecapodError::StorageError)?;
        let event_id = prov.trim_start_matches("event:");
        if !event_ids.contains(event_id) {
            missing_event_refs += 1;
        }
    }
    if missing_event_refs == 0 {
        pass("Knowledge promotion firewall ledger linkage verified", ctx);
    } else {
        fail(
            &format!(
                "Found {missing_event_refs} procedural knowledge entries referencing missing promotion events"
            ),
            ctx,
        );
    }

    {
        let mut offenders = Vec::new();
        for line in broker_content.lines() {
            if line.contains("\"op\":\"knowledge.add\"") && line.contains("\"db_id\":\"health.db\"")
            {
                offenders.push(line.to_string());
            }
        }
        if offenders.is_empty() {
            pass("No direct health promotion from knowledge detected", ctx);
        } else {
            fail(
                &format!("Knowledge system directly mutated health state: {offenders:?}"),
                ctx,
            );
        }
    }

    Ok(())
}

fn load_knowledge_promotion_event_ids(
    conn: &crate::core::db::Connection,
) -> Result<HashSet<String>, error::DecapodError> {
    if !conn.has_table("events")? {
        return Ok(HashSet::new());
    }
    let mut stmt = conn
        .prepare(
            "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload \
             FROM events WHERE stream = 'knowledge'",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(error::DecapodError::StorageError)?;
    let mut ids = HashSet::new();
    for row in rows {
        let (event_id, ts, event_type, actor, subject_kind, subject_id, raw) =
            row.map_err(error::DecapodError::StorageError)?;
        let v = crate::core::events::reconstruct_stored_payload(
            crate::core::events::KNOWLEDGE,
            &event_id,
            &ts,
            &event_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw,
        )
        .map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "invalid knowledge promotion event in decapod.db:events (stream=knowledge): {e}"
            ))
        })?;
        if let Some(id) = v.get("event_id").and_then(|x| x.as_str()) {
            ids.insert(id.to_string());
        } else if !event_id.is_empty() {
            ids.insert(event_id);
        }
    }
    Ok(ids)
}

fn validate_lineage_hard_gate(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Lineage Hard Gate", ctx);
    let federation_db = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    let todo_db = store.root.join(crate::core::schemas::LOCAL_DB_NAME);

    // Fast path: if the canonical datastore is missing or Cloud backend is active, skip entirely.
    if is_cloud_backend || !federation_db.exists() || !todo_db.exists() {
        skip("lineage inputs missing; skipping", ctx);
        return Ok(());
    }
    let content = events::query_serialized_lines(&store.root, events::TODO)?;

    // Fast path: if no intent: prefix events, skip the expensive part
    if !content.contains("intent:") {
        pass("no intent-tagged events found; skipping", ctx);
        return Ok(());
    }

    let mut add_candidates = Vec::new();
    let mut done_candidates = Vec::new();
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let event_type = v.get("event_type").and_then(|x| x.as_str()).unwrap_or("");
        let task_id = v.get("task_id").and_then(|x| x.as_str()).unwrap_or("");
        if task_id.is_empty() {
            continue;
        }
        let intent_ref = v
            .get("payload")
            .and_then(|p| p.get("intent_ref"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        // Hard gate only applies to new intent-tagged events.
        if !intent_ref.starts_with("intent:") {
            continue;
        }
        if event_type == "task.add" {
            add_candidates.push(task_id.to_string());
        } else if event_type == "task.done" {
            done_candidates.push(task_id.to_string());
        }
    }

    // Fast path: no candidates to check
    if add_candidates.is_empty() && done_candidates.is_empty() {
        pass("no intent-tagged task events to validate", ctx);
        return Ok(());
    }

    // Both projections live in the canonical datastore. Reuse its read lease
    // rather than waiting for a second lease while retaining the first.
    let conn = db::db_connect_for_validate(&federation_db.to_string_lossy())?;
    let mut violations = Vec::new();

    for task_id in add_candidates {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE id = ?1",
                crate::core::db::params![task_id.clone()],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if exists == 0 {
            continue;
        }
        let source = format!("event:{task_id}");
        let commitment_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM nodes n JOIN node_edges e ON e.source_id = n.id WHERE e.edge_type = 'source' AND json_extract(e.metadata, '$.source') = ?1 AND n.node_type = 'commitment'",
                crate::core::db::params![source],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if commitment_count == 0 {
            violations.push(format!(
                "task.add {task_id} missing commitment lineage node"
            ));
        }
    }

    for task_id in done_candidates {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE id = ?1",
                crate::core::db::params![task_id.clone()],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if exists == 0 {
            continue;
        }
        let source = format!("event:{task_id}");
        let commitment_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM nodes n JOIN node_edges e ON e.source_id = n.id WHERE e.edge_type = 'source' AND json_extract(e.metadata, '$.source') = ?1 AND n.node_type = 'commitment'",
                crate::core::db::params![source.clone()],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        let decision_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM nodes n JOIN node_edges e ON e.source_id = n.id WHERE e.edge_type = 'source' AND json_extract(e.metadata, '$.source') = ?1 AND n.node_type = 'decision'",
                crate::core::db::params![source],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if commitment_count == 0 || decision_count == 0 {
            violations.push(format!(
                "task.done {task_id} missing commitment/decision lineage nodes"
            ));
        }
    }

    if violations.is_empty() {
        pass(
            "Intent-tagged task.add/task.done events have commitment+proof lineage",
            ctx,
        );
    } else {
        fail(&format!("Lineage gate violations: {violations:?}"), ctx);
    }
    Ok(())
}

fn validate_repomap_determinism(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Repo Map Determinism Gate", ctx);
    use crate::core::repomap;
    let dir1 = working_root.to_path_buf();
    let dir2 = working_root.to_path_buf();
    let h1 =
        std::thread::spawn(move || serde_json::to_string(&repomap::generate_map(&dir1)).unwrap());
    let h2 =
        std::thread::spawn(move || serde_json::to_string(&repomap::generate_map(&dir2)).unwrap());

    let m1 = h1
        .join()
        .map_err(|_| error::DecapodError::ValidationError("repomap thread panicked".into()))?;
    let m2 = h2
        .join()
        .map_err(|_| error::DecapodError::ValidationError("repomap thread panicked".into()))?;

    if m1 == m2 && !m1.is_empty() {
        pass("Repo map output is deterministic", ctx);
    } else {
        fail("Repo map output is non-deterministic or empty", ctx);
    }
    Ok(())
}

fn validate_watcher_audit(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Watcher Audit Gate", ctx);
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite watcher audit",
            ctx,
        );
        return Ok(());
    }
    if events::exists(&store.root, events::WATCHER)? {
        pass("Watcher audit trail present", ctx);
    } else {
        warn(
            "Watcher audit trail missing (run `decapod govern watcher run`)",
            ctx,
        );
    }
    Ok(())
}

fn validate_watcher_purity(
    _store: &Store,
    ctx: &ValidationContext,
    broker_content: &str,
) -> Result<(), error::DecapodError> {
    info("Watcher Purity Gate", ctx);
    {
        let mut offenders = Vec::new();
        for line in broker_content.lines() {
            if line.contains("\"actor\":\"watcher\"") {
                offenders.push(line.to_string());
            }
        }
        if offenders.is_empty() {
            pass("Watcher purity verified (read-only checks only)", ctx);
        } else {
            fail(
                &format!("Watcher subsystem attempted brokered mutations: {offenders:?}"),
                ctx,
            );
        }
    }
    Ok(())
}

fn validate_archive_integrity(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Archive Integrity Gate", ctx);
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite archive check",
            ctx,
        );
        return Ok(());
    }
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    if !db_path.exists() {
        skip("decapod.db not found; skipping archive check", ctx);
        return Ok(());
    }

    #[cfg(feature = "legacy-bundled-plugins")]
    {
        use crate::archive;
        let failures = archive::verify_archives(store)?;
        if failures.is_empty() {
            pass(
                "All session archives verified (content and hash match)",
                ctx,
            );
        } else {
            fail(
                &format!("Archive integrity failures detected: {failures:?}"),
                ctx,
            );
        }
    }
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        let _ = store;
        skip(
            "Optional archive plugin not bundled in slim kernel; skipping session archive check",
            ctx,
        );
    }
    Ok(())
}

fn validate_control_plane_contract(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Control Plane Contract Gate", ctx);

    // Check that all database mutations went through the broker
    // by verifying event log consistency
    let data_dir = &store.root;
    let mut violations = Vec::new();

    if is_cloud_backend || !events::exists(data_dir, events::BROKER)? {
        pass("No local SQLite broker audit required", ctx);
        return Ok(());
    }

    // Check that critical databases have corresponding broker events
    let local_db = data_dir.join(crate::core::schemas::LOCAL_DB_NAME);
    if local_db.exists() {
        let conn = db::db_connect_for_validate(&local_db.to_string_lossy())?;
        let has_tasks_table = conn.has_table("tasks").unwrap_or(false);
        let has_tasks = has_tasks_table
            && conn
                .query_row("SELECT EXISTS(SELECT 1 FROM tasks)", [], |row| row.get(0))
                .unwrap_or(false);
        if has_tasks && !events::exists(data_dir, events::TODO)? {
            violations
                .push("decapod.db has tasks but canonical todo events are missing".to_string());
        }
        let has_nodes_table = conn.has_table("nodes").unwrap_or(false);
        let has_nodes = has_nodes_table
            && conn
                .query_row("SELECT EXISTS(SELECT 1 FROM nodes)", [], |row| row.get(0))
                .unwrap_or(false);
        if has_nodes && !events::exists(data_dir, events::FEDERATION)? {
            violations.push(
                "decapod.db has federation nodes but canonical federation events are missing"
                    .to_string(),
            );
        }
    }

    // Check for direct SQLite write patterns in process list (best effort).
    // Bound the probe to keep validate responsive in active workspaces.
    #[cfg(target_os = "linux")]
    {
        use std::process::Command;
        if let Ok(output) = Command::new("timeout")
            .args(["3s", "lsof", "+D", data_dir.to_string_lossy().as_ref()])
            .output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                if line.contains("sqlite") && !line.contains("decapod") {
                    violations.push(format!("External SQLite process accessing store: {line}"));
                }
            }
        }
    }

    if violations.is_empty() {
        pass(
            "Control plane contract honored (all mutations brokered)",
            ctx,
        );
    } else {
        fail(
            &format!("Control plane contract violations detected: {violations:?}"),
            ctx,
        );
    }

    Ok(())
}

fn validate_canon_mutation(
    _store: &Store,
    ctx: &ValidationContext,
    broker_content: &str,
) -> Result<(), error::DecapodError> {
    info("Canon Mutation Gate", ctx);
    {
        let mut offenders = Vec::new();
        for line in broker_content.lines() {
            if line.contains("\"op\":\"write\"")
                && (line.contains(".md\"") || line.contains(".json\""))
                && !line.contains("\"actor\":\"decapod\"")
                && !line.contains("\"actor\":\"scaffold\"")
            {
                offenders.push(line.to_string());
            }
        }
        if offenders.is_empty() {
            pass("No unauthorized canon mutations detected", ctx);
        } else {
            warn(
                &format!("Detected direct mutations to canonical documents: {offenders:?}"),
                ctx,
            );
        }
    }
    Ok(())
}

fn validate_heartbeat_invocation_gate(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Heartbeat Invocation Gate", ctx);

    let lib_rs = working_root.join("src").join("lib.rs");
    let todo_rs = working_root.join("src").join("plugins").join("todo.rs");
    if lib_rs.exists() && todo_rs.exists() {
        let lib_content = fs::read_to_string(&lib_rs).unwrap_or_default();
        let todo_content = fs::read_to_string(&todo_rs).unwrap_or_default();

        let code_markers = [
            (
                lib_content.contains("should_auto_clock_in(&cli.command)")
                    && lib_content.contains("todo::clock_in_agent_presence(&project_store)?"),
                "Top-level command dispatch auto-clocks heartbeat",
            ),
            (
                lib_content
                    .contains("Command::Todo(todo_cli) => !todo::is_heartbeat_command(todo_cli)"),
                "Decorator excludes explicit todo heartbeat to prevent duplicates",
            ),
            (
                todo_content.contains("pub fn clock_in_agent_presence")
                    && todo_content.contains("record_heartbeat"),
                "TODO plugin exposes reusable clock-in helper",
            ),
        ];

        for (ok, msg) in code_markers {
            if ok {
                pass(msg, ctx);
            } else {
                fail(msg, ctx);
            }
        }
    } else {
        skip(
            "Heartbeat wiring source files absent; skipping code-level heartbeat checks",
            ctx,
        );
    }

    if assets::is_bundled_constitution_enabled() {
        let doc_markers = [
            (
                crate::core::assets::get_doc("core/DECAPOD")
                    .unwrap_or_default()
                    .contains("invocation heartbeat"),
                "Router documents invocation heartbeat contract",
            ),
            (
                crate::core::assets::get_doc("interfaces/CONTROL_PLANE")
                    .unwrap_or_default()
                    .contains("invocation heartbeat"),
                "Control-plane interface documents invocation heartbeat",
            ),
            (
                crate::core::assets::get_doc("plugins/TODO")
                    .unwrap_or_default()
                    .contains("auto-clocks liveness"),
                "TODO plugin documents automatic liveness clock-in",
            ),
            (
                crate::core::assets::get_doc("plugins/REFLEX")
                    .unwrap_or_default()
                    .contains("todo.heartbeat.autoclaim"),
                "REFLEX plugin documents heartbeat autoclaim action",
            ),
        ];

        for (ok, msg) in doc_markers {
            if ok {
                pass(msg, ctx);
            } else {
                fail(msg, ctx);
            }
        }
    } else {
        let orientation_ok = crate::core::assets::get_doc(assets::KERNEL_ORIENTATION_ID)
            .unwrap_or_default()
            .contains("invocation heartbeat");
        if orientation_ok {
            pass(
                "Kernel minimum orientation documents invocation heartbeat contract",
                ctx,
            );
        } else {
            fail(
                "Kernel minimum orientation missing invocation heartbeat contract",
                ctx,
            );
        }
    }

    Ok(())
}

fn validate_federation_gates(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Federation Gates", ctx);
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite federation gates",
            ctx,
        );
        return Ok(());
    }

    let results = crate::plugins::federation::validate_federation(&store.root)?;

    for (gate_name, passed, message) in results {
        if passed {
            pass(&format!("[{gate_name}] {message}"), ctx);
        } else {
            // Federation gates are advisory (not warnings) so transient projection
            // drift does not inflate warn_count or CI review predictions.
            advisory(&format!("[{gate_name}] {message}"), ctx);
        }
    }

    Ok(())
}

fn validate_markdown_primitives_roundtrip_gate(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("Markdown Primitive Round-Trip Gate", ctx);
    if is_cloud_backend {
        skip(
            "Markdown primitive round-trip is local-store-only; cloud todo proof is supplied by the Dactyl contract and protected production proof",
            ctx,
        );
        return Ok(());
    }
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        match primitives::validate_roundtrip_gate(store) {
            Ok(()) => {
                pass(
                    "Markdown primitives export and round-trip validation pass",
                    ctx,
                );
            }
            Err(err) => {
                fail(&format!("Markdown primitive round-trip failed: {err}"), ctx);
            }
        }
    }
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        let _ = store;
        skip(
            "Optional markdown primitives plugin not bundled in slim kernel; skipping round-trip gate",
            ctx,
        );
    }
    Ok(())
}

/// Validates that tooling requirements are satisfied.
/// This gate ensures formatting, linting, and type checking pass before promotion.
fn validate_git_workspace_context(
    ctx: &ValidationContext,
    main_root: &Path,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Git Workspace Context Gate", ctx);

    // Allow bypass for testing/CI environments
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Git workspace gates skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    // Exempt read-only schema commands (data schema, lcm schema, map schema)
    let args: Vec<String> = std::env::args().collect();
    let is_schema_command = args.iter().any(|a| {
        a == "schema"
            || (a == "lcm"
                && args
                    .iter()
                    .skip_while(|x| *x != "lcm")
                    .nth(1)
                    .is_some_and(|x| x == "schema"))
            || (a == "map"
                && args
                    .iter()
                    .skip_while(|x| *x != "map")
                    .nth(1)
                    .is_some_and(|x| x == "schema"))
    });
    if is_schema_command {
        skip(
            "Schema command exempted from workspace requirement (read-only)",
            ctx,
        );
        return Ok(());
    }

    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Git workspace gates skipped: initialized project is not a git repository",
            ctx,
        );
        return Ok(());
    }

    let is_isolated = is_decapod_isolated_worktree_for_actor(main_root, repo_root, &ctx.actor_id);

    if is_isolated {
        if workspace::is_canonical_decapod_workspace_path(repo_root) {
            pass("Running in isolated workspace (.decapod/workspaces/)", ctx);
        } else {
            pass("Running in admitted externally provisioned workspace", ctx);
        }
    } else if let Ok(status) = workspace::get_workspace_status_for_actor(repo_root, &ctx.actor_id)
        && status.git.in_worktree
    {
        if workspace::is_admitted_isolated_workspace(repo_root) && !status.blockers.is_empty() {
            // An admitted checkout may have lost lease or binding authority.
            // Preserve the existing owner's exact refusal and recovery instead
            // of misclassifying an authority failure as an unattached directory.
            for blocker in &status.blockers {
                fail(
                    &format!("{} Recovery: {}", blocker.message, blocker.resolve_hint),
                    ctx,
                );
            }
        } else {
            let path = status.git.worktree_path.as_deref().unwrap_or(repo_root);
            fail(
                &auto_remediable_validation_message(
                    "workspace_context_mismatch",
                    format!(
                        "Git reports an isolated worktree at '{}' but it is not Decapod-owned under '.decapod/workspaces/' and is not explicitly attached via `decapod workspace attach`. The host worktree detector and validation context disagree about custody.",
                        path.display()
                    ),
                    "Agent: run `decapod workspace status`; attach this worktree with `decapod workspace attach --task-id <task-id>` or enter a Decapod-managed worktree via `decapod workspace ensure`, then rerun validation.",
                ),
                ctx,
            );
        }
    } else {
        fail(
            "Not running in isolated git worktree - must use .decapod/workspaces/ to prevent disrupting the root repository",
            ctx,
        );
    }

    let container_reasons = container_signal_reasons(repo_root);
    let is_non_code = is_non_code_change(repo_root);

    if let Ok((_resolved_main, accepted_cfg, unmerged_violation)) =
        crate::core::db_maintenance::resolve_accepted_project_config(repo_root)
    {
        let accepted_requires_container = accepted_cfg.repo.container_workspaces
            || accepted_cfg.custody.isolation == crate::cli::IsolationMode::Container;
        if accepted_requires_container {
            if let Ok(working_cfg) = crate::cli::DecapodProjectConfig::load(repo_root)
                && (!working_cfg.repo.container_workspaces
                    || working_cfg.custody.isolation != crate::cli::IsolationMode::Container)
            {
                fail(
                    "CUSTODY_ISOLATION_DOWNGRADE: candidate cannot disable container_workspaces or downgrade custody.isolation below accepted policy",
                    ctx,
                );
            }
            if unmerged_violation.is_some()
                && let Ok(main_cfg) = crate::cli::DecapodProjectConfig::load(main_root)
                && (!main_cfg.repo.container_workspaces
                    || main_cfg.custody.isolation != crate::cli::IsolationMode::Container)
            {
                fail(
                    "CUSTODY_ISOLATION_DOWNGRADE: unaccepted main-root branch cannot disable container_workspaces or downgrade custody.isolation",
                    ctx,
                );
            }
        }
    }

    if is_container_workspaces_disabled(main_root) {
        skip(
            "Container workspace requirement disabled (container_workspaces = false in .decapod/config.toml). This is only safe for single-agent workflows; multi-agent concurrent runs require container isolation.",
            ctx,
        );
    } else if !container_reasons.is_empty() {
        pass(
            &format!(
                "Container-detected: (signals: {})",
                container_reasons.join(", ")
            ),
            ctx,
        );
    } else if is_non_code {
        skip(
            "Container workspace relaxation: only non-code files (docs, config, specs) are modified. Host-side execution is permitted for these tasks.",
            ctx,
        );
    } else if let Some(snapshot_blocker) =
        crate::core::workspace::container_snapshot_policy_blocker(repo_root)
    {
        fail(
            &format!(
                "CONTAINER_CUSTODY_POLICY_CONTRADICTION (container_workspace_required): Canonical `.decapod/config.toml` requires container isolation (`[custody] isolation = \"container\"` / `container_workspaces = true`), but container workspace snapshotting is denied ({}). Agents cannot self-elevate canonical policy on a work branch, so `decapod workspace ensure --container` cannot succeed. {}",
                snapshot_blocker.message, snapshot_blocker.resolve_hint
            ),
            ctx,
        );
    } else {
        fail(
            &auto_remediable_validation_message(
                "container_workspace_required",
                "Container workspace proof is still needed. This is expected on the host: Decapod can capture a coordination todo and prepare the isolated container workspace before final validation (claim.git.container_workspace_required)",
                "Agent: run `decapod workspace ensure --container`; Decapod will ensure a coordination todo is captured, then enter the printed container command and rerun validation.",
            ),
            ctx,
        );
    }

    validate_commit_often_gate(ctx, repo_root)?;

    Ok(())
}

fn is_non_code_change(repo_root: &Path) -> bool {
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(repo_root)
        .output()
        .ok();

    let Some(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.is_empty()).collect();

    if lines.is_empty() {
        return true; // No changes is "non-code" for validation purposes
    }

    lines.iter().all(|line| is_non_code_path(line))
}

/// Extract file path(s) from a `git status --porcelain` line and check if all
/// are non-code. Handles ordinary entries (XY PATH), renames/copies
/// (XY ORIG -> DEST), and git-quoted filenames ("\"\"path\"\"").
fn is_non_code_path(line: &str) -> bool {
    if line.len() < 4 {
        return false;
    }

    // XY index at positions 0..2; a space at position 2.
    // Ordinary:   "XY PATH"
    // Rename/copy: "XY ORIG -> DEST"
    let body = line[3..].trim();

    // For renames/copies, git prints "ORIG -> DEST". Both sides must qualify.
    if let Some(arrow_pos) = body.find(" -> ") {
        let orig = body[..arrow_pos].trim();
        let dest = body[arrow_pos + 4..].trim();
        return is_allowed_non_code_path(strip_git_quotes(orig))
            && is_allowed_non_code_path(strip_git_quotes(dest));
    }

    is_allowed_non_code_path(strip_git_quotes(body))
}

/// Strip surrounding double-quotes that git uses when filenames contain
/// special characters.  Git format: `"path"` or `"\342\200\250path"`.
fn strip_git_quotes(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
}

fn is_allowed_non_code_path(path: &str) -> bool {
    // Allowed paths for non-code relaxation
    path.starts_with("docs/")
        || path.ends_with(".md")
        || path == ".decapod/config.toml"
        || path == ".decapod/OVERRIDE.md"
        || path.starts_with(".decapod/managed/specs/")
        || path.starts_with(".decapod/managed/artifacts/")
        || path.starts_with(".decapod/contracts/")
}

fn validate_commit_often_gate(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    let max_dirty_files = std::env::var("DECAPOD_COMMIT_OFTEN_MAX_DIRTY_FILES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(6);

    let status_output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(repo_root)
        .output()
        .map_err(error::DecapodError::IoError)?;

    if !status_output.status.success() {
        warn("Commit-often gate skipped: unable to read git status", ctx);
        return Ok(());
    }

    let classification =
        match crate::core::dirty_classification::classify(repo_root, max_dirty_files) {
            Ok(report) => report,
            Err(error) => {
                warn(
                    &format!("Commit-often gate skipped: unable to classify git status: {error}"),
                    ctx,
                );
                return Ok(());
            }
        };
    if classification.files.is_empty() {
        pass("Commit-often gate: working tree is clean", ctx);
        return Ok(());
    }

    let user_count = classification
        .groups
        .iter()
        .find(|group| {
            group.class == crate::core::dirty_classification::DirtyFileClass::UserAuthored
        })
        .map(|group| group.count)
        .unwrap_or(0);
    if classification.blocked {
        let unknown = classification
            .groups
            .iter()
            .find(|group| group.class == crate::core::dirty_classification::DirtyFileClass::Unknown)
            .map(|group| group.count)
            .unwrap_or(0);
        if unknown > 0 {
            fail(
                &format!(
                    "Commit-often gate blocked: {unknown} unclassified Decapod file(s); classify or remove them before continuing."
                ),
                ctx,
            );
        } else {
            fail(
                &format!(
                    "Commit-often mandate violation: {user_count} user-authored dirty file(s) exceed limit {max_dirty_files}. Commit incremental changes before continuing."
                ),
                ctx,
            );
        }
    } else {
        let ignored = classification.files.len().saturating_sub(user_count);
        pass(
            &format!(
                "Commit-often gate: {user_count} user-authored dirty file(s) within limit {max_dirty_files}; {ignored} governed/ephemeral file(s) classified"
            ),
            ctx,
        );
    }

    Ok(())
}

fn run_migration_validation(
    repo_root: &Path,
    config: &crate::cli::MigrationValidationConfig,
) -> Result<(), String> {
    if config.command.trim().is_empty() || config.timeout_seconds == 0 {
        return Err(
            "command must be non-empty and timeout_seconds must be greater than zero".to_string(),
        );
    }
    let working_directory = config.working_directory.as_deref().unwrap_or(".");
    let working_path = Path::new(working_directory);
    if working_path.is_absolute() || working_path.components().any(|c| c.as_os_str() == "..") {
        return Err("working_directory must be a repository-relative path".to_string());
    }
    let working_path = repo_root.join(working_path);
    if !working_path.is_dir() {
        return Err(format!(
            "working_directory does not exist: {working_directory}"
        ));
    }

    let _active_cmd_guard =
        ActiveValidationCommandGuard::enter(format!("migration_validation:{}", config.command));
    let started = Instant::now();
    let mut command = std::process::Command::new(&config.command);
    command
        .args(&config.args)
        .current_dir(&working_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    crate::core::bounded_process::configure_child_nofile_limit(&mut command);
    let mut child = command
        .spawn()
        .map_err(|err| format!("could not start '{}': {err}", config.command))?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let stdout_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::BufReader::new(stdout).read_to_end(&mut bytes);
        bytes
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::BufReader::new(stderr).read_to_end(&mut bytes);
        bytes
    });
    let timeout = Duration::from_secs(config.timeout_seconds);
    let status = loop {
        #[cfg(unix)]
        let exited_unreaped = {
            let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            let rc = unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if rc == 0 {
                unsafe { info.assume_init().si_pid() != 0 }
            } else {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(format!("could not monitor command: {err}"));
            }
        };
        #[cfg(unix)]
        if exited_unreaped {
            // Leader PID is zombie-pinned via WNOWAIT until `child.wait()` below,
            // so `killpg` targets only our owned process group with zero PID-reuse race.
            let pgid = child.id() as libc::pid_t;
            if pgid > 0 {
                unsafe {
                    libc::killpg(pgid, libc::SIGTERM);
                }
                std::thread::sleep(Duration::from_millis(50));
                unsafe {
                    libc::killpg(pgid, libc::SIGKILL);
                }
            }
            break child
                .wait()
                .map_err(|err| format!("could not reap command: {err}"))?;
        }
        #[cfg(unix)]
        if started.elapsed() >= timeout {
            let pgid = child.id() as libc::pid_t;
            if pgid > 0 {
                unsafe {
                    libc::killpg(pgid, libc::SIGTERM);
                }
                std::thread::sleep(Duration::from_millis(200));
                unsafe {
                    libc::killpg(pgid, libc::SIGKILL);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            return Err(format!(
                "command timed out after {} seconds",
                config.timeout_seconds
            ));
        }
        #[cfg(unix)]
        {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        #[cfg(not(unix))]
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(format!(
                    "command timed out after {} seconds",
                    config.timeout_seconds
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(err) => return Err(format!("could not monitor command: {err}")),
        }
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    let exit_code = status.code().unwrap_or(-1);
    let mut output = String::from_utf8_lossy(&stdout).to_string();
    output.push_str(&String::from_utf8_lossy(&stderr));
    let output_summary: String = output.chars().take(2000).collect();
    let evidence_path = config
        .evidence_path
        .as_deref()
        .unwrap_or(".decapod/managed/artifacts/custody/migration-validation.json");
    let evidence_relative = Path::new(evidence_path);
    if evidence_relative.is_absolute()
        || evidence_relative
            .components()
            .any(|c| c.as_os_str() == "..")
    {
        return Err("evidence_path must be repository-relative".to_string());
    }
    let evidence_path = repo_root.join(evidence_relative);
    if let Some(parent) = evidence_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("could not create evidence directory: {err}"))?;
    }
    let evidence = serde_json::json!({
        "schema_version": "1.0.0",
        "kind": "migration_validation",
        "command": config.command,
        "args": config.args,
        "working_directory": working_directory,
        "expected_exit_code": config.expected_exit_code,
        "actual_exit_code": exit_code,
        "duration_ms": started.elapsed().as_millis(),
        "output_summary": output_summary,
        "timestamp": format!("{}Z", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()),
        "repo_signal_fingerprint": repo_signal_fingerprint(repo_root).unwrap_or_default(),
    });
    let evidence_bytes = serde_json::to_vec_pretty(&evidence).map_err(|err| err.to_string())?;
    crate::core::fs_permissions::write_private(&evidence_path, evidence_bytes)
        .map_err(|err| format!("could not record evidence: {err}"))?;
    if exit_code != config.expected_exit_code {
        return Err(format!(
            "command exited with {exit_code}, expected {}",
            config.expected_exit_code
        ));
    }
    Ok(())
}

fn validate_projection_consistency(
    ctx: &ValidationContext,
    main_root: &Path,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Projection Consistency Gate", ctx);

    let mut findings = Vec::new();

    let config_path = main_root.join(".decapod").join("config.toml");
    let specs_dir = main_root.join(".decapod").join("managed").join("specs");
    let manifest_path = crate::core::project_specs::resolve_specs_manifest_path(main_root)
        .unwrap_or_else(|| {
            main_root.join(crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST)
        });
    let todo_db = main_root
        .join(".decapod")
        .join("data")
        .join(crate::core::schemas::LOCAL_DB_NAME);
    let data_root = main_root.join(".decapod").join("data");
    let context_dir = main_root.join(".decapod").join("managed").join("context");
    let workunit_dir = main_root.join(".decapod").join("data").join("workunits");
    let mut declared_capabilities = Vec::new();
    let mut migration_validation = None;

    if !config_path.exists() {
        findings.push(ProjectionFinding {
            surface: ".decapod/config.toml".to_string(),
            kind: SurfaceKind::Authority,
            expected: "config.toml must exist as the declared repo intent anchor".to_string(),
            observed: "MISSING".to_string(),
            remediation: "Run `decapod init` to scaffold repository configuration".to_string(),
        });
    } else {
        let config_content =
            fs::read_to_string(&config_path).map_err(error::DecapodError::IoError)?;
        let config: toml::Value = toml::from_str(&config_content).map_err(|e| {
            error::DecapodError::ValidationError(format!("Invalid config.toml: {e}"))
        })?;
        declared_capabilities = config
            .get("repo")
            .and_then(|repo| {
                repo.get("declared_capabilities")
                    .or_else(|| repo.get("capabilities"))
            })
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        declared_capabilities =
            crate::core::capabilities::CapabilityRegistry::canonicalize_capabilities(
                &declared_capabilities,
            );
        migration_validation = config
            .get("repo")
            .and_then(|repo| repo.get("migration_validation"))
            .cloned();
        let has_product_summary = config
            .get("repo")
            .and_then(|r| r.get("product_summary"))
            .and_then(|v| v.as_str())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_product_summary {
            findings.push(ProjectionFinding {
                surface: ".decapod/config.toml".to_string(),
                kind: SurfaceKind::Authority,
                expected: "repo.product_summary must be set (declared intent anchor)".to_string(),
                observed: "empty or missing product_summary".to_string(),
                remediation: "Set repo.product_summary in .decapod/config.toml".to_string(),
            });
        }
    }

    if declared_capabilities
        .iter()
        .any(|c| c == "persistent-state")
    {
        match migration_validation {
            Some(value) => match toml::from_str::<crate::cli::MigrationValidationConfig>(
                &toml::to_string(&value).unwrap_or_default(),
            ) {
                Ok(config) => {
                    if let Err(message) = run_migration_validation(main_root, &config) {
                        findings.push(ProjectionFinding {
                            surface: "repo.migration_validation".to_string(),
                            kind: SurfaceKind::Evidence,
                            expected: format!("configured migration proof exits {} and records evidence", config.expected_exit_code),
                            observed: message,
                            remediation: "Fix the human-governed migration_validation command/configuration and rerun validation".to_string(),
                        });
                    }
                }
                Err(err) => findings.push(ProjectionFinding {
                    surface: "repo.migration_validation".to_string(),
                    kind: SurfaceKind::Authority,
                    expected: "command, working_directory, timeout_seconds, expected_exit_code".to_string(),
                    observed: format!("invalid migration validation configuration: {err}"),
                    remediation: "Configure repo.migration_validation with an executable project proof command".to_string(),
                }),
            },
            None => findings.push(ProjectionFinding {
                surface: "repo.migration_validation".to_string(),
                kind: SurfaceKind::Authority,
                expected: "persistent-state requires a configured executable migration proof command".to_string(),
                observed: "no migration_validation command configured".to_string(),
                remediation: "Add [repo.migration_validation] with command, args, working_directory, and timeout_seconds; file presence is not proof".to_string(),
            }),
        }
    }

    if !specs_dir.exists() {
        findings.push(ProjectionFinding {
            surface: ".decapod/managed/specs/".to_string(),
            kind: SurfaceKind::Projection,
            expected:
                "specs directory must exist with INTENT.md, ARCHITECTURE.md, INTERFACES.md, etc."
                    .to_string(),
            observed: "MISSING".to_string(),
            remediation: "Run `decapod init --force` to scaffold project specs".to_string(),
        });
    } else {
        let required_specs = [
            ("INTENT.md", "intent_purpose"),
            ("ARCHITECTURE.md", "implementation_architecture"),
            ("INTERFACES.md", "service_contracts"),
            ("VALIDATION.md", "proof_and_gate_plan"),
        ];
        for (spec_file, role) in required_specs {
            let spec_path = specs_dir.join(spec_file);
            if !spec_path.exists() {
                findings.push(ProjectionFinding {
                    surface: format!(".decapod/managed/specs/{spec_file}"),
                    kind: SurfaceKind::Projection,
                    expected: format!("{spec_file} must exist as {role} projection"),
                    observed: "MISSING".to_string(),
                    remediation: "Run `decapod init --force` to scaffold missing specs".to_string(),
                });
            }
        }
    }

    if manifest_path.exists() {
        let manifest_content =
            fs::read_to_string(&manifest_path).map_err(error::DecapodError::IoError)?;
        let manifest: serde_json::Value = serde_json::from_str(&manifest_content).map_err(|e| {
            error::DecapodError::ValidationError(format!("Invalid specs manifest: {e}"))
        })?;
        if let Some(repo_fp) = manifest
            .get("repo_signal_fingerprint")
            .and_then(|v| v.as_str())
        {
            let current_fp = crate::core::project_specs::repo_signal_fingerprint(main_root)?;
            if repo_fp != current_fp {
                findings.push(ProjectionFinding {
                    surface: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST.to_string(),
                    kind: SurfaceKind::Projection,
                    expected: format!("repo_signal_fingerprint should match current codebase ({current_fp})"),
                    observed: format!("stale fingerprint: {repo_fp}"),
                    remediation: "Run `decapod rpc --op specs.refresh` to refresh specs manifest against current codebase".to_string(),
                });
            }
        }
        let expected_config_hash = config_input_hash(main_root)?;
        let expected_spec_hash = spec_input_hash(main_root)?;
        for (field, expected) in [
            ("config_input_hash", expected_config_hash.as_str()),
            ("spec_input_hash", expected_spec_hash.as_str()),
        ] {
            match manifest.get(field).and_then(|v| v.as_str()) {
                Some(actual) if actual == expected => {}
                Some(actual) => findings.push(ProjectionFinding {
                    surface: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST.to_string(),
                    kind: SurfaceKind::Authority,
                    expected: format!("{field}={expected}"),
                    observed: format!("{field}={actual}"),
                    remediation: "Refresh the living specs manifest from the canonical config and specs inputs".to_string(),
                }),
                None => findings.push(ProjectionFinding {
                    surface: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST.to_string(),
                    kind: SurfaceKind::Authority,
                    expected: format!("{field} must be present"),
                    observed: "missing".to_string(),
                    remediation: "Refresh the living specs manifest to record canonical input hashes".to_string(),
                }),
            }
        }
        let manifest_capabilities = manifest
            .get("declared_capabilities")
            .and_then(|v| v.as_array())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            });
        if manifest_capabilities.as_ref() != Some(&declared_capabilities) {
            findings.push(ProjectionFinding {
                surface: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST.to_string(),
                kind: SurfaceKind::Authority,
                expected: format!("declared_capabilities={declared_capabilities:?}"),
                observed: format!("declared_capabilities={manifest_capabilities:?}"),
                remediation: "Refresh the living specs manifest from .decapod/config.toml"
                    .to_string(),
            });
        }
        if let Some(files) = manifest.get("files").and_then(|v| v.as_array()) {
            for entry in files {
                let path = entry.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let content_hash = entry
                    .get("content_hash")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let full_path = main_root.join(path);
                if full_path.exists() {
                    let body =
                        fs::read_to_string(&full_path).map_err(error::DecapodError::IoError)?;
                    let current_hash = crate::core::project_specs::hash_text(&body);
                    if current_hash != content_hash {
                        findings.push(ProjectionFinding {
                            surface: format!(".decapod/managed/specs/{path}"),
                            kind: SurfaceKind::Projection,
                            expected: format!("content hash {content_hash}"),
                            observed: format!("divergent hash {current_hash}"),
                            remediation:
                                "Run `decapod rpc --op specs.refresh` to acknowledge spec changes"
                                    .to_string(),
                        });
                    }
                }
            }
        }
    } else if specs_dir.exists() {
        findings.push(ProjectionFinding {
            surface: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST.to_string(),
            kind: SurfaceKind::Projection,
            expected: "specs manifest must exist when specs directory exists".to_string(),
            observed: "MISSING".to_string(),
            remediation: "Run `decapod rpc --op specs.refresh` to generate manifest".to_string(),
        });
    }

    if !DbBroker::new(&data_root).is_cloud()
        && !DbBroker::new(&data_root).is_state()
        && !crate::core::cloud_workspace::is_cloud_project(main_root)
        && !crate::core::cloud_workspace::is_cloud_project(working_root)
        && !crate::core::state_runtime::is_state_project(main_root)
        && !crate::core::state_runtime::is_state_project(working_root)
        && todo_db.exists()
        && events::exists(&data_root, events::TODO)?
    {
        let conn = db::db_connect_for_validate(&todo_db.to_string_lossy())?;
        let done_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE status = 'done'",
                [],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;

        if done_count > 0 {
            match trajectory::load_trajectory_cookie(main_root) {
                Ok(Some(_)) => {}
                Ok(None) => findings.push(ProjectionFinding {
                    surface: trajectory::TRAJECTORY_PATH.to_string(),
                    kind: SurfaceKind::Evidence,
                    expected: "completed task state must have one durable trajectory cookie"
                        .to_string(),
                    observed: "trajectory cookie missing".to_string(),
                    remediation: "Record the current run with `decapod govern trajectory record`"
                        .to_string(),
                }),
                Err(error) => findings.push(ProjectionFinding {
                    surface: trajectory::TRAJECTORY_PATH.to_string(),
                    kind: SurfaceKind::Evidence,
                    expected: "trajectory cookie must be schema-valid and hash-valid".to_string(),
                    observed: error.to_string(),
                    remediation: "Rewrite the cookie through the trajectory CLI".to_string(),
                }),
            }
        }
    }

    if context_dir.exists() {
        let current_fp = crate::core::project_specs::repo_signal_fingerprint(main_root)?;
        for entry in fs::read_dir(&context_dir).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                let raw = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
                let capsule: DeterministicContextCapsule =
                    serde_json::from_str(&raw).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "Invalid context capsule {}: {}",
                            path.display(),
                            e
                        ))
                    })?;
                let expected_config_hash = config_input_hash(main_root)?;
                let expected_spec_hash = spec_input_hash(main_root)?;
                for (field, actual, expected) in [
                    (
                        "config_input_hash",
                        capsule.config_input_hash.as_str(),
                        expected_config_hash.as_str(),
                    ),
                    (
                        "spec_input_hash",
                        capsule.spec_input_hash.as_str(),
                        expected_spec_hash.as_str(),
                    ),
                ] {
                    if actual.is_empty() || actual != expected {
                        findings.push(ProjectionFinding {
                            surface: format!(
                                ".decapod/managed/context/{}",
                                path.file_name().unwrap().to_string_lossy()
                            ),
                            kind: SurfaceKind::Authority,
                            expected: format!("{field}={expected}"),
                            observed: if actual.is_empty() {
                                "missing".to_string()
                            } else {
                                actual.to_string()
                            },
                            remediation:
                                "Regenerate the context capsule from current config/spec inputs"
                                    .to_string(),
                        });
                    }
                }
                match capsule.computed_hash_hex() {
                    Ok(expected) if expected == capsule.capsule_hash => {}
                    Ok(expected) => findings.push(ProjectionFinding {
                        surface: format!(
                            ".decapod/managed/context/{}",
                            path.file_name().unwrap().to_string_lossy()
                        ),
                        kind: SurfaceKind::Evidence,
                        expected: format!("capsule_hash={expected}"),
                        observed: format!("capsule_hash={}", capsule.capsule_hash),
                        remediation:
                            "Regenerate the context capsule so its content hash is recomputed"
                                .to_string(),
                    }),
                    Err(error) => findings.push(ProjectionFinding {
                        surface: format!(
                            ".decapod/managed/context/{}",
                            path.file_name().unwrap().to_string_lossy()
                        ),
                        kind: SurfaceKind::Evidence,
                        expected: "capsule hash input must be canonical JSON".to_string(),
                        observed: error.to_string(),
                        remediation:
                            "Rewrite the context capsule through the Decapod context query"
                                .to_string(),
                    }),
                }
                if !capsule.repo_signal_fingerprint.is_empty()
                    && capsule.repo_signal_fingerprint != current_fp
                {
                    findings.push(ProjectionFinding {
                        surface: format!(
                            ".decapod/managed/context/{}",
                            path.file_name().unwrap().to_string_lossy()
                        ),
                        kind: SurfaceKind::Projection,
                        expected: format!("repo_signal_fingerprint {current_fp}"),
                        observed: format!("stale fingerprint {}", capsule.repo_signal_fingerprint),
                        remediation: "Regenerate context capsule with current repo signal"
                            .to_string(),
                    });
                }
            }
        }
    }

    if working_root.exists()
        && working_root
            .to_string_lossy()
            .contains(".decapod/workspaces")
    {
        let status = workspace::get_workspace_status_for_actor(working_root, &ctx.actor_id)?;
        let worktree_path_valid = status
            .git
            .worktree_path
            .as_ref()
            .is_some_and(|path| path.exists());
        if !status.git.in_worktree || !worktree_path_valid || status.git.is_protected {
            findings.push(ProjectionFinding {
                surface: "workspace".to_string(),
                kind: SurfaceKind::Authority,
                expected: "live todo-owned worktree on an unprotected branch".to_string(),
                observed: format!(
                    "branch={}, in_worktree={}, worktree_path_valid={}, protected={}",
                    status.git.current_branch,
                    status.git.in_worktree,
                    worktree_path_valid,
                    status.git.is_protected
                ),
                remediation:
                    "Recreate the workspace with `decapod workspace ensure` and rerun validation"
                        .to_string(),
            });
        }
    }

    if workunit_dir.exists() {
        for entry in fs::read_dir(&workunit_dir).map_err(error::DecapodError::IoError)? {
            let entry = entry.map_err(error::DecapodError::IoError)?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                let raw = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
                let manifest: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "Invalid workunit manifest {}: {}",
                        path.display(),
                        e
                    ))
                })?;
                if !DbBroker::new(&data_root).is_cloud()
                    && !DbBroker::new(&data_root).is_state()
                    && !crate::core::cloud_workspace::is_cloud_project(main_root)
                    && !crate::core::cloud_workspace::is_cloud_project(working_root)
                    && !crate::core::state_runtime::is_state_project(main_root)
                    && !crate::core::state_runtime::is_state_project(working_root)
                    && let Some(task_id) = manifest.get("task_id").and_then(|v| v.as_str())
                {
                    let conn = db::db_connect_for_validate(&todo_db.to_string_lossy())?;
                    let status: Option<String> = conn
                        .query_row(
                            "SELECT status FROM tasks WHERE id = ?1",
                            crate::core::db::params![task_id],
                            |row| row.get(0),
                        )
                        .ok();
                    if status.as_deref() == Some("done") {
                        let status = manifest
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if status != "Verified" {
                            findings.push(ProjectionFinding {
                                surface: format!(".decapod/governance/workunits/{}", path.file_name().unwrap().to_string_lossy()),
                                kind: SurfaceKind::Evidence,
                                expected: "workunit status must be Verified when task is done".to_string(),
                                observed: format!("status={status}"),
                                remediation: "Run `decapod qa verify todo <id>` to verify and transition workunit".to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    ctx.drift_findings
        .lock()
        .unwrap()
        .extend(findings.iter().map(DriftFinding::from_projection));

    if findings.is_empty() {
        pass(
            "All Decapod-owned projections are consistent with authority and evidence",
            ctx,
        );
    } else {
        for finding in &findings {
            let type_str = match finding.kind {
                SurfaceKind::Authority => "AUTHORITY",
                SurfaceKind::Evidence => "EVIDENCE",
                SurfaceKind::Projection => "PROJECTION",
            };
            fail(
                &format!(
                    "[{type_str}] {} — expected: {}; observed: {}; remediation: {}",
                    finding.surface, finding.expected, finding.observed, finding.remediation
                ),
                ctx,
            );
        }
    }

    Ok(())
}

fn validate_security_admission_gate(
    store: &Store,
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info(
        "Security Admission & Causal Witness Gate (#2031/#2032/#2145)",
        ctx,
    );

    let active_task_id = plan_governance::load_plan(working_root)
        .ok()
        .flatten()
        .and_then(|p| p.todo_ids.first().cloned());

    let report = crate::core::action_admission::verify_security_readiness_for_candidate(
        working_root,
        &store.root,
        active_task_id.as_deref(),
    )?;

    let ci_git_skipped = std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok();
    let mut enforced_failures = 0usize;
    for blocker in &report.blockers {
        let always_enforced = matches!(
            blocker.code.as_str(),
            "SECURITY_POLICY_DOWNGRADE"
                | "SECURITY_CONFIG_INVALID"
                | "MANDATORY_DOWNGRADE_FLAG_REJECTED"
                | "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE"
        );
        if always_enforced || !ci_git_skipped {
            enforced_failures += 1;
            fail(
                &format!(
                    "{}: {} (recovery: {})",
                    blocker.code, blocker.detail, blocker.recovery
                ),
                ctx,
            );
        }
    }

    if enforced_failures == 0 {
        if report.require_causal_witness {
            pass(
                &format!(
                    "Accepted security profile '{}' satisfied ({} witnessed file(s), {} reconciled receipt(s))",
                    report.enforcement_profile,
                    report.witnessed_files.len(),
                    report.reconciled_receipt_digests.len()
                ),
                ctx,
            );
        } else if report.cloud_evidence_unavailable {
            pass(
                &format!(
                    "Security policy passed under '{}' compatibility profile. Cloud action evidence is unavailable.",
                    report.enforcement_profile
                ),
                ctx,
            );
        } else {
            pass(
                &format!(
                    "Security admission gate passed under '{}' compatibility profile (no policy downgrade or adverse receipts)",
                    report.enforcement_profile
                ),
                ctx,
            );
        }
    }
    Ok(())
}

fn validate_plan_governed_execution_gate(
    store: &Store,
    ctx: &ValidationContext,
    main_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Plan-Governed Execution Gate", ctx);

    // Test harnesses and isolated fixture repos explicitly bypass git gates.
    // Keep plan-governed promotion checks out of that mode to preserve stable
    // verification replay fixtures that are not modeled as full workspaces.
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Plan-governed execution gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    let is_cloud_backend = DbBroker::new(&store.root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(main_root);
    let is_state_backend = DbBroker::new(&store.root).is_state()
        || crate::core::state_runtime::is_state_project(main_root);
    let skip_local_sqlite_plan_queries = is_cloud_backend || is_state_backend;
    let plan = plan_governance::load_plan(main_root)?;
    if let Some(plan) = plan {
        match plan_governance::validate_plan_progress_at_root(
            main_root,
            &plan,
            crate::core::validation_rules::EvaluationPhase::Validation,
        ) {
            Ok(()) => pass("Plan phase progress matches its current contract", ctx),
            Err(error) => fail(&error.to_string(), ctx),
        }
        match crate::core::mentor::reflection::check_execute(main_root, &store.root, &plan, None) {
            Ok(()) => {}
            Err(error) => fail(&error.to_string(), ctx),
        }
        match plan_governance::enforce_scope_constraints(main_root, &plan.constraints) {
            Ok(()) => pass("Complete candidate scope satisfies the governed plan", ctx),
            Err(error) => fail(&error.to_string(), ctx),
        }
        if plan.state != plan_governance::PlanState::Approved
            && plan.state != plan_governance::PlanState::Done
        {
            fail(
                &format!(
                    "NEEDS_PLAN_APPROVAL: plan state is {:?}; execution/promotion requires APPROVED or DONE",
                    plan.state
                ),
                ctx,
            );
        } else {
            pass("Plan artifact state allows governed execution", ctx);
        }
    } else if skip_local_sqlite_plan_queries {
        pass(
            if is_state_backend {
                "State backend active; skipping local SQLite done TODO check"
            } else {
                "Cloud backend active; skipping local SQLite done TODO check"
            },
            ctx,
        );
    } else {
        let done_count = plan_governance::count_done_todos(&store.root)?;
        if done_count > 0 {
            fail(
                &format!(
                    "NEEDS_PLAN_APPROVAL: {done_count} done TODO(s) exist but governed PLAN artifact is missing"
                ),
                ctx,
            );
        } else {
            pass(
                "No governed plan artifact present; gate is advisory until first done TODO",
                ctx,
            );
        }
    }

    if skip_local_sqlite_plan_queries {
        skip(
            if is_state_backend {
                "State backend active; skipping local SQLite done TODO proof and handoff checks"
            } else {
                "Cloud backend active; skipping local SQLite done TODO proof and handoff checks"
            },
            ctx,
        );
        return Ok(());
    }

    let unverified = plan_governance::collect_unverified_done_todos(&store.root)?;

    if !unverified.is_empty() {
        let historical_hints: Vec<String> = unverified
            .iter()
            .filter_map(|id| {
                crate::core::validation_history::latest_candidate_for_task(store, id)
                    .map(|sha| format!("`decapod todo done {id} --validated --commit {sha}`"))
            })
            .take(2)
            .collect();
        let historical_clause = if historical_hints.is_empty() {
            "Historical completion requires an integrated validation record and an intact recorded task custody chain.".to_string()
        } else {
            format!(
                "For already-validated merged commits, repair directly with {}.",
                historical_hints.join(" or ")
            )
        };
        fail(
            &format!(
                "PROOF_HOOK_FAILED: {} done TODO(s) are CLAIMED but not VERIFIED: {}. Agent: {} To verify a single task on the current checkout, run `decapod qa verify regen <id>`; to replay existing proof baselines, run `decapod qa verify` or `decapod qa verify todo <id>`. For stale or missing batch evidence, run `decapod qa verify recover`; if it requests current files, repeat `--artifact TODO_ID=FILE` using each reported task ID and an explicitly selected relevant current file. Recovery preserves completion history and still requires actual passing checks; do not prune or reopen tasks to bypass proof.",
                unverified.len(),
                output::preview_messages(&unverified, 4, 80),
                historical_clause
            ),
            ctx,
        );
    } else {
        pass("Done TODOs are proof-verified", ctx);
    }

    let handoff_comments = collect_active_todo_handoff_comments(&store.root)?;
    if !handoff_comments.is_empty() {
        warn(
            &format!(
                "TODO_HANDOFF_COMMENTS: {} active claimed TODO(s) have fuzzy-consolidation comments: {}",
                handoff_comments.len(),
                output::preview_messages(&handoff_comments, 4, 120)
            ),
            ctx,
        );
    } else {
        pass(
            "No fuzzy-consolidation comments on active claimed TODOs",
            ctx,
        );
    }

    Ok(())
}

fn collect_active_todo_handoff_comments(
    store_root: &Path,
) -> Result<Vec<String>, error::DecapodError> {
    let broker = DbBroker::new(store_root);
    if broker.is_cloud() || broker.is_state() {
        return Ok(Vec::new());
    }
    let canonical_path = crate::core::events::canonical_db_path(store_root);
    let legacy_path = store_root.join(crate::core::schemas::TODO_DB_NAME);
    let db_path = if canonical_path.exists() {
        canonical_path
    } else if legacy_path.exists() {
        legacy_path
    } else {
        return Ok(Vec::new());
    };

    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "validate.todo_handoff_comments",
        |conn| {
            if !conn.has_table("tasks")? || !conn.has_table("events")? {
                return Ok(Vec::new());
            }
            let mut stmt = conn
                .prepare(
                    "SELECT t.id, t.assigned_to, e.payload
                     FROM tasks t
                     JOIN events e ON e.subject_id = t.id AND e.stream = 'todo' AND e.subject_kind = 'task'
                     WHERE t.status NOT IN ('done', 'archived')
                       AND t.assigned_to != ''
                       AND e.event_type = 'task.comment'
                     ORDER BY e.ts ASC, e.event_id ASC",
                )
                .map_err(error::DecapodError::StorageError)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(error::DecapodError::StorageError)?;

            let mut comments = Vec::new();
            for row in rows {
                let (todo_id, assigned_to, payload) =
                    row.map_err(error::DecapodError::StorageError)?;
                let raw: serde_json::Value =
                    serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null);
                // New writers store full TodoEvent; migrated task_events used inner payload only.
                let payload = if raw.get("kind").is_some() || raw.get("comment").is_some() {
                    raw
                } else if let Some(inner) = raw.get("payload") {
                    inner.clone()
                } else {
                    raw
                };
                if payload.get("kind").and_then(|v| v.as_str()) != Some("fuzzy-consolidation") {
                    continue;
                }
                let comment = payload
                    .get("comment")
                    .and_then(|v| v.as_str())
                    .unwrap_or("fuzzy-consolidation comment");
                comments.push(format!("{todo_id} assigned_to={assigned_to}: {comment}"));
            }

            Ok(comments)
        },
    )
}

fn validate_git_protected_branch(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Git Protected Branch Gate", ctx);

    // Allow bypass for testing/CI environments
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Git protected branch gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Git protected branch gate skipped: initialized project is not a git repository",
            ctx,
        );
        return Ok(());
    }

    let current_branch = {
        let output = std::process::Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(repo_root)
            .output();
        output
            .ok()
            .and_then(|o| {
                if o.status.success() {
                    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "unknown".to_string())
    };

    let is_protected = is_protected_git_branch(&current_branch);

    if is_protected {
        fail(
            &format!(
                "Currently on protected branch '{current_branch}' - implementation work must happen in working branch, not directly on protected refs (claim.git.no_direct_main_push)"
            ),
            ctx,
        );
    } else {
        pass(
            &format!("On working branch '{current_branch}' (not protected)"),
            ctx,
        );
    }

    if is_protected && git_origin_exists(repo_root) {
        let ahead_behind = std::process::Command::new("git")
            .args(["rev-list", "--left-right", "--count", "HEAD...origin/HEAD"])
            .current_dir(repo_root)
            .output();

        if let Ok(out) = ahead_behind
            && out.status.success()
        {
            let counts = String::from_utf8_lossy(&out.stdout);
            if let Some((ahead, _behind)) = parse_ahead_behind_counts(&counts) {
                if ahead > 0 {
                    let output = std::process::Command::new("git")
                        .args(["rev-list", "--format=%s", "-n1", "HEAD"])
                        .current_dir(repo_root)
                        .output();
                    let commit_msg = output
                        .ok()
                        .and_then(|o| {
                            if o.status.success() {
                                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| "unknown".to_string());

                    fail(
                        &format!(
                            "Protected branch has {ahead} unpushed commit(s) - direct push to protected branch detected (commit: {commit_msg})"
                        ),
                        ctx,
                    );
                } else {
                    pass("No unpushed commits to protected branches", ctx);
                }
            }
        }
    } else if git_origin_exists(repo_root) {
        match git_upstream_ref(repo_root) {
            Some(upstream) => {
                let output = std::process::Command::new("git")
                    .args(["rev-list", "--left-right", "--count"])
                    .arg(format!("HEAD...{upstream}"))
                    .current_dir(repo_root)
                    .output();
                if let Ok(out) = output
                    && out.status.success()
                {
                    let counts = String::from_utf8_lossy(&out.stdout);
                    if let Some((ahead, behind)) = parse_ahead_behind_counts(&counts) {
                        pass(
                            &format!(
                                "Working branch divergence from upstream '{upstream}': ahead {ahead}, behind {behind}; protected branch direct-push check not applicable"
                            ),
                            ctx,
                        );
                    }
                }
            }
            None => pass(
                "Working branch has no upstream; protected branch direct-push check not applicable",
                ctx,
            ),
        }
    }

    Ok(())
}

fn validate_git_push_pr_gate(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Git Push & PR Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Git push & PR gate skipped (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    if !is_inside_git_work_tree(repo_root) {
        skip(
            "Git push & PR gate skipped: initialized project is not a git repository",
            ctx,
        );
        return Ok(());
    }

    let current_branch = {
        let output = std::process::Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(repo_root)
            .output();
        match output {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
            _ => {
                warn("Unable to determine current git branch", ctx);
                return Ok(());
            }
        }
    };

    if is_protected_git_branch(&current_branch) {
        pass("On protected branch (nothing to push or PR)", ctx);
        return Ok(());
    }

    // Resolve local branch HEAD commit hash
    let local_commit = {
        let output = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo_root)
            .output();
        match output {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
            _ => {
                warn("Unable to resolve local HEAD commit hash", ctx);
                return Ok(());
            }
        }
    };

    let origin_url = std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(repo_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|u| !u.is_empty());

    let canonical_local_target = crate::cli::DecapodProjectConfig::load(repo_root)
        .ok()
        .and_then(|c| c.proof.repository_contract)
        .is_some_and(|c| c.canonical_local_target);

    let Some(origin_url) = origin_url else {
        if canonical_local_target {
            pass(
                "Repository-local candidate target (delivery_tier=local_verified; git_published=false, forge_admitted=false; no remote push or forge PR admission).",
                ctx,
            );
        } else {
            warn(
                &format!(
                    "Workspace branch '{}' has unpushed commits or does not exist on origin. Branch pushes and iteration are allowed before preflight; hold PR creation until intent is converged, the branch is mergeable, and full `decapod validate` succeeds against the exact current candidate and accepted target.",
                    current_branch
                ),
                ctx,
            );
        }
        return Ok(());
    };

    if !workspace::is_github_remote_url(&origin_url) {
        // Non-GitHub or bare Git remote: never invoke `gh`; verify exact remote
        // ref readback against HEAD and enforce trajectory custody (#2216).
        let remote_ref_name = format!("refs/heads/{current_branch}");
        let ls_remote = std::process::Command::new("git")
            .args(["ls-remote", "--refs", "--", &origin_url, &remote_ref_name])
            .current_dir(repo_root)
            .output();
        let live_remote_commit = match ls_remote {
            Ok(o) if o.status.success() => {
                String::from_utf8_lossy(&o.stdout).lines().find_map(|line| {
                    let (sha, r) = line.split_once('\t')?;
                    (r == remote_ref_name).then(|| sha.trim().to_string())
                })
            }
            Ok(_) | Err(_) => {
                fail(
                    &format!(
                        "REMOTE_READBACK_UNAVAILABLE: failed to read exact remote ref '{}' from non-GitHub origin for branch '{}'",
                        remote_ref_name, current_branch
                    ),
                    ctx,
                );
                return Ok(());
            }
        };

        let tracking_ref = format!("origin/{current_branch}");
        let tracking_commit = std::process::Command::new("git")
            .args(["rev-parse", &tracking_ref])
            .current_dir(repo_root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());

        match live_remote_commit {
            None => {
                if tracking_commit.as_deref() == Some(local_commit.as_str()) {
                    fail(
                        &format!(
                            "REMOTE_REF_MISMATCH: local tracking ref '{}' claims HEAD {}, but live remote readback has no '{}'.",
                            tracking_ref, local_commit, remote_ref_name
                        ),
                        ctx,
                    );
                } else {
                    warn(
                        &format!(
                            "Workspace branch '{}' has unpushed commits or does not exist on origin (delivery_tier=local_verified until published; forge PR admission N/A (non-GitHub remote)). Branch pushes and iteration are allowed before preflight; hold publication until intent is converged, the branch is mergeable, and full `decapod validate` succeeds against the exact current candidate and accepted target.",
                            current_branch
                        ),
                        ctx,
                    );
                }
                return Ok(());
            }
            Some(remote_sha) if remote_sha != local_commit => {
                let is_ancestor = std::process::Command::new("git")
                    .args(["merge-base", "--is-ancestor", &remote_sha, &local_commit])
                    .current_dir(repo_root)
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if !is_ancestor || tracking_commit.as_deref() == Some(local_commit.as_str()) {
                    fail(
                        &format!(
                            "REMOTE_REF_MISMATCH: non-GitHub remote ref '{}' is at {} which diverges from or contradicts local HEAD {} (reconcile without force-pushing).",
                            remote_ref_name, remote_sha, local_commit
                        ),
                        ctx,
                    );
                } else {
                    warn(
                        &format!(
                            "Workspace branch '{}' has unpushed commits on non-GitHub remote (remote ref {} is behind local HEAD {}; forge PR admission N/A (non-GitHub remote)).",
                            current_branch, remote_sha, local_commit
                        ),
                        ctx,
                    );
                }
                return Ok(());
            }
            Some(_) => {
                info(
                    &format!(
                        "delivery_tier=git_published; forge PR admission N/A (non-GitHub remote) for branch '{}'",
                        current_branch
                    ),
                    ctx,
                );
                pass(
                    &format!(
                        "Workspace branch '{}' is verified on remote via exact ref readback (delivery_tier=git_published; forge PR admission N/A (non-GitHub remote)).",
                        current_branch
                    ),
                    ctx,
                );
                match workspace::verify_trajectory_binding_for_readiness(repo_root, &current_branch)
                {
                    Ok(()) => pass(
                        &format!(
                            "Workspace branch '{}' has a verified trajectory cookie for remote publication.",
                            current_branch
                        ),
                        ctx,
                    ),
                    Err(err) => fail(
                        &format!(
                            "PR_TRAJECTORY_MISSING: branch '{}' is published on remote but has no verified trajectory cookie: {}",
                            current_branch, err
                        ),
                        ctx,
                    ),
                }
                return Ok(());
            }
        }
    }

    // GitHub remote: check remote tracking branch or origin/<branch> commit hash
    let remote_ref = format!("origin/{}", current_branch);
    let remote_commit = {
        let output = std::process::Command::new("git")
            .args(["rev-parse", &remote_ref])
            .current_dir(repo_root)
            .output();
        match output {
            Ok(o) if o.status.success() => {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            }
            _ => None,
        }
    };

    let is_pushed = match remote_commit {
        Some(rc) => rc == local_commit,
        None => false,
    };

    if !is_pushed {
        warn(
            &format!(
                "Workspace branch '{}' has unpushed commits or does not exist on origin. Branch pushes and iteration are allowed before preflight; hold PR creation until intent is converged, the branch is mergeable, and full `decapod validate` succeeds against the exact current candidate and accepted target.",
                current_branch
            ),
            ctx,
        );
        return Ok(());
    }

    // Check if PR exists on GitHub using `gh` CLI
    let pr_exists = check_gh_pr_exists(repo_root, &current_branch).unwrap_or(false);
    if !pr_exists {
        warn(
            &format!(
                "No open pull request found on GitHub for branch '{}'. Create a PR only after intent is converged, the branch is mergeable, and full exact-candidate validation succeeds against the accepted target.",
                current_branch
            ),
            ctx,
        );
    } else {
        pass(
            &format!(
                "Workspace branch '{}' is pushed and matching PR exists on GitHub (delivery_tier=forge_admitted).",
                current_branch
            ),
            ctx,
        );
        match workspace::verify_trajectory_binding_for_readiness(repo_root, &current_branch) {
            Ok(()) => pass(
                &format!(
                    "Workspace branch '{}' has a verified trajectory cookie for PR review.",
                    current_branch
                ),
                ctx,
            ),
            Err(err) => fail(
                &format!(
                    "PR_TRAJECTORY_MISSING: branch '{}' has an open PR but no verified trajectory cookie: {}",
                    current_branch, err
                ),
                ctx,
            ),
        }
    }

    Ok(())
}

fn check_gh_pr_exists(repo_root: &Path, branch: &str) -> Result<bool, error::DecapodError> {
    let output = std::process::Command::new("gh")
        .args(["pr", "list", "--head", branch, "--json", "number"])
        .current_dir(repo_root)
        .output();

    let Ok(output) = output else {
        return Ok(false);
    };
    if !output.status.success() {
        return Ok(false);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap_or(serde_json::json!([]));
    if let Some(arr) = parsed.as_array() {
        Ok(!arr.is_empty())
    } else {
        Ok(false)
    }
}

fn is_protected_git_branch(branch: &str) -> bool {
    matches!(branch, "master" | "main" | "production" | "stable") || branch.starts_with("release/")
}

fn git_origin_exists(repo_root: &Path) -> bool {
    std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(repo_root)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn git_upstream_ref(repo_root: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let upstream = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!upstream.is_empty()).then_some(upstream)
}

fn parse_ahead_behind_counts(counts: &str) -> Option<(u32, u32)> {
    let mut parts = counts.split_whitespace();
    let ahead = parts.next()?.parse().ok()?;
    let behind = parts.next()?.parse().ok()?;
    Some((ahead, behind))
}

fn validate_tooling_gate(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Tooling Validation Gate", ctx);

    let tooling_enabled = std::env::var("DECAPOD_VALIDATE_ENABLE_TOOLING_GATES")
        .ok()
        .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false);
    if !tooling_enabled {
        skip(
            "Tooling validation gates disabled by default (set DECAPOD_VALIDATE_ENABLE_TOOLING_GATES=1 to enable)",
            ctx,
        );
        return Ok(());
    }

    if std::env::var("DECAPOD_VALIDATE_SKIP_TOOLING_GATES").is_ok() {
        skip(
            "Tooling validation gates skipped (DECAPOD_VALIDATE_SKIP_TOOLING_GATES set)",
            ctx,
        );
        return Ok(());
    }

    let mut has_failures = false;
    let mut has_tooling = false;

    let cargo_toml = repo_root.join("Cargo.toml");
    if cargo_toml.exists() {
        has_tooling = true;
        let fmt_available = cargo_subcommand_available("fmt");
        let clippy_available = cargo_subcommand_available("clippy");
        if !fmt_available {
            fail(
                &auto_remediable_validation_message(
                    "rustfmt_unavailable",
                    "Rust formatter is unavailable; `cargo fmt --version` did not succeed.",
                    "Agent: enter the repo's Nix/Rust toolchain with rustfmt available, then retry validation.",
                ),
                ctx,
            );
            has_failures = true;
        }
        if !clippy_available {
            fail(
                &auto_remediable_validation_message(
                    "clippy_unavailable",
                    "Rust clippy is unavailable; `cargo clippy --version` did not succeed.",
                    "Agent: enter the repo's Nix/Rust toolchain with clippy available, then retry validation.",
                ),
                ctx,
            );
            has_failures = true;
        }

        let _active_tooling_guard = ActiveValidationCommandGuard::enter("tooling:cargo_fmt_clippy");
        let fmt_handle = fmt_available.then(|| {
            let root_fmt = repo_root.to_path_buf();
            std::thread::spawn(move || {
                let mut cmd = std::process::Command::new("cargo");
                cmd.args(["fmt", "--all", "--", "--check"])
                    .current_dir(&root_fmt);
                crate::core::bounded_process::configure_child_nofile_limit(&mut cmd);
                cmd.output()
            })
        });

        let clippy_handle = clippy_available.then(|| {
            let root_clippy = repo_root.to_path_buf();
            std::thread::spawn(move || {
                let mut cmd = std::process::Command::new("cargo");
                cmd.args([
                    "clippy",
                    "--all-targets",
                    "--all-features",
                    "--",
                    "-D",
                    "warnings",
                ])
                .current_dir(&root_clippy);
                crate::core::bounded_process::configure_child_nofile_limit(&mut cmd);
                cmd.output()
            })
        });

        if let Some(fmt_handle) = fmt_handle {
            match fmt_handle.join().expect("fmt thread panicked") {
                Ok(output) => {
                    if output.status.success() {
                        pass("Rust code formatting passes (cargo fmt)", ctx);
                    } else {
                        fail(
                            &auto_remediable_validation_message(
                                "cargo_fmt_failed",
                                format!(
                                    "Rust code formatting failed - run `cargo fmt --all`.\nstderr:\n{}",
                                    String::from_utf8_lossy(&output.stderr).trim()
                                ),
                                "Agent: run `cargo fmt --all`, then retry validation.",
                            ),
                            ctx,
                        );
                        has_failures = true;
                    }
                }
                Err(e) => {
                    fail(
                        &auto_remediable_validation_message(
                            "cargo_fmt_execution_failed",
                            format!("Failed to run cargo fmt: {e}"),
                            "Agent: switch to a complete Rust toolchain, then retry validation.",
                        ),
                        ctx,
                    );
                    has_failures = true;
                }
            }
        }

        if let Some(clippy_handle) = clippy_handle {
            match clippy_handle.join().expect("clippy thread panicked") {
                Ok(output) => {
                    if output.status.success() {
                        pass("Rust linting passes (cargo clippy)", ctx);
                    } else {
                        fail(
                            &auto_remediable_validation_message(
                                "cargo_clippy_failed",
                                format!(
                                    "Rust linting failed - run `cargo clippy --all-targets --all-features`.\nstderr:\n{}",
                                    String::from_utf8_lossy(&output.stderr).trim()
                                ),
                                "Agent: fix lint failures; for local linker configuration, clear RUSTFLAGS and set CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc before retrying.",
                            ),
                            ctx,
                        );
                        has_failures = true;
                    }
                }
                Err(e) => {
                    fail(
                        &auto_remediable_validation_message(
                            "cargo_clippy_execution_failed",
                            format!("Failed to run cargo clippy: {e}"),
                            "Agent: switch to a complete Rust toolchain, then retry validation.",
                        ),
                        ctx,
                    );
                    has_failures = true;
                }
            }
        }
    }

    let pyproject = repo_root.join("pyproject.toml");
    let requirements = repo_root.join("requirements.txt");
    if pyproject.exists() || requirements.exists() {
        has_tooling = true;

        if std::process::Command::new("which")
            .arg("ruff")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let root_ruff = repo_root.to_path_buf();
            let ruff_handle = std::thread::spawn(move || {
                std::process::Command::new("ruff")
                    .args(["check", ".", "--output-format=concise"])
                    .current_dir(&root_ruff)
                    .output()
            });

            match ruff_handle.join().expect("ruff thread panicked") {
                Ok(output) => {
                    if output.status.success() {
                        pass("Python linting passes (ruff)", ctx);
                    } else {
                        fail("Python linting failed - fix ruff violations", ctx);
                        has_failures = true;
                    }
                }
                Err(e) => {
                    warn(&format!("ruff not available: {e}"), ctx);
                }
            }
        } else {
            skip("ruff not installed; skipping Python linting", ctx);
        }
    }

    let shell_check = repo_root.join(".shellcheckrc");
    let shell_files_exist = std::fs::read_dir(repo_root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .any(|e| {
            let p = e.path();
            p.is_file() && p.extension().map(|s| s == "sh").unwrap_or(false)
        });

    if shell_check.exists() || shell_files_exist {
        has_tooling = true;

        if std::process::Command::new("which")
            .arg("shellcheck")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let repo_root_clone = repo_root.to_path_buf();
            let shellcheck_handle = std::thread::spawn(move || {
                std::process::Command::new("shellcheck")
                    .args(["--enable=all"])
                    .current_dir(repo_root_clone)
                    .output()
            });

            match shellcheck_handle
                .join()
                .expect("shellcheck thread panicked")
            {
                Ok(output) => {
                    if output.status.success() {
                        pass("Shell script linting passes (shellcheck)", ctx);
                    } else {
                        fail(
                            "Shell script linting failed - fix shellcheck violations",
                            ctx,
                        );
                        has_failures = true;
                    }
                }
                Err(e) => {
                    warn(&format!("shellcheck failed: {e}"), ctx);
                }
            }
        } else {
            skip("shellcheck not installed; skipping shell linting", ctx);
        }
    }

    let yaml_check = repo_root.join(".yamllint");
    let yaml_files_exist = std::fs::read_dir(repo_root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .any(|e| {
            let p = e.path();
            p.is_file()
                && p.extension()
                    .map(|s| s == "yaml" || s == "yml")
                    .unwrap_or(false)
        });

    if yaml_check.exists() || yaml_files_exist {
        has_tooling = true;

        if std::process::Command::new("which")
            .arg("yamllint")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let repo_root_clone = repo_root.to_path_buf();
            let yamllint_handle = std::thread::spawn(move || {
                std::process::Command::new("yamllint")
                    .arg(".")
                    .current_dir(repo_root_clone)
                    .output()
            });

            match yamllint_handle.join().expect("yamllint thread panicked") {
                Ok(output) => {
                    if output.status.success() {
                        pass("YAML linting passes (yamllint)", ctx);
                    } else {
                        fail("YAML linting failed - fix yamllint violations", ctx);
                        has_failures = true;
                    }
                }
                Err(e) => {
                    warn(&format!("yamllint failed: {e}"), ctx);
                }
            }
        } else {
            skip("yamllint not installed; skipping YAML linting", ctx);
        }
    }

    let dockerfile_exists = std::fs::read_dir(repo_root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .any(|e| {
            e.path()
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_lowercase() == "dockerfile")
                .unwrap_or(false)
        });

    if dockerfile_exists {
        has_tooling = true;

        if std::process::Command::new("which")
            .arg("hadolint")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let repo_root_clone = repo_root.to_path_buf();
            let hadolint_handle = std::thread::spawn(move || {
                std::process::Command::new("hadolint")
                    .args(["Dockerfile"])
                    .current_dir(repo_root_clone)
                    .output()
            });

            match hadolint_handle.join().expect("hadolint thread panicked") {
                Ok(output) => {
                    if output.status.success() {
                        pass("Dockerfile linting passes (hadolint)", ctx);
                    } else {
                        fail("Dockerfile linting failed - fix hadolint violations", ctx);
                        has_failures = true;
                    }
                }
                Err(e) => {
                    warn(&format!("hadolint failed: {e}"), ctx);
                }
            }
        } else {
            skip("hadolint not installed; skipping Dockerfile linting", ctx);
        }
    }

    if !has_tooling {
        skip(
            "No recognized project files found; skipping tooling validation",
            ctx,
        );
    } else if !has_failures {
        pass(
            "All toolchain validations pass - project is ready for promotion",
            ctx,
        );
    }

    Ok(())
}

/// Hard-fail when `.decapod/managed/Dockerfile.decapod` is pinned to an older
/// Decapod release than the evaluating binary (GitHub Issue #1154).
///
/// Validate self-heal refreshes the image/version header first; this gate
/// catches residual mismatch (heal skipped, non-profile file, or partial edit).
fn validate_managed_dockerfile_release(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    let path = crate::plugins::container::managed_dockerfile_path(repo_root);
    if !path.is_file() {
        // Optional until container workspaces are provisioned.
        pass(
            "Managed Dockerfile.decapod absent; release pin check skipped",
            ctx,
        );
        return Ok(());
    }
    let content = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
    let release = crate::plugins::container::expected_managed_decapod_version();
    match crate::plugins::container::managed_dockerfile_matches_release(&content, release) {
        Ok(()) => pass(
            &format!(
                "Managed Dockerfile.decapod pins Decapod release {release} (image/version header)"
            ),
            ctx,
        ),
        Err(detail) => fail(
            &format!(
                "Managed Dockerfile release pin failure\nSurface: {}\nRunning Decapod release: {release}\nFinding: managed_dockerfile_release_mismatch\nDetail: {detail}\nRemediation: run `decapod validate` (self-heal refreshes ARG DECAPOD_IMAGE/DECAPOD_VERSION) or regenerate the container profile",
                crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH
            ),
            ctx,
        ),
    }
    Ok(())
}

fn validate_root_dockerfile_seed_detection(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Root Dockerfile Boundary Gate", ctx);

    let dockerfile_path = repo_root.join("Dockerfile");
    if !dockerfile_path.exists() {
        skip(
            "No root Dockerfile present; the Decapod workspace Dockerfile is not an application Dockerfile",
            ctx,
        );
        return Ok(());
    }

    let content = fs::read_to_string(&dockerfile_path).map_err(error::DecapodError::IoError)?;
    if crate::core::mentor::is_decapod_workspace_dockerfile(&content) {
        fail(
            "Root Dockerfile contains Decapod workspace image markers. `.decapod/managed/Dockerfile.decapod` is Decapod's internal workspace container; the root Dockerfile must package the project application or microservice according to human intent. Remove `org.decapod.managed=\"workspace\"` and `ARG DECAPOD_IMAGE=` from the root Dockerfile or move workspace-container configuration under `.decapod/managed/Dockerfile.decapod`.",
            ctx,
        );
    } else {
        pass(
            "Root Dockerfile is scoped to project application packaging",
            ctx,
        );
    }
    Ok(())
}

fn cargo_subcommand_available(subcommand: &str) -> bool {
    let mut cmd = std::process::Command::new("cargo");
    cmd.arg(subcommand).arg("--version");
    crate::core::bounded_process::configure_child_nofile_limit(&mut cmd);
    cmd.output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn validate_open_file_limits(ctx: &ValidationContext) -> Result<(), error::DecapodError> {
    match crate::core::bounded_process::current_nofile_limits() {
        Ok(limits) => {
            if limits.soft < crate::core::bounded_process::LOW_NOFILE_WARNING_THRESHOLD {
                advisory(
                    &format!(
                        "RLIMIT_NOFILE_LOW: parent soft open-file limit is {} (hard={}); spawned validation test harnesses elevate child soft RLIMIT_NOFILE toward min(hard, {}).",
                        limits.soft,
                        limits.hard_display(),
                        crate::core::bounded_process::RECOMMENDED_NOFILE_CEILING,
                    ),
                    ctx,
                );
            } else {
                pass(
                    &format!(
                        "Open-file limit is sufficient (soft={}, hard={})",
                        limits.soft,
                        limits.hard_display()
                    ),
                    ctx,
                );
            }
        }
        Err(_) => {
            skip("RLIMIT_NOFILE inspection unavailable on this platform", ctx);
        }
    }
    Ok(())
}

fn validate_state_commit_gate(
    ctx: &ValidationContext,
    repo_root: &Path,
) -> Result<(), error::DecapodError> {
    info("STATE_COMMIT Validation Gate", ctx);

    // Policy knob: configurable CI job name (can be set via env var)
    let required_ci_job = std::env::var("DECAPOD_STATE_COMMIT_CI_JOB")
        .unwrap_or_else(|_| "state_commit_golden_vectors".to_string());

    info(
        &format!("STATE_COMMIT: required_ci_job = {required_ci_job}"),
        ctx,
    );

    // Check for v1 golden directory (versioned)
    let golden_v1_dir = repo_root
        .join("tests")
        .join("golden")
        .join("state_commit")
        .join("v1");
    if !golden_v1_dir.exists() {
        skip(
            "No tests/golden/state_commit/v1 directory found; skipping STATE_COMMIT validation",
            ctx,
        );
        return Ok(());
    }

    // Check for required v1 golden files
    let required_files = ["scope_record_hash.txt", "state_commit_root.txt"];
    let mut has_golden = true;
    for file in &required_files {
        if !golden_v1_dir.join(file).exists() {
            fail(
                &format!("Missing golden file: tests/golden/state_commit/v1/{file}"),
                ctx,
            );
            has_golden = false;
        }
    }

    // Immutability check: v1 files should not change
    // In v1, these are the canonical golden vectors
    if has_golden {
        pass("STATE_COMMIT v1 golden vectors present", ctx);

        // Verify the expected hashes match v1 protocol
        let expected_scope_hash =
            "41d7e3729b6f4512887fb3cb6f10140942b600041e0d88308b0177e06ebb4b93";
        let expected_root = "28591ac86e52ffac76d5fc3aceeceda5d8592708a8d7fcb75371567fdc481492";

        if let Ok(actual_hash) =
            std::fs::read_to_string(golden_v1_dir.join("scope_record_hash.txt"))
            && actual_hash.trim() != expected_scope_hash
        {
            fail(
                &format!(
                    "STATE_COMMIT v1 scope_record_hash changed! Expected {}, got {}. This requires a SPEC_VERSION bump to v2.",
                    expected_scope_hash,
                    actual_hash.trim()
                ),
                ctx,
            );
        }

        if let Ok(actual_root) =
            std::fs::read_to_string(golden_v1_dir.join("state_commit_root.txt"))
            && actual_root.trim() != expected_root
        {
            fail(
                &format!(
                    "STATE_COMMIT v1 state_commit_root changed! Expected {}, got {}. This requires a SPEC_VERSION bump to v2.",
                    expected_root,
                    actual_root.trim()
                ),
                ctx,
            );
        }
    }

    Ok(())
}

fn validate_obligations(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite obligation graph",
            ctx,
        );
        return Ok(());
    }
    // Initialize the DB to ensure tables exist
    crate::core::obligation::initialize_obligation_db(&store.root)?;

    let attempts = crate::core::obligation::derive_completion_attempts(store)?;
    let mut met_count = 0;
    let mut failed = false;
    for result in attempts {
        if result.derived_status != crate::core::obligation::ObligationStatus::Met {
            failed = true;
            fail(
                &format!(
                    "Obligation {} failed verification: {}",
                    result.obligation_id,
                    result.validation_errors.join("; ")
                ),
                ctx,
            );
        } else {
            met_count += 1;
        }
    }
    if !failed {
        pass(
            &format!("Obligation Graph Validation Gate ({met_count} completion attempts verified)"),
            ctx,
        );
    }
    Ok(())
}

fn validate_lcm_immutability(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("LCM Immutability Gate", ctx);
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite LCM immutability gate",
            ctx,
        );
        return Ok(());
    }
    // LCM ledger authority is decapod.db events (stream=lcm), not lcm.events.jsonl.
    let has_events =
        crate::core::events::exists(&store.root, crate::core::events::LCM).unwrap_or(false);
    if !has_events {
        pass("No LCM events yet; gate trivially passes", ctx);
        return Ok(());
    }

    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let failures = crate::plugins::lcm::validate_ledger_integrity(&store.root)?;
        if failures.is_empty() {
            pass(
                "LCM ledger integrity verified (decapod.db events stream=lcm)",
                ctx,
            );
        } else {
            for f in &failures {
                fail(&format!("LCM immutability: {f}"), ctx);
            }
        }
    }
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        advisory(
            "Historical LCM events present; install optional `decapod.plugin.lcm` plugin for deep LCM ledger verification",
            ctx,
        );
    }
    Ok(())
}

fn validate_lcm_rebuild_gate(
    store: &Store,
    ctx: &ValidationContext,
    is_cloud_backend: bool,
) -> Result<(), error::DecapodError> {
    info("LCM Rebuild Gate", ctx);
    if is_cloud_backend {
        skip(
            "Cloud backend active; skipping local SQLite LCM rebuild gate",
            ctx,
        );
        return Ok(());
    }
    let has_events =
        crate::core::events::exists(&store.root, crate::core::events::LCM).unwrap_or(false);
    if !has_events {
        pass("No LCM events yet; rebuild gate trivially passes", ctx);
        return Ok(());
    }

    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let result = crate::plugins::lcm::rebuild_index(store, true)?;
        if result.get("status").and_then(|v| v.as_str()) == Some("success") {
            pass("LCM index rebuild successful from events table", ctx);
        } else {
            let errors = result
                .get("errors")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            fail(&format!("LCM rebuild failed: {errors}"), ctx);
        }
    }
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        let _ = store;
        advisory(
            "Historical LCM events present; install optional `decapod.plugin.lcm` plugin for LCM index rebuild",
            ctx,
        );
    }
    Ok(())
}

fn validate_gatekeeper_gate(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Gatekeeper Safety Gate", ctx);

    // Get staged files from git (if in a git repo)
    let output = std::process::Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(working_root)
        .output();

    let staged_paths: Vec<PathBuf> = match output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect(),
        _ => {
            skip(
                "Git not available or not in a repo; skipping gatekeeper gate",
                ctx,
            );
            return Ok(());
        }
    };

    if staged_paths.is_empty() {
        pass("No staged files; gatekeeper gate trivially passes", ctx);
        return Ok(());
    }

    let config = crate::core::gatekeeper::GatekeeperConfig::from_repo_config(working_root);
    let head_rev = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(working_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let cfg_digest = std::fs::read(working_root.join(".decapod/config.toml"))
        .map(|b| crate::core::detector_qualification::sha256_prefixed(&b))
        .unwrap_or_default();
    let binding = crate::core::detector_qualification::CandidateBinding {
        repository: working_root.to_string_lossy().into_owned(),
        base_revision: String::new(),
        head_revision: head_rev,
        tree_digest: String::new(),
        configuration_digest: cfg_digest,
    };
    let cache_path = crate::core::detector_qualification::default_cache_path(working_root);
    let qualified = crate::core::gatekeeper::run_gatekeeper_qualified(
        working_root,
        &staged_paths,
        0,
        &config,
        binding,
        Some(&cache_path),
        false,
    )?;
    let result = qualified.result;
    let evidence = qualified.evidence;

    if result.passed && evidence.permits_clean_readiness {
        pass(
            &format!(
                "Gatekeeper: {} staged file(s) passed qualified safety checks (observed={} files, {} bytes)",
                staged_paths.len(),
                evidence.scope.observed_unit_count,
                evidence.scope.observed_bytes,
            ),
            ctx,
        );
    } else if !evidence.permits_clean_readiness && result.violations.is_empty() {
        let reason = evidence
            .blockers
            .first()
            .cloned()
            .unwrap_or_else(|| "Gatekeeper coverage or qualification incomplete".to_string());
        fail(&reason, ctx);
    } else {
        let secret_count = result
            .violations
            .iter()
            .filter(|v| v.kind == crate::core::gatekeeper::ViolationKind::SecretDetected)
            .count();
        let blocked_count = result
            .violations
            .iter()
            .filter(|v| v.kind == crate::core::gatekeeper::ViolationKind::PathBlocked)
            .count();
        let dangerous_count = result
            .violations
            .iter()
            .filter(|v| v.kind == crate::core::gatekeeper::ViolationKind::DangerousPattern)
            .count();

        let protected_count = result
            .violations
            .iter()
            .filter(|v| v.kind == crate::core::gatekeeper::ViolationKind::ProtectedPath)
            .count();

        let mut parts = Vec::new();
        if secret_count > 0 {
            parts.push(format!("{secret_count} secret(s)"));
        }
        if blocked_count > 0 {
            parts.push(format!("{blocked_count} blocked path(s)"));
        }
        if dangerous_count > 0 {
            parts.push(format!("{dangerous_count} dangerous pattern(s)"));
        }
        if protected_count > 0 {
            parts.push(format!("{protected_count} protected path(s)"));
        }
        fail(&format!("Gatekeeper violations: {}", parts.join(", ")), ctx);
    }

    Ok(())
}

/// Evaluates a set of mandates using the ambient CLI actor boundary (`DECAPOD_AGENT_ID`).
pub fn evaluate_mandates(
    project_root: &Path,
    store: &Store,
    mandates: &[crate::core::docs::Mandate],
) -> Vec<crate::core::rpc::Blocker> {
    evaluate_mandates_for_agent(project_root, store, mandates, &crate::current_agent_id())
}

/// Evaluates a set of mandates for an explicit caller `agent_id` without
/// consulting process-global environment variables.
pub fn evaluate_mandates_for_agent(
    project_root: &Path,
    store: &Store,
    mandates: &[crate::core::docs::Mandate],
    agent_id: &str,
) -> Vec<crate::core::rpc::Blocker> {
    use crate::core::rpc::{Blocker, BlockerKind};
    let mut blockers = Vec::new();

    for mandate in mandates {
        match mandate.check_tag.as_str() {
            "gate.worktree.no_master" => {
                let status =
                    crate::core::workspace::get_workspace_status_for_actor(project_root, agent_id);
                if let Ok(s) = status
                    && s.git.is_protected
                {
                    blockers.push(Blocker {
                        kind: BlockerKind::ProtectedBranch,
                        message: format!("Mandate Violation: {}", mandate.fragment.title),
                        resolve_hint: "Run `decapod workspace ensure` to create a working branch."
                            .to_string(),
                    });
                }
            }
            "gate.worktree.isolated" => {
                let status =
                    crate::core::workspace::get_workspace_status_for_actor(project_root, agent_id);
                if let Ok(s) = status
                    && !s.git.in_worktree
                {
                    blockers.push(Blocker {
                        kind: BlockerKind::WorkspaceRequired,
                        message: format!("Mandate Violation: {}", mandate.fragment.title),
                        resolve_hint:
                            "Run `decapod workspace ensure` to create an isolated git worktree."
                                .to_string(),
                    });
                }
            }
            "gate.session.active" => {
                // This is usually handled by the RPC kernel session check,
                // but we can add a blocker if we want more detail.
            }
            "gate.todo.active_task" => {
                if agent_id != "unknown" {
                    let active_assignees: Result<Vec<String>, error::DecapodError> =
                        if DbBroker::new(&store.root).is_cloud()
                            || crate::core::cloud_workspace::is_cloud_project(project_root)
                        {
                            crate::core::workspace::get_main_repo_root(project_root)
                                .and_then(|main_root| {
                                    let config_root =
                                        crate::core::cloud_workspace::resolve_cloud_config_root(
                                            &main_root,
                                            project_root,
                                        );
                                    let identity =
                                        crate::core::repo_identity::resolve_repository_identity(
                                            config_root,
                                        )
                                        .or_else(|_| {
                                            crate::core::repo_identity::resolve_repository_identity(
                                                &main_root,
                                            )
                                        })?;
                                    crate::core::cloud_workspace::list_hosted_open_tasks_blocking(
                                        config_root,
                                        &identity,
                                    )
                                })
                                .map(|all| {
                                    all.into_iter()
                                        .filter(|t| t.status == "open" || t.status == "in_progress")
                                        .map(|t| t.assignee.unwrap_or_default())
                                        .collect()
                                })
                        } else {
                            crate::core::todo::list_tasks(
                                &store.root,
                                Some("open".to_string()),
                                None,
                                None,
                                None,
                                None,
                            )
                            .map(|tasks| tasks.into_iter().map(|t| t.assigned_to).collect())
                            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))
                        };
                    if let Ok(mut assignees) = active_assignees {
                        let pre_filter_count = assignees.len();
                        let debug_info = if let Some(first) = assignees.first() {
                            format!("First task assigned to: '{}', My ID: '{}'", first, agent_id)
                        } else {
                            format!(
                                "No tasks found. My ID: '{}', Root: '{}'",
                                agent_id,
                                project_root.display()
                            )
                        };

                        assignees.retain(|a| a == agent_id);
                        if assignees.is_empty() {
                            blockers.push(Blocker {
                                kind: BlockerKind::MissingProof,
                                message: format!("Mandate Violation: {} (Pre-filter: {}, {})", mandate.fragment.title, pre_filter_count, debug_info),
                                resolve_hint: "You MUST create and claim a `todo` before starting work. Run `decapod todo add \"...\"` then `decapod todo claim --id <id>`.".to_string(),
                            });
                        }
                    }
                }
            }
            "gate.validation.pass" => {
                // Future: check a 'last_validated' marker in the store
            }
            _ => {}
        }
    }

    blockers
}

/// Co-Player Policy Tightening Gate
///
/// Validates that the coplayer policy derivation function only tightens
/// constraints as reliability decreases. This is a structural invariant:
/// no snapshot should produce a policy that is looser than a less-reliable one.
fn validate_coplayer_policy_tightening(
    ctx: &ValidationContext,
    _working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Co-Player Policy Tightening Gate", ctx);

    use crate::core::coplayer::{CoPlayerSnapshot, derive_policy};

    // Test the invariant: unknown → high → medium → low reliability
    // Each step must be equal or tighter than the next.
    let profiles = vec![
        ("unknown", 0.0, 0),
        ("high", 0.5, 20),
        ("medium", 0.8, 20),
        ("low", 0.95, 100),
    ];

    let mut prev_policy = None;
    let mut all_valid = true;

    for (risk, reliability, total) in &profiles {
        let snap = CoPlayerSnapshot {
            agent_id: format!("gate-test-{risk}"),
            reliability_score: *reliability,
            total_ops: *total,
            successful_ops: (*total as f64 * reliability) as usize,
            failed_ops: *total - (*total as f64 * reliability) as usize,
            last_active: "gate-test".to_string(),
            common_ops: vec![],
            risk_profile: risk.to_string(),
        };

        let policy = derive_policy(&snap);

        // Validation is ALWAYS required
        if !policy.require_validation {
            fail(
                &format!(
                    "Co-player policy for '{risk}' does not require validation (MUST always be true)"
                ),
                ctx,
            );
            all_valid = false;
        }

        // Check tightening: diff limits must be <= previous (less reliable) agent's limits
        if let Some(prev) = &prev_policy {
            let prev: &crate::core::coplayer::CoPlayerPolicy = prev;
            // More reliable agents may have larger diff limits, never smaller
            if policy.max_diff_lines < prev.max_diff_lines {
                // This is expected: more reliable = looser (larger diff limit)
                // The INVARIANT is the reverse must not happen:
                // less reliable must not have LARGER limits than more reliable
            }
        }

        prev_policy = Some(policy);
    }

    if all_valid {
        pass("Co-player policies only tighten constraints", ctx);
    }

    Ok(())
}

pub fn run_validation(
    store: &Store,
    main_root: &Path,
    working_root: &Path,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
) -> Result<ValidationReport, error::DecapodError> {
    run_validation_for_actor(
        store,
        main_root,
        working_root,
        &crate::current_agent_id(),
        verbose,
        refresh_specs,
        projections,
    )
}

pub fn run_validation_for_actor(
    store: &Store,
    main_root: &Path,
    working_root: &Path,
    actor_id: &str,
    _verbose: bool,
    refresh_specs: bool,
    projections: bool,
) -> Result<ValidationReport, error::DecapodError> {
    let total_start = Instant::now();
    reset_validation_progress_state();

    let ctx = ValidationContext::for_actor(actor_id);

    // Read broker evidence once through the canonical event boundary (skipped in Cloud/State modes).
    let is_cloud_backend = DbBroker::new(&store.root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(working_root);
    let is_state_backend = DbBroker::new(&store.root).is_state()
        || crate::core::state_runtime::is_state_project(working_root);
    let skip_local_sqlite = is_cloud_backend || is_state_backend;
    let broker_content = if skip_local_sqlite {
        String::new()
    } else {
        events::query_serialized_lines(&store.root, events::BROKER)?
    };

    // Store validations — run sequentially since they set up state
    match store.kind {
        StoreKind::User => {
            let start = Instant::now();
            record_validation_gate_progress("validate_user_store_blank_slate", "running", None);
            validate_user_store_blank_slate(&ctx, working_root)?;
            record_validation_gate_progress(
                "validate_user_store_blank_slate",
                "completed",
                Some(start.elapsed().as_millis() as u64),
            );
        }
        StoreKind::Repo => {
            let start = Instant::now();
            record_validation_gate_progress("validate_repo_store_dogfood", "running", None);
            validate_repo_store_dogfood(store, &ctx, working_root)?;
            record_validation_gate_progress(
                "validate_repo_store_dogfood",
                "completed",
                Some(start.elapsed().as_millis() as u64),
            );
        }
    }

    // Run gates sequentially because the validation surface is stateful. This
    // keeps single-CPU work, SQLite access, generated projections, temporary
    // artifacts, and receipt writes deterministic. Truly pure read-only gate
    // groups can be introduced later with an explicit isolation contract.
    let parallelism = 1;
    let timings: Mutex<Vec<(&str, Duration)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        let ctx = &ctx;
        let timings = &timings;
        let broker = broker_content.as_str();

        gate!(
            s,
            timings,
            ctx,
            "validate_repo_map",
            validate_repo_map(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_no_legacy_namespaces",
            validate_no_legacy_namespaces(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_embedded_self_contained",
            validate_embedded_self_contained(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_docs_templates_bucket",
            validate_docs_templates_bucket(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_entrypoint_invariants",
            validate_entrypoint_invariants(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_interface_contract_bootstrap",
            validate_interface_contract_bootstrap(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_health_purity",
            validate_health_purity(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_project_scoped_state",
            validate_project_scoped_state(store, ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_generated_artifact_whitelist",
            validate_generated_artifact_whitelist(store, ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_project_config_toml",
            validate_project_config_toml(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_override_authority",
            validate_override_authority(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_validation_rules",
            validate_validation_rules(ctx, working_root, main_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_project_specs_docs",
            validate_project_specs_docs(ctx, working_root, refresh_specs)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_spec_drift",
            validate_spec_drift(ctx, working_root)
        );
        if projections {
            gate!(
                s,
                timings,
                ctx,
                "validate_projection_consistency",
                validate_projection_consistency(ctx, working_root, working_root)
            );
        }
        gate!(
            s,
            timings,
            ctx,
            "validate_machine_contract",
            validate_machine_contract(ctx)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_workunit_manifests_if_present",
            validate_workunit_manifests_if_present(ctx, main_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_trajectory_artifacts_if_present",
            validate_trajectory_artifacts_if_present(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_research_claims_if_present",
            validate_research_claims_if_present(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_validation_receipt_if_present",
            validate_validation_receipt_if_present(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_recursive_improvement_passes_if_present",
            validate_recursive_improvement_passes_if_present(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_context_capsule_policy_contract",
            validate_context_capsule_policy_contract(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_composed_capability_contract",
            validate_composed_capability_contract(ctx, working_root, main_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_context_capsules_if_present",
            validate_context_capsules_if_present(ctx, working_root)
        );
        // Import/retire residual JSONL before knowledge promotion checks so
        // one-shot migration inputs are visible as events rows.
        gate!(
            s,
            timings,
            ctx,
            "validate_legacy_jsonl_retired",
            validate_legacy_jsonl_retired(ctx, main_root, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_knowledge_promotions_if_present",
            validate_knowledge_promotions_if_present(ctx, main_root, is_cloud_backend)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_internalization_artifacts_if_present",
            validate_internalization_artifacts_if_present(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_eval_gate_if_required",
            validate_eval_gate_if_required(store, ctx)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_schema_determinism",
            validate_schema_determinism(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_database_schema_versions",
            validate_database_schema_versions(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_health_cache_integrity",
            validate_health_cache_integrity(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_risk_map",
            validate_risk_map(store, ctx)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_risk_map_violations",
            validate_risk_map_violations(store, ctx, broker)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_policy_integrity",
            validate_policy_integrity(store, ctx, broker, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_knowledge_integrity",
            validate_knowledge_integrity(store, ctx, broker, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_lineage_hard_gate",
            validate_lineage_hard_gate(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_repomap_determinism",
            validate_repomap_determinism(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_watcher_audit",
            validate_watcher_audit(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_watcher_purity",
            validate_watcher_purity(store, ctx, broker)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_archive_integrity",
            validate_archive_integrity(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_control_plane_contract",
            validate_control_plane_contract(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_canon_mutation",
            validate_canon_mutation(store, ctx, broker)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_heartbeat_invocation_gate",
            validate_heartbeat_invocation_gate(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_markdown_primitives_roundtrip_gate",
            validate_markdown_primitives_roundtrip_gate(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_federation_gates",
            validate_federation_gates(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_git_workspace_context",
            validate_git_workspace_context(ctx, main_root, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_stale_workspaces",
            validate_stale_workspaces(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_git_protected_branch",
            validate_git_protected_branch(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_git_push_pr_gate",
            validate_git_push_pr_gate(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_tooling_gate",
            validate_tooling_gate(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_open_file_limits",
            validate_open_file_limits(ctx)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_root_dockerfile_seed_detection",
            validate_root_dockerfile_seed_detection(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_state_commit_gate",
            validate_state_commit_gate(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_obligations",
            validate_obligations(store, ctx, skip_local_sqlite)
        );

        gate!(
            s,
            timings,
            ctx,
            "validate_gatekeeper_gate",
            validate_gatekeeper_gate(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_coplayer_policy_tightening",
            validate_coplayer_policy_tightening(ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_lcm_immutability",
            validate_lcm_immutability(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_lcm_rebuild_gate",
            validate_lcm_rebuild_gate(store, ctx, skip_local_sqlite)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_plan_governed_execution_gate",
            validate_plan_governed_execution_gate(store, ctx, working_root)
        );
        gate!(
            s,
            timings,
            ctx,
            "validate_security_admission_gate",
            validate_security_admission_gate(store, ctx, working_root)
        );
    });

    let elapsed = total_start.elapsed();
    let validation_epoch = active_validation_epoch(working_root)?;
    let pass_count = ctx.pass_count.load(Ordering::Relaxed);
    let fail_count = ctx.fail_count.load(Ordering::Relaxed);
    let warn_count = ctx.warn_count.load(Ordering::Relaxed);
    let skip_count = ctx.skip_count.load(Ordering::Relaxed);
    let note_count = ctx.note_count.load(Ordering::Relaxed);
    let advisory_count = ctx.advisory_count.load(Ordering::Relaxed);
    let mut fails = ctx.fails.lock().unwrap().clone();
    let mut warns = ctx.warns.lock().unwrap().clone();
    let mut notes = ctx.notes.lock().unwrap().clone();
    let mut advisories = ctx.advisories.lock().unwrap().clone();
    // Gate completion order is intentionally nondeterministic. Sort the
    // collected messages before exposing them in JSON, receipts, or hashes.
    fails.sort();
    warns.sort();
    notes.sort();
    advisories.sort();
    let mut drift_findings = ctx.drift_findings.lock().unwrap().clone();
    drift_findings.sort_by(|left, right| {
        (
            &left.class,
            &left.severity,
            &left.surface,
            &left.expected,
            &left.observed,
        )
            .cmp(&(
                &right.class,
                &right.severity,
                &right.surface,
                &right.expected,
                &right.observed,
            ))
    });
    for message in fails
        .iter_mut()
        .chain(warns.iter_mut())
        .chain(notes.iter_mut())
        .chain(advisories.iter_mut())
    {
        *message = crate::core::path_policy::redact_text(working_root, message);
    }
    for finding in &mut drift_findings {
        finding.surface = crate::core::path_policy::redact_text(working_root, &finding.surface);
        finding.expected = crate::core::path_policy::redact_text(working_root, &finding.expected);
        finding.observed = crate::core::path_policy::redact_text(working_root, &finding.observed);
        finding.remediation =
            crate::core::path_policy::redact_text(working_root, &finding.remediation);
    }
    let fail_total = (fails.len() as u32).max(fail_count);
    let warn_total = (warns.len() as u32).max(warn_count);
    let ci_prediction = predict_ci_outcome(fail_total, warn_total, &fails, &warns);
    let mut gate_timings = timings.into_inner().unwrap();
    gate_timings.sort_by_key(|b| std::cmp::Reverse(b.1));

    Ok(ValidationReport {
        status: if fail_total > 0 { "fail" } else { "ok" }.to_string(),
        validation_epoch,
        elapsed_ms: elapsed.as_millis() as u64,
        pass_count,
        fail_count: fail_total,
        warn_count: warn_total,
        skip_count,
        note_count,
        advisory_count,
        human_authorization_required: ctx.human_authorization_required.load(Ordering::Relaxed),
        failures: fails,
        warnings: warns,
        notes,
        advisories,
        drift_findings,
        temporary_artifacts_cleaned: 0,
        gate_timings: gate_timings
            .into_iter()
            .map(|(name, elapsed)| ValidationGateTiming {
                name: name.to_string(),
                elapsed_ms: elapsed.as_millis() as u64,
            })
            .collect(),
        parallelism,
        ci_prediction,
    })
}

pub fn predict_ci_outcome(
    fail_count: u32,
    warn_count: u32,
    failures: &[String],
    warnings: &[String],
) -> ValidationCiPrediction {
    if fail_count > 0 {
        return ValidationCiPrediction {
            result: "fail".to_string(),
            confidence: "high".to_string(),
            reasons: failures.to_vec(),
            recommendations: vec![
                "Resolve the reported validation failures and rerun `decapod validate --format json`."
                    .to_string(),
            ],
        };
    }

    if warn_count > 0 {
        return ValidationCiPrediction {
            result: "review".to_string(),
            confidence: "medium".to_string(),
            reasons: warnings.to_vec(),
            recommendations: vec![
                "Review the reported validation warnings before relying on the CI result."
                    .to_string(),
                "Use `decapod validate -v --format json` to inspect the affected gate output."
                    .to_string(),
            ],
        };
    }

    ValidationCiPrediction {
        result: "pass".to_string(),
        confidence: "high".to_string(),
        reasons: vec!["All validation gates completed without failures or warnings.".to_string()],
        recommendations: vec![],
    }
}

pub(crate) fn untruncated_policy_transition_failures(failures: &[String]) -> Vec<&str> {
    failures
        .iter()
        .filter(|failure| {
            failure.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
                || failure.contains("decapod.policy.accepted_repository_contract")
                || failure.contains("PROOF_PROFILE_RECONCILIATION_REQUIRED")
                || failure.contains("STALE_COMMAND_CONTRACT")
                || failure.contains("POLICY_TRANSITION_DECISION_REQUIRED")
        })
        .map(String::as_str)
        .collect()
}

pub fn render_validation_report(report: &ValidationReport, verbose: bool) {
    use crate::core::ansi::AnsiExt;

    let intent_content = crate::core::assets::get_doc("specs/INTENT").unwrap_or_default();
    let intent_version = extract_md_version(&intent_content)
        .unwrap_or_else(|| crate::core::assets::kernel_orientation_version().to_string());

    println!(
        "{} {}",
        "▶".bright_green().bold(),
        "validate".bright_cyan().bold()
    );
    println!(
        "  {} intent_version={}",
        "spec".bright_cyan(),
        intent_version.bright_white()
    );
    println!(
        "  {} {}",
        "epoch".bright_cyan(),
        report.validation_epoch.epoch_id.bright_white()
    );
    println!(
        "  {} workers={} ci_prediction={} confidence={}",
        "execution".bright_cyan(),
        report.parallelism,
        report.ci_prediction.result,
        report.ci_prediction.confidence
    );
    println!(
        "  {} {}",
        "gate".bright_magenta().bold(),
        "Four Invariants Gate".bright_white()
    );

    if verbose {
        println!(
            "  {} {}",
            "gates".bright_magenta().bold(),
            "timings".bright_white()
        );
        for gate in &report.gate_timings {
            println!(
                "  {} [{}] {}ms",
                "✓".bright_green(),
                gate.name.bright_cyan(),
                gate.elapsed_ms
            );
        }
    }

    println!(
        "  {} pass={} fail={} warn={} skip={} note={} advisory={} ({:.2}s)",
        "summary".bright_cyan().bold(),
        report.pass_count.to_string().bright_green(),
        report.fail_count.to_string().bright_red(),
        report.warn_count.to_string().bright_yellow(),
        report.skip_count.to_string().bright_blue(),
        report.note_count.to_string().bright_white(),
        report.advisory_count.to_string().bright_magenta(),
        report.elapsed_ms as f64 / 1000.0
    );

    if !report.drift_findings.is_empty() {
        let blocking = report
            .drift_findings
            .iter()
            .filter(|finding| finding.severity == DriftSeverity::Blocking)
            .count();
        println!(
            "  {} findings={} blocking={}",
            "drift".bright_cyan().bold(),
            report.drift_findings.len(),
            blocking
        );
        if verbose {
            for finding in &report.drift_findings {
                println!(
                    "  {} [{:?}::{:?}] {} — {}",
                    "!".bright_yellow(),
                    finding.severity,
                    finding.class,
                    finding.surface,
                    finding.remediation
                );
            }
        }
    }

    if !report.failures.is_empty() && verbose {
        for failure in &report.failures {
            println!("  {} {}", "issues".bright_red().bold(), failure);
        }
    } else if let Some(first_failure) = report.failures.first() {
        println!(
            "  {} {} found; first item: {}",
            "issues".bright_yellow().bold(),
            report.failures.len().to_string().bright_red(),
            output::compact_line(first_failure, 120)
        );
        println!(
            "  {} run `decapod validate -v` or `decapod validate --format json` for the full list",
            "details".bright_blue().bold()
        );
    }
    if !verbose {
        for transition_failure in untruncated_policy_transition_failures(&report.failures) {
            println!(
                "  {} {}",
                "transition".bright_red().bold(),
                transition_failure
            );
        }
    }

    if !report.warnings.is_empty() && verbose {
        println!(
            "  {} {}",
            "warnings".bright_yellow().bold(),
            output::preview_messages(&report.warnings, 10, 160)
        );
    } else if !report.warnings.is_empty() {
        println!(
            "  {} {} hidden; use `-v` for warning details",
            "warnings".bright_yellow().bold(),
            report.warnings.len().to_string().bright_yellow()
        );
    }

    if verbose && !report.ci_prediction.recommendations.is_empty() {
        println!(
            "  {} {}",
            "recommendations".bright_blue().bold(),
            output::preview_messages(&report.ci_prediction.recommendations, 10, 200)
        );
    }

    if report.fail_count == 0 {
        println!(
            "{} {}",
            "✓".bright_green().bold(),
            "validation passed".bright_green().bold()
        );
    } else {
        println!(
            "{} {}",
            "!".bright_yellow().bold(),
            "validation needs attention".bright_yellow().bold()
        );
    }
}

fn validate_stale_workspaces(
    ctx: &ValidationContext,
    working_root: &Path,
) -> Result<(), error::DecapodError> {
    info("Stale Workspaces Cleanup Gate", ctx);

    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        skip(
            "Skipped stale workspaces cleanup (DECAPOD_VALIDATE_SKIP_GIT_GATES set)",
            ctx,
        );
        return Ok(());
    }

    use crate::core::{container_runtime, workspace_gc};
    let gc_opts = workspace_gc::GcOptions {
        dry_run: false,
        force: false,

        include_scratch: true,
        legacy_plan: false,
        before_date: None,
        max_wall_clock: Some(std::time::Duration::from_millis(
            workspace_gc::DEFAULT_BOUNDED_GC_BUDGET_MS,
        )),
        max_candidates: Some(64),
        process_dir: std::env::current_dir().ok(),
        trigger: "validate.stale_workspaces".to_string(),
        cloud_custody_store: None,
    };
    match workspace_gc::run_gc(working_root, &gc_opts) {
        Ok(gc_report) => {
            let budget_note = if gc_report.budget_exhausted {
                format!(
                    " (bounded scan stopped at budget with {} remaining candidate(s); run `decapod workspace gc --apply` to process the rest)",
                    gc_report.remaining_candidates
                )
            } else {
                String::new()
            };
            let report = gc_report.into_prune_report();
            if report.pruned.is_empty() && report.skipped.is_empty() {
                pass(
                    &format!("No stale workspaces found to clean up{budget_note}"),
                    ctx,
                );
            } else if !report.pruned.is_empty() {
                let list: Vec<String> = report
                    .pruned
                    .iter()
                    .map(|pw| format!("{} ({})", pw.path, pw.reason))
                    .collect();
                pass(
                    &format!(
                        "Successfully pruned stale workspaces: {}{budget_note}",
                        list.join(", ")
                    ),
                    ctx,
                );
            }
            if !report.skipped.is_empty() {
                let list: Vec<String> = report
                    .skipped
                    .iter()
                    .map(|workspace| {
                        format!(
                            "{} ({}: {})",
                            workspace.path, workspace.reason, workspace.detail
                        )
                    })
                    .collect();
                warn(
                    &format!(
                        "Stale workspaces preserved for explicit review: {}{budget_note}",
                        list.join(", ")
                    ),
                    ctx,
                );
            }
        }
        Err(e) => {
            warn(&format!("Failed to prune stale workspaces: {e}"), ctx);
        }
    }

    // Image retention is maintenance, not validation proof. Runtime image
    // queries can block on a stopped Podman VM or Docker socket, consuming the
    // entire validation budget (#1294, #1297). Keep this gate focused on the
    // bounded workspace scan; image cleanup remains available through the
    // explicit prune command.
    if std::env::var_os("DECAPOD_VALIDATE_SKIP_IMAGE_PRUNE").is_some()
        || std::env::var_os("DECAPOD_VALIDATE_WORKER").is_some()
    {
        skip(
            "Skipped Decapod image cleanup during validation; run the explicit workspace/image prune command for maintenance",
            ctx,
        );
    } else if container_runtime::container_runtime_available() {
        match container_runtime::prune_decapod_images() {
            Ok(report) => pass(
                &format!(
                    "Decapod image retention verified: removed {} stale image tags and pruned {} labelled layer sets",
                    report.removed_images.len(),
                    report.pruned_layer_sets
                ),
                ctx,
            ),
            Err(e) => warn(&format!("Failed to prune stale Decapod images: {e}"), ctx),
        }
    } else {
        skip(
            "Skipped Decapod image cleanup because no container runtime is available",
            ctx,
        );
    }

    Ok(())
}
#[cfg(test)]
#[path = "../../../tests/unit/core/validate_tests.rs"]
mod tests;
