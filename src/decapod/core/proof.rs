use crate::ProofCommandCli;
use crate::core::error::StorageFailureKind;
use crate::core::events;
use crate::core::external_action::{self, ExternalCapability};
use crate::core::store::Store;
use crate::error::DecapodError;
use crate::plugins::health;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// Canonical live authority for project proof commands (repository-relative).
pub const PROOF_CONFIG_AUTHORITY: &str = ".decapod/config.toml";
/// Obsolete dual registry path (repository-relative). Present only for fail-closed
/// dual-authority detection and a transitional read when config has no commands.
pub const LEGACY_PROOF_REGISTRY: &str = ".decapod/proofs.toml";

/// A proof definition from project proof configuration.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProofDef {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

/// Project-level proof declarations stored in `.decapod/config.toml`.
///
/// This is the sole live authority for project proof commands. Guided init
/// writes here; runtime resolution, validate, and provenance must agree.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ProjectProofConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_path: Option<crate::core::trajectory::path::Policy>,
    /// Bounded explicit roots/relations; authoritative only after independent
    /// acceptance on the canonical target. Candidate review is not acceptance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_work: Option<crate::core::intent_reconcile::selected::SelectedWork>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_attested: Option<crate::core::validation_runtime::CiAttestedPolicy>,
    /// Select Buildkite temporary-snapshot validation instead of native Decapod
    /// execution. Native and Buildkite backends preserve required real coverage;
    /// ordinary GitHub Actions PR runs are independent of this validation flow.
    #[serde(default)]
    pub validation_buildkite_preflights: bool,
    /// Collect measured GitHub Actions source-CI proof under accepted target policy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub validation_github_actions_preflights: bool,
    /// Explicitly reviewed complete-suite declaration; init never approves its digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_profile: Option<crate::core::readiness_profile::ProfileDeclaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_contract: Option<crate::core::repository_profile::RepositoryContract>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rust_workers: Option<crate::core::validation_runtime::rust_worker::Configuration>,
    /// Explicit forge-agnostic validation and proof carrier declaration (#2272).
    /// Authoritative only when identically accepted on the target base commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<crate::core::proof_carrier::ProofCarrierConfig>,
    /// Explicit repository opt-in allowing GitHub PR submission without passing
    /// local validation first. Defaults to false (fail-closed) and cannot be
    /// self-authorized by a candidate branch beyond accepted base policy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_validation: bool,
    /// Accepted-base-pinned 64-char lowercase hex Ed25519 owner public keys
    /// authorized to sign Layer B `[[proof.contract_transitions]]` records (#2818).
    /// Trust roots are loaded strictly from the accepted base commit; candidate
    /// branches can never self-authorize new owner keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contract_transition_owner_keys: Vec<String>,
    /// Auditable, exact-revision-bound Layer B contract transitions
    /// (`decapod.contract-transition.v1`, #2818) authorizing retirement of a
    /// specific accepted-base verifier path when replaced by a Pass-2-covered
    /// candidate verifier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contract_transitions: Vec<crate::core::repository_profile::ProofContractTransition>,
    #[serde(default)]
    pub commands: Vec<ProofDef>,
}

impl ProjectProofConfig {
    pub(crate) fn uses_remote_preflight(&self) -> bool {
        self.validation_buildkite_preflights || self.validation_github_actions_preflights
    }
}

/// Resolved proof commands bound to an explicit repository-local authority.
#[derive(Debug, Clone)]
pub struct ResolvedProofConfig {
    pub config: ProofConfig,
    /// Repository-relative path of the selected authority
    /// (`.decapod/config.toml` or transitional `.decapod/proofs.toml`).
    pub authority: String,
}

/// Durable evidence recording state for an executed proof check, kept distinct
/// from the check's execution verdict (`passed`) (#2196).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofEvidenceStatus {
    /// Both canonical verification journal and authoritative health evidence
    /// (`proof_events` + `assurance` attribution) were durably persisted and read back.
    Recorded,
    /// Proof execution completed, but authoritative durable evidence persistence failed.
    Unrecorded,
    /// A remote/Cloud evidence persistence call ended with an ambiguous post-send outcome.
    OutcomeUnknown,
}

/// Typed classification for evidence-persistence failures (#2196).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofPersistenceFailureKind {
    StorageLockOrContention,
    StorageIo,
    StorageConstraintOrTrigger,
    InvalidClaimOrPayload,
    ClaimConflict,
    ObservationConflict,
    ScopeOrPolicyDenied,
    CloudBackendUnavailable,
    CloudOutcomeUnknown,
    Unknown,
}

/// Result of running a single proof
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofResult {
    pub name: String,
    pub command: String,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub passed: bool,
    pub output: String,
    pub required: bool,
    pub operation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_event_id: Option<String>,
    pub evidence_status: ProofEvidenceStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistence_failure_kind: Option<ProofPersistenceFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistence_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_sha: Option<String>,
    pub proof_definition_digest: String,
}

/// Event logged for each proof run
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofEvent {
    pub event_type: String,
    pub ts: String,
    pub event_id: String,
    pub operation_id: String,
    pub run_id: String,
    pub proof_name: String,
    pub claim_id: String,
    pub command: String,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub passed: bool,
    pub required: bool,
    pub authority: String,
    pub proof_definition_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_sha: Option<String>,
    pub store: String,
    pub root: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_conditions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<Vec<String>>,
}

/// Summary of a proof run
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofRunSummary {
    pub run_id: String,
    pub ts: String,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub unrecorded: usize,
    pub evidence_complete: bool,
    pub all_passed: bool,
    pub results: Vec<ProofResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_conditions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofReconcileItemStatus {
    Reconciled,
    AlreadyRecorded,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofReconcileItem {
    pub operation_id: String,
    pub claim_id: String,
    pub proof_name: String,
    pub execution_passed: bool,
    pub ts: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_definition_digest: Option<String>,
    pub status: ProofReconcileItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<ProofPersistenceFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofReconcileReport {
    pub schema: String,
    pub total: usize,
    pub reconciled: usize,
    pub already_recorded: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub items: Vec<ProofReconcileItem>,
}

/// Deterministic SHA-256 digest of a proof command definition and its authority.
pub fn compute_proof_definition_digest(proof_def: &ProofDef, authority: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"decapod.proof-definition.v1\0");
    let frame = |h: &mut Sha256, value: &str| {
        h.update((value.len() as u64).to_be_bytes());
        h.update(value.as_bytes());
    };
    frame(&mut h, authority);
    frame(&mut h, &proof_def.name);
    frame(&mut h, &proof_def.command);
    h.update((proof_def.args.len() as u64).to_be_bytes());
    for arg in &proof_def.args {
        frame(&mut h, arg);
    }
    h.update([u8::from(proof_def.required)]);
    let sum = h.finalize();
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in sum {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn resolve_candidate_head_sha(project_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if sha.is_empty() { None } else { Some(sha) }
}

pub fn classify_persistence_error(err: &DecapodError) -> ProofPersistenceFailureKind {
    match err {
        DecapodError::PolicyDenied(_) => ProofPersistenceFailureKind::ScopeOrPolicyDenied,
        DecapodError::NotImplemented(msg) if msg.contains("CLOUD_BACKEND_UNAVAILABLE") => {
            ProofPersistenceFailureKind::CloudBackendUnavailable
        }
        DecapodError::ValidationError(msg) => {
            if msg.contains("PROOF_CLAIM_CONFLICT") {
                ProofPersistenceFailureKind::ClaimConflict
            } else if msg.contains("PROOF_OBSERVATION_CONFLICT") {
                ProofPersistenceFailureKind::ObservationConflict
            } else if msg.contains("CLOUD_OUTCOME_UNKNOWN")
                || msg.to_ascii_lowercase().contains("outcome_unknown")
            {
                ProofPersistenceFailureKind::CloudOutcomeUnknown
            } else if msg.contains("CLOUD_ENTITLEMENT_DENIED")
                || msg.contains("POLICY_DENIED")
                || msg.contains("SCOPE_DENIED")
            {
                ProofPersistenceFailureKind::ScopeOrPolicyDenied
            } else if msg.contains("PROOF_CLAIM_INVALID")
                || msg.contains("PROOF_OBSERVATION_INVALID")
                || msg.contains("STORAGE_CONTRACT")
                || msg.contains("HEALTH_ACTOR_REQUIRED")
            {
                ProofPersistenceFailureKind::InvalidClaimOrPayload
            } else {
                match err.storage_failure_kind() {
                    StorageFailureKind::Contention => {
                        ProofPersistenceFailureKind::StorageLockOrContention
                    }
                    StorageFailureKind::Io | StorageFailureKind::Capability => {
                        ProofPersistenceFailureKind::StorageIo
                    }
                    StorageFailureKind::Constraint => {
                        ProofPersistenceFailureKind::StorageConstraintOrTrigger
                    }
                    StorageFailureKind::Value => ProofPersistenceFailureKind::InvalidClaimOrPayload,
                    _ => ProofPersistenceFailureKind::Unknown,
                }
            }
        }
        DecapodError::IoError(_) => ProofPersistenceFailureKind::StorageIo,
        _ => match err.storage_failure_kind() {
            StorageFailureKind::Contention => ProofPersistenceFailureKind::StorageLockOrContention,
            StorageFailureKind::Io | StorageFailureKind::Capability => {
                ProofPersistenceFailureKind::StorageIo
            }
            StorageFailureKind::Constraint => {
                ProofPersistenceFailureKind::StorageConstraintOrTrigger
            }
            StorageFailureKind::Value => ProofPersistenceFailureKind::InvalidClaimOrPayload,
            _ => {
                let lower = err.to_string().to_ascii_lowercase();
                if lower.contains("readonly")
                    || lower.contains("read-only")
                    || lower.contains("permission denied")
                    || lower.contains("disk i/o")
                {
                    ProofPersistenceFailureKind::StorageIo
                } else if lower.contains("abort")
                    || lower.contains("trigger")
                    || lower.contains("constraint")
                {
                    ProofPersistenceFailureKind::StorageConstraintOrTrigger
                } else {
                    ProofPersistenceFailureKind::Unknown
                }
            }
        },
    }
}

fn proof_command_surface(proof_def: &ProofDef) -> String {
    if proof_def.args.is_empty() {
        proof_def.command.clone()
    } else {
        format!("{} {}", proof_def.command, proof_def.args.join(" "))
    }
}

/// Result of running a single proof
fn run_single_proof(
    proof_def: &ProofDef,
    working_dir: &Path,
    store_root: &Path,
    operation_id: String,
    candidate_sha: Option<String>,
    proof_definition_digest: String,
) -> Result<ProofResult, DecapodError> {
    let start_time = Instant::now();

    let args: Vec<&str> = proof_def.args.iter().map(|s| s.as_str()).collect();
    let output = external_action::execute(
        store_root,
        ExternalCapability::ProofExec,
        &format!("proof.{}", proof_def.name),
        &proof_def.command,
        &args,
        working_dir,
    )?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let exit_code = output.status.code().unwrap_or(-1);

    let duration_ms = start_time.elapsed().as_millis();
    let passed = exit_code == 0;

    // Truncate very long output
    let output_truncated: String = stdout.chars().take(1000).collect();

    Ok(ProofResult {
        name: proof_def.name.clone(),
        command: proof_def.command.clone(),
        exit_code,
        duration_ms: duration_ms.try_into().unwrap(),
        passed,
        output: format!("{output_truncated}\n{stderr}"),
        required: proof_def.required,
        operation_id,
        journal_event_id: None,
        health_event_id: None,
        evidence_status: ProofEvidenceStatus::Unrecorded,
        persistence_failure_kind: None,
        persistence_error: None,
        candidate_sha,
        proof_definition_digest,
    })
}

/// Resolve the project root from a path that may be:
/// - the project root (contains `.decapod/`)
/// - the store root (`<project>/.decapod/data`)
/// - the `.decapod` directory itself
///
/// Resolution stays under the project governance root and does not load proof
/// config from outside the repository.
pub fn resolve_project_root(path: &Path) -> Result<PathBuf, DecapodError> {
    let path = if path.exists() {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    // Store root: .../.decapod/data
    if path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name == "data")
        && let Some(decapod_dir) = path.parent()
        && decapod_dir
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name == ".decapod")
        && let Some(project_root) = decapod_dir.parent()
    {
        return Ok(project_root.to_path_buf());
    }

    // .decapod directory itself
    if path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name == ".decapod")
        && let Some(project_root) = path.parent()
    {
        return Ok(project_root.to_path_buf());
    }

    // Project root containing .decapod/
    if path.join(".decapod").is_dir() || path.join(".decapod").is_file() {
        return Ok(path);
    }

    // Parent is .decapod (e.g. a file under .decapod/)
    if let Some(parent) = path.parent()
        && parent
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name == ".decapod")
        && let Some(project_root) = parent.parent()
    {
        return Ok(project_root.to_path_buf());
    }

    Err(DecapodError::ValidationError(format!(
        "PROOF_PROJECT_ROOT_UNRESOLVED: cannot resolve project root from '{}' for proof config (expected project root, .decapod/, or .decapod/data)",
        path.display()
    )))
}

fn read_legacy_proof_registry(legacy_path: &Path) -> Result<Option<ProofConfig>, DecapodError> {
    if !legacy_path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(legacy_path).map_err(DecapodError::IoError)?;
    let config: ProofConfig = toml::from_str(&content).map_err(|e| {
        DecapodError::ValidationError(format!("invalid {}: {e}", LEGACY_PROOF_REGISTRY))
    })?;
    if config.proof.is_empty() {
        return Ok(None);
    }
    for proof in &config.proof {
        if proof.name.trim().is_empty() || proof.command.trim().is_empty() {
            return Err(DecapodError::ValidationError(format!(
                "invalid {}: proof entries must have non-empty name and command",
                LEGACY_PROOF_REGISTRY
            )));
        }
    }
    Ok(Some(config))
}

fn read_config_toml_proof_commands(
    config_path: &Path,
) -> Result<Option<Vec<ProofDef>>, DecapodError> {
    if !config_path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(config_path).map_err(DecapodError::IoError)?;
    let project: crate::cli::DecapodProjectConfig = toml::from_str(&content)
        .map_err(|e| DecapodError::ValidationError(format!("Invalid project config: {e}")))?;
    if project.proof.commands.is_empty() {
        return Ok(None);
    }
    for proof in &project.proof.commands {
        if proof.name.trim().is_empty() || proof.command.trim().is_empty() {
            return Err(DecapodError::ValidationError(format!(
                "invalid {}: proof.commands entries must have non-empty name and command",
                PROOF_CONFIG_AUTHORITY
            )));
        }
    }
    Ok(Some(project.proof.commands))
}

/// Resolve project proof commands from a single repository-local authority.
///
/// Accepts project root, store root (`.decapod/data`), or the `.decapod` directory.
///
/// Authority rules:
/// 1. Non-empty `[proof].commands` in `.decapod/config.toml` is the live authority.
/// 2. If both `config.toml` and a non-empty `.decapod/proofs.toml` are present → fail closed.
/// 3. If only the legacy registry has commands → transitional read with explicit provenance
///    (migrate into `config.toml` and remove the legacy file).
/// 4. Neither present → empty command set (not an error).
pub fn resolve_proof_config(path: &Path) -> Result<ResolvedProofConfig, DecapodError> {
    let project_root = resolve_project_root(path)?;
    let config_path = project_root.join(".decapod").join("config.toml");
    let legacy_path = project_root.join(".decapod").join("proofs.toml");

    let config_commands = read_config_toml_proof_commands(&config_path)?;
    let legacy_config = read_legacy_proof_registry(&legacy_path)?;

    match (config_commands, legacy_config) {
        (Some(_), Some(_)) => Err(DecapodError::ValidationError(format!(
            "PROOF_DUAL_AUTHORITY: both {PROOF_CONFIG_AUTHORITY} and {LEGACY_PROOF_REGISTRY} declare project proof commands. \
Keep a single authority: move commands into {PROOF_CONFIG_AUTHORITY} [proof].commands and remove {LEGACY_PROOF_REGISTRY}."
        ))),
        (Some(commands), None) => Ok(ResolvedProofConfig {
            config: ProofConfig { proof: commands },
            authority: PROOF_CONFIG_AUTHORITY.to_string(),
        }),
        (None, Some(legacy)) => Ok(ResolvedProofConfig {
            config: legacy,
            authority: LEGACY_PROOF_REGISTRY.to_string(),
        }),
        (None, None) => Ok(ResolvedProofConfig {
            config: ProofConfig::default(),
            authority: PROOF_CONFIG_AUTHORITY.to_string(),
        }),
    }
}

/// Load proof config (commands only). Prefer [`resolve_proof_config`] when provenance is needed.
///
/// Accepts either the project root or the store root (`.decapod/data`).
pub fn load_proof_config(path: &Path) -> Result<ProofConfig, DecapodError> {
    Ok(resolve_proof_config(path)?.config)
}

/// Run all configured proofs, keeping execution results and durable evidence
/// persistence explicitly distinct (#2196).
pub fn run_proofs(
    store: &Store,
    path: &Path,
    actor: &str,
) -> Result<ProofRunSummary, DecapodError> {
    let project_root = resolve_project_root(path)?;
    if crate::core::broker::DbBroker::new(&store.root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(&project_root)
    {
        return Err(DecapodError::NotImplemented(
            "CLOUD_BACKEND_UNAVAILABLE: local proof execution and health evidence persistence are unsupported under backend = \"cloud\" without SQLite fallback; use hosted Cloud proof capture and read-only get_operation reconciliation"
                .into(),
        ));
    }
    let resolved = resolve_proof_config(path)?;
    if resolved.config.proof.is_empty() {
        return Err(DecapodError::ValidationError(
            "PROOF_PLAN_EMPTY: no proof commands are configured; reconcile the repository's required build/test/CI contract before requesting proof success".into(),
        ));
    }
    let has_required = resolved.config.proof.iter().any(|proof| proof.required);
    let run_id = crate::core::ulid::new_ulid();
    let ts = format!(
        "{}Z",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );
    let candidate_sha = resolve_candidate_head_sha(&project_root);

    // Initialize health database and sync proof claims strictly (never ignore
    // conflicts, invalid claims, policy denials, or storage/IO errors).
    health::initialize_health_db(&store.root)?;
    sync_proof_claims_to_health(store, actor, &resolved)?;

    let mut results = Vec::new();
    let mut passed = 0;
    let mut failed = 0;
    let mut unrecorded = 0;

    for proof_def in &resolved.config.proof {
        let operation_id = crate::core::ulid::new_ulid();
        let proof_definition_digest =
            compute_proof_definition_digest(proof_def, &resolved.authority);
        let claim_id = format!("proof.{}", proof_def.name);
        let command_surface = proof_command_surface(proof_def);

        // Execute against the project root, not the store root.
        let _active_proof_guard = crate::core::validate::ActiveValidationCommandGuard::enter(
            format!("proof:{}", proof_def.name),
        );
        let mut result = run_single_proof(
            proof_def,
            &project_root,
            &store.root,
            operation_id.clone(),
            candidate_sha.clone(),
            proof_definition_digest.clone(),
        )?;

        let event = ProofEvent {
            event_type: "proof.executed".to_string(),
            ts: ts.clone(),
            event_id: operation_id.clone(),
            operation_id: operation_id.clone(),
            run_id: run_id.clone(),
            proof_name: proof_def.name.clone(),
            claim_id: claim_id.clone(),
            command: command_surface.clone(),
            exit_code: result.exit_code,
            duration_ms: result.duration_ms,
            passed: result.passed,
            required: proof_def.required,
            authority: resolved.authority.clone(),
            proof_definition_digest: proof_definition_digest.clone(),
            candidate_sha: candidate_sha.clone(),
            store: format!("{:?}", store.kind),
            root: store.root.to_string_lossy().to_string(),
            actor: actor.to_string(),
            stop_conditions: None,
            proof_requirements: None,
        };

        // Step 1: Persist execution observation to canonical verification journal.
        match append_proof_event(store, &event) {
            Ok(()) => {
                result.journal_event_id = Some(operation_id.clone());
                // Step 2: Persist authoritative health observation + actor attribution
                // atomically with stable operation_id and independent readback (#2193, #2196).
                let health_result = if result.passed { "pass" } else { "fail" };
                let obs_input = health::ObservedProofRecordInput {
                    operation_id: &operation_id,
                    actor_id: actor,
                    claim_id: &claim_id,
                    ts: &ts,
                    surface: &command_surface,
                    result: health_result,
                    sla_seconds: 86400, // 24 hour SLA for proofs
                    provenance: "observed_execution",
                    scope: None,
                    task_id: None,
                    commit_sha: candidate_sha.as_deref(),
                    proof_definition_digest: Some(&proof_definition_digest),
                    authority: Some(&resolved.authority),
                };
                match health::record_observed_proof_with_operation_id(store, &obs_input) {
                    Ok(_) => {
                        result.health_event_id = Some(operation_id.clone());
                        result.evidence_status = ProofEvidenceStatus::Recorded;
                    }
                    Err(err) => {
                        let kind = classify_persistence_error(&err);
                        result.evidence_status =
                            if kind == ProofPersistenceFailureKind::CloudOutcomeUnknown {
                                ProofEvidenceStatus::OutcomeUnknown
                            } else {
                                ProofEvidenceStatus::Unrecorded
                            };
                        result.persistence_failure_kind = Some(kind);
                        result.persistence_error = Some(err.to_string());
                        unrecorded += 1;
                    }
                }
            }
            Err(err) => {
                let kind = classify_persistence_error(&err);
                result.evidence_status = if kind == ProofPersistenceFailureKind::CloudOutcomeUnknown
                {
                    ProofEvidenceStatus::OutcomeUnknown
                } else {
                    ProofEvidenceStatus::Unrecorded
                };
                result.persistence_failure_kind = Some(kind);
                result.persistence_error = Some(err.to_string());
                unrecorded += 1;
            }
        }

        if result.passed {
            passed += 1;
        } else if result.required {
            failed += 1;
        }

        results.push(result);
    }

    let evidence_complete = unrecorded == 0;

    Ok(ProofRunSummary {
        run_id,
        ts,
        total: results.len(),
        passed,
        failed,
        skipped: 0,
        unrecorded,
        evidence_complete,
        all_passed: has_required && failed == 0 && evidence_complete,
        results,
        stop_conditions: None,
        proof_requirements: None,
    })
}

/// Durably reconcile executed proof observations from the canonical Local
/// `verification` journal into authoritative `proof_events` + `assurance`
/// attribution using the original stable `operation_id`, timestamp, actor,
/// candidate commit, and proof definition digest — without rerunning any proof
/// command or manufacturing new event IDs (#2196).
pub fn reconcile_proof_observations(
    store: &Store,
    path: &Path,
    actor: &str,
    operation_id_filter: Option<&str>,
) -> Result<ProofReconcileReport, DecapodError> {
    let project_root = resolve_project_root(path)?;
    if crate::core::broker::DbBroker::new(&store.root).is_cloud()
        || crate::core::cloud_workspace::is_cloud_project(&project_root)
    {
        return Err(DecapodError::NotImplemented(
            "CLOUD_BACKEND_UNAVAILABLE: local proof observation reconciliation is unsupported under backend = \"cloud\" without SQLite fallback; reconcile Cloud operations via read-only get_operation"
                .into(),
        ));
    }
    health::initialize_health_db(&store.root)?;

    let mut journal_events = events::query(&store.root, events::VERIFICATION, usize::MAX)?;
    journal_events.sort_by(|a, b| a.seq.cmp(&b.seq).then_with(|| a.event_id.cmp(&b.event_id)));

    let matching: Vec<_> = journal_events
        .into_iter()
        .filter(|ev| ev.event_type == "proof.executed")
        .filter(|ev| match operation_id_filter {
            Some(filter) => {
                ev.event_id == filter
                    || ev
                        .payload
                        .get("operation_id")
                        .and_then(serde_json::Value::as_str)
                        == Some(filter)
            }
            None => true,
        })
        .collect();

    if let Some(filter) = operation_id_filter
        && matching.is_empty()
    {
        return Err(DecapodError::NotFound(format!(
            "PROOF_OPERATION_NOT_FOUND: no executed proof observation '{filter}' found in canonical verification journal"
        )));
    }

    let mut items = Vec::with_capacity(matching.len());
    let mut reconciled = 0usize;
    let mut already_recorded = 0usize;
    let mut conflicts = 0usize;
    let mut failed = 0usize;

    for ev in matching {
        let p = &ev.payload;
        let op_id = p
            .get("operation_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&ev.event_id)
            .to_string();
        let proof_name = p
            .get("proof_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let claim_id = p
            .get("claim_id")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("proof.{proof_name}"));
        let command = p
            .get("command")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let passed = p
            .get("passed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let required = p
            .get("required")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let authority = p
            .get("authority")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(PROOF_CONFIG_AUTHORITY)
            .to_string();
        let candidate_sha = p
            .get("candidate_sha")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let proof_definition_digest = p
            .get("proof_definition_digest")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        let orig_actor = if !ev.actor.trim().is_empty() {
            ev.actor.clone()
        } else {
            actor.to_string()
        };
        let kind = if required { "REQUIRED" } else { "OPTIONAL" };

        if let Err(err) =
            health::ensure_claim(store, &orig_actor, &claim_id, &proof_name, kind, &authority)
        {
            let fkind = classify_persistence_error(&err);
            let status = if matches!(
                fkind,
                ProofPersistenceFailureKind::ClaimConflict
                    | ProofPersistenceFailureKind::ObservationConflict
            ) {
                conflicts += 1;
                ProofReconcileItemStatus::Conflict
            } else {
                failed += 1;
                ProofReconcileItemStatus::Failed
            };
            items.push(ProofReconcileItem {
                operation_id: op_id,
                claim_id,
                proof_name,
                execution_passed: passed,
                ts: ev.ts,
                actor: orig_actor,
                candidate_sha,
                proof_definition_digest,
                status,
                failure_kind: Some(fkind),
                error: Some(err.to_string()),
            });
            continue;
        }

        let obs_input = health::ObservedProofRecordInput {
            operation_id: &op_id,
            actor_id: &orig_actor,
            claim_id: &claim_id,
            ts: &ev.ts,
            surface: &command,
            result: if passed { "pass" } else { "fail" },
            sla_seconds: 86400,
            provenance: "observed_execution",
            scope: None,
            task_id: None,
            commit_sha: candidate_sha.as_deref(),
            proof_definition_digest: proof_definition_digest.as_deref(),
            authority: Some(&authority),
        };
        match health::record_observed_proof_with_operation_id(store, &obs_input) {
            Ok(health::ProofObservationWriteOutcome::Recorded) => {
                reconciled += 1;
                items.push(ProofReconcileItem {
                    operation_id: op_id,
                    claim_id,
                    proof_name,
                    execution_passed: passed,
                    ts: ev.ts,
                    actor: orig_actor,
                    candidate_sha,
                    proof_definition_digest,
                    status: ProofReconcileItemStatus::Reconciled,
                    failure_kind: None,
                    error: None,
                });
            }
            Ok(health::ProofObservationWriteOutcome::AlreadyRecordedIdempotent) => {
                already_recorded += 1;
                items.push(ProofReconcileItem {
                    operation_id: op_id,
                    claim_id,
                    proof_name,
                    execution_passed: passed,
                    ts: ev.ts,
                    actor: orig_actor,
                    candidate_sha,
                    proof_definition_digest,
                    status: ProofReconcileItemStatus::AlreadyRecorded,
                    failure_kind: None,
                    error: None,
                });
            }
            Err(err) => {
                let fkind = classify_persistence_error(&err);
                let status = if matches!(
                    fkind,
                    ProofPersistenceFailureKind::ClaimConflict
                        | ProofPersistenceFailureKind::ObservationConflict
                ) {
                    conflicts += 1;
                    ProofReconcileItemStatus::Conflict
                } else {
                    failed += 1;
                    ProofReconcileItemStatus::Failed
                };
                items.push(ProofReconcileItem {
                    operation_id: op_id,
                    claim_id,
                    proof_name,
                    execution_passed: passed,
                    ts: ev.ts,
                    actor: orig_actor,
                    candidate_sha,
                    proof_definition_digest,
                    status,
                    failure_kind: Some(fkind),
                    error: Some(err.to_string()),
                });
            }
        }
    }

    Ok(ProofReconcileReport {
        schema: "decapod.proof.reconcile.v1".to_string(),
        total: items.len(),
        reconciled,
        already_recorded,
        conflicts,
        failed,
        items,
    })
}

/// Sync proof definitions to health claims with accurate authority provenance,
/// allowing only exact idempotent duplicates and surfacing conflicts, invalid
/// claims, policy denials, and storage failures (#2196).
fn sync_proof_claims_to_health(
    store: &Store,
    actor: &str,
    resolved: &ResolvedProofConfig,
) -> Result<(), DecapodError> {
    for proof_def in &resolved.config.proof {
        let claim_id = format!("proof.{}", proof_def.name);
        let subject = proof_def.name.clone();
        let kind = if proof_def.required {
            "REQUIRED"
        } else {
            "OPTIONAL"
        };
        let provenance = resolved.authority.clone();

        health::ensure_claim(store, actor, &claim_id, &subject, kind, &provenance)?;
    }
    Ok(())
}

/// Append proof event to canonical verification journal.
fn append_proof_event(store: &Store, event: &ProofEvent) -> Result<(), DecapodError> {
    if crate::core::broker::DbBroker::new(&store.root).is_cloud() {
        return Err(DecapodError::NotImplemented(
            "CLOUD_BACKEND_UNAVAILABLE: local verification journal append is unsupported under backend = \"cloud\" without SQLite fallback"
                .into(),
        ));
    }
    events::append(
        &store.root,
        events::VERIFICATION,
        &serde_json::to_value(event).map_err(|e| DecapodError::ValidationError(e.to_string()))?,
    )?;
    Ok(())
}

/// Runtime proof command set (source-agnostic after resolution).
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProofConfig {
    #[serde(default)]
    pub proof: Vec<ProofDef>,
}

/// Run proof CLI command
pub fn execute_proof_cli(cli: &ProofCommandCli, store_root: &Path) -> Result<(), DecapodError> {
    let actor = std::env::var("DECAPOD_AGENT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "cli".to_string());
    let store = Store {
        kind: super::store::StoreKind::Repo,
        root: store_root.to_path_buf(),
    };
    match &cli.command {
        crate::ProofSubCommand::Run => {
            let result = run_proofs(&store, store_root, &actor)?;
            if !result.evidence_complete {
                let unrecorded_items: Vec<String> = result
                    .results
                    .iter()
                    .filter(|r| r.evidence_status != ProofEvidenceStatus::Recorded)
                    .map(|r| {
                        let verdict = if r.passed { "pass" } else { "fail" };
                        let journal = r.journal_event_id.as_deref().unwrap_or("none");
                        let detail = r
                            .persistence_error
                            .as_deref()
                            .unwrap_or("unknown persistence failure");
                        format!(
                            "proof='{}' execution_verdict={verdict} exit_code={} operation_id={} journal_event_id={journal} evidence_status={:?} error={detail}",
                            r.name, r.exit_code, r.operation_id, r.evidence_status
                        )
                    })
                    .collect();
                if let Ok(json_report) = serde_json::to_string_pretty(&result) {
                    eprintln!("{json_report}");
                }
                return Err(DecapodError::ValidationError(format!(
                    "PROOF_OBSERVATION_UNRECORDED: {} executed proof observation(s) were not durably recorded in authoritative health evidence ({}). Reconcile persisted journal observations via `decapod govern proof reconcile` after resolving the storage/policy failure; do not treat persistence failure as an executed test failure or a verified pass.",
                    result.unrecorded,
                    unrecorded_items.join("; ")
                )));
            }
            if result.all_passed {
                println!("✅ All required proofs passed for Epoch 1!");
            } else {
                for proof_result in &result.results {
                    if !proof_result.passed {
                        eprintln!(
                            "❌ Proof '{}' failed with exit code {}: {}",
                            proof_result.name, proof_result.exit_code, proof_result.output
                        );
                    }
                }
                return Err(DecapodError::ValidationError(
                    "Required proof plan is incomplete or failed".to_string(),
                ));
            }
            Ok(())
        }
        crate::ProofSubCommand::Test { name } => {
            println!("Running specific proof: {name}");
            // TODO: Implement single proof test
            Err(DecapodError::NotImplemented(
                "Individual proof testing not yet implemented".to_string(),
            ))
        }
        crate::ProofSubCommand::List => {
            let resolved = resolve_proof_config(store_root)?;
            println!("Available proofs (authority: {}):", resolved.authority);
            for (i, proof_def) in resolved.config.proof.iter().enumerate() {
                println!(
                    "  {}. {} - {} (required: {})",
                    i + 1,
                    proof_def.name,
                    proof_def.description,
                    proof_def.required
                );
                println!("     Command: {}", proof_def.command);
            }
            Ok(())
        }
        crate::ProofSubCommand::Reconcile { operation_id } => {
            let report =
                reconcile_proof_observations(&store, store_root, &actor, operation_id.as_deref())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?
            );
            if report.conflicts > 0 {
                return Err(DecapodError::ValidationError(format!(
                    "PROOF_OBSERVATION_CONFLICT: {} executed proof observation(s) conflicted with existing canonical evidence",
                    report.conflicts
                )));
            }
            if report.failed > 0 {
                return Err(DecapodError::ValidationError(format!(
                    "PROOF_OBSERVATION_UNRECORDED: {} executed proof observation(s) failed durable reconciliation",
                    report.failed
                )));
            }
            Ok(())
        }
    }
}

/// Get the schema for the proof subsystem
pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "proof",
        "version": "0.3.0",
        "description": "Configurable proof registry - executable checks with durable audit trail and reconciliation",
        "config_file": PROOF_CONFIG_AUTHORITY,
        "legacy_config_file": LEGACY_PROOF_REGISTRY,
        "authority_policy": "single_source_fail_closed",
        "commands": ["run", "test", "list", "reconcile"],
        "config_schema": {
            "proof": {
                "required_profile": {
                    "id": "string (supported complete required profile)",
                    "reviewed_sources_digest": "sha256 string (explicitly reviewed inventory; never auto-blessed by init)"
                },
                "validation_buildkite_preflights": "bool (default: false; false = native Decapod full required proof when no remote carrier is selected, true = Buildkite temporary-snapshot full required proof; neither disables proof)",
                "validation_github_actions_preflights": "bool (default: false; selects authenticated GitHub Actions full strict source proof only when independently accepted; mutually exclusive with Buildkite)",
                "skip_validation": "bool (default: false; explicit repository opt-in in accepted .decapod/config.toml allowing GitHub PR submission without passing local validation first; cannot be self-authorized by a candidate branch)",
                "contract_transition_owner_keys": ["optional 64-char lowercase hex Ed25519 owner public keys pinned on accepted base commit for signing Layer B [[proof.contract_transitions]] (#2818)"],
                "contract_transitions": [{
                    "schema": "string (decapod.contract-transition.v1)",
                    "accepted_base_sha": "exact lowercase hex Git commit OID of the accepted base commit",
                    "retired_verifier_path": "exact repo-relative path of the retired test/verifier file",
                    "retired_verifier_sha256": "exact 64-char lowercase hex SHA-256 of retired_verifier_path at accepted_base_sha",
                    "replacement_verifier_path": "exact repo-relative path that must exist in candidate tree and remain covered by Pass 2",
                    "owner_decision_ref": "non-empty auditable reference (issue/PR/ADR URL)",
                    "reason": "non-empty justification for retiring the accepted contract assertion",
                    "owner_public_key_hex": "optional 64-char lowercase hex Ed25519 owner key pinned on accepted base (required for candidate-only transitions)",
                    "signature_hex": "optional 128-char lowercase hex Ed25519 signature over canonical transition payload (required with owner_public_key_hex)"
                }],
                "carrier": {
                    "schema": "string (decapod.proof-carrier.v1)",
                    "forge": "github | forgejo | gitea | gitlab | self_hosted_git | local_git",
                    "executor": "pinned_local_command | pinned_local_container | forgejo_actions | gitea_actions | gitlab_ci | custom_runner",
                    "git_acceptance": {
                        "target_ref": "optional canonical refs/* target (defaults to refs/heads/<base_branch>)",
                        "require_fast_forward": "bool (default: true)",
                        "require_signed_commits": "bool (default: false; verifies commits against accepted-base allowed_signers)",
                        "allowed_signers_path": "optional repo-relative path read strictly from accepted base commit",
                        "allowed_signers": ["optional inline SSH allowed_signers entries pinned on accepted base"],
                        "require_clean_tree": "bool (default: true)"
                    }
                },
                "commands": [{
                    "name": "string (required)",
                    "command": "string (required)",
                    "args": ["string array (optional)"],
                    "description": "string (optional)",
                    "required": "bool (default: true)"
                }]
            }
        },
        "events": ["proof.executed", "proof.run"],
        "storage": ["decapod.db:events(verification,assurance)", "decapod.db:claims", "decapod.db:proof_events"]
    })
}
#[cfg(test)]
#[path = "../../../tests/unit/core/proof_tests.rs"]
mod tests;
