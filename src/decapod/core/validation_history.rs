//! Durable, commit-addressed history of the live validator's complete proof.
//!
//! A record is an observation about its original candidate, never authority for
//! another publication. Only the live runtime can produce the opaque completion
//! value; neither a caller-supplied path nor the legacy governance validation
//! section can import success. The canonical verification stream owns retention.

use super::{
    bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination},
    broker::DbBroker,
    db::{self, Connection},
    error::DecapodError,
    events,
    external_action::{self, ExternalCapability},
    laya_readiness,
    native_proof::{self, IdentityInputs, SuiteLimits, ToolchainInputs},
    readiness_evidence::{self as evidence, ExpectedPlan, MaterialIdentity, SuiteEvidence},
    store::Store,
    todo::{self, HistoricalTaskBinding},
    validation_epoch::{self, ValidationEpochMetadata, input::BoundedEpochInput},
    validation_runtime::{self, ValidationReport},
    workspace,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

const SCHEMA: &str = "decapod.validation-history.v1";
const EVENT_TYPE: &str = "validation.completed";
const REVOKED_EVENT_TYPE: &str = "validation.revoked";
const SUPERSEDED_EVENT_TYPE: &str = "validation.superseded";
const DISPOSITION_SCHEMA: &str = "decapod.validation-history-disposition.v1";
const MAX_RECORD_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 100_000;
const GOVERNANCE: &str = ".decapod/governance.json";
pub(crate) const PROOF_FILE: &str = "historical-proof.json";

fn invalid(detail: impl std::fmt::Display) -> DecapodError {
    DecapodError::ValidationError(format!("VALIDATION_HISTORY: {detail}"))
}
fn digest<T: Serialize>(value: &T) -> Result<String, DecapodError> {
    evidence::digest(value).map_err(invalid)
}
fn full_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn require_sha(value: &str) -> Result<(), DecapodError> {
    if full_sha(value) {
        Ok(())
    } else {
        Err(invalid(
            "a full lowercase 40- or 64-character commit SHA is required",
        ))
    }
}
fn read_bounded(root: &Path, path: &Path) -> Result<Vec<u8>, DecapodError> {
    let input = BoundedEpochInput::new(root)?;
    let file = input.open_regular(path)?;
    if file.metadata()?.len() > MAX_RECORD_BYTES {
        return Err(invalid("proof input exceeds byte bound"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(invalid("proof input changed or exceeds byte bound"));
    }
    Ok(bytes)
}
fn governance(root: &Path) -> Result<(String, String, Value), DecapodError> {
    let bytes = read_bounded(root, &root.join(GOVERNANCE))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(invalid)?;
    let trajectory = value
        .pointer("/sections/trajectory")
        .filter(|value| value.is_object())
        .ok_or_else(|| invalid("the original task trajectory is missing"))?;
    Ok((
        format!("sha256:{:x}", Sha256::digest(&bytes)),
        digest(trajectory)?,
        trajectory.clone(),
    ))
}

const MAX_SAFE_AMBIENT_GIT_CONFIG_COUNT: usize = 32;

fn parse_canonical_git_config_index(raw: &str) -> Option<usize> {
    if raw == "0" {
        return Some(0);
    }
    let bytes = raw.as_bytes();
    if bytes.is_empty()
        || !matches!(bytes[0], b'1'..=b'9')
        || !bytes.iter().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    raw.parse::<usize>().ok()
}

fn is_safe_ambient_git_config_entry(key: &str, value: &str) -> bool {
    // Only exact, non-redirecting, non-executing harness safety defaults are
    // permitted in ambient GIT_CONFIG_KEY_*/VALUE_* pairs (e.g. GitHub Copilot
    // CLI defaults). Overrides that can alter repository discovery, remotes,
    // URLs, transport, credential helpers, hook execution, signing, diffs,
    // filters, objects, or history remain strictly rejected.
    const SAFE_ENTRIES: &[(&str, &[&str])] = &[
        ("safe.barerepository", &["explicit"]),
        ("credential.interactive", &["never", "false"]),
        ("core.fsmonitor", &["false"]),
        ("core.hookspath", &["/dev/null"]),
        ("gc.auto", &["0"]),
        ("maintenance.auto", &["false"]),
        ("submodule.recurse", &["false"]),
    ];
    SAFE_ENTRIES.iter().any(|&(allowed_key, allowed_values)| {
        key.eq_ignore_ascii_case(allowed_key) && allowed_values.contains(&value)
    })
}

pub(super) fn has_disallowed_ambient_git_overrides<I, K, V>(vars: I) -> bool
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    // The reviewed source runner disables ambient config with these exact
    // values. No path normalization or broader Git-config exception is safe.
    const INERT_HARDENING: &[(&str, &str)] = &[
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ];
    const OVERRIDES: &[&str] = &[
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_EXEC_PATH",
        "GIT_NAMESPACE",
        "GIT_REPLACE_REF_BASE",
        "GIT_GRAFT_FILE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    ];

    let mut config_count: Option<usize> = None;
    let mut config_keys: BTreeMap<usize, String> = BTreeMap::new();
    let mut config_values: BTreeMap<usize, String> = BTreeMap::new();

    for (raw_name, raw_value) in vars {
        let name = raw_name.as_ref();
        let value = raw_value.as_ref();
        if INERT_HARDENING
            .iter()
            .any(|&(key, expected)| name == OsStr::new(key) && value == OsStr::new(expected))
        {
            continue;
        }
        let Some(name_str) = name.to_str() else {
            if name.to_string_lossy().starts_with("GIT_CONFIG_") {
                return true;
            }
            continue;
        };
        if OVERRIDES.contains(&name_str) {
            return true;
        }
        if name_str == "GIT_CONFIG_COUNT" {
            if config_count.is_some() {
                return true;
            }
            let Some(val_str) = value.to_str() else {
                return true;
            };
            let Some(count) = parse_canonical_git_config_index(val_str) else {
                return true;
            };
            if count > MAX_SAFE_AMBIENT_GIT_CONFIG_COUNT {
                return true;
            }
            config_count = Some(count);
            continue;
        }
        if let Some(suffix) = name_str.strip_prefix("GIT_CONFIG_KEY_") {
            let Some(index) = parse_canonical_git_config_index(suffix) else {
                return true;
            };
            let Some(val_str) = value.to_str() else {
                return true;
            };
            if config_keys.insert(index, val_str.to_owned()).is_some() {
                return true;
            }
            continue;
        }
        if let Some(suffix) = name_str.strip_prefix("GIT_CONFIG_VALUE_") {
            let Some(index) = parse_canonical_git_config_index(suffix) else {
                return true;
            };
            let Some(val_str) = value.to_str() else {
                return true;
            };
            if config_values.insert(index, val_str.to_owned()).is_some() {
                return true;
            }
            continue;
        }
        if name_str.starts_with("GIT_CONFIG_") {
            return true;
        }
    }

    match config_count {
        None => !config_keys.is_empty() || !config_values.is_empty(),
        Some(count) => {
            if config_keys.len() != count || config_values.len() != count {
                return true;
            }
            for index in 0..count {
                let Some(key) = config_keys.get(&index) else {
                    return true;
                };
                let Some(value) = config_values.get(&index) else {
                    return true;
                };
                if !is_safe_ambient_git_config_entry(key, value) {
                    return true;
                }
            }
            false
        }
    }
}

#[cfg(test)]
fn ambient_git_override(name: &OsStr, value: &OsStr) -> bool {
    has_disallowed_ambient_git_overrides([(name, value)])
}

fn repository_identity(root: &Path) -> Result<workspace::ReadinessRepository, DecapodError> {
    // The shared remote resolver predates the bounded Git reader. Reject
    // ambient redirects before calling it, so its repository and our immutable
    // object observations cannot silently describe different checkouts.
    if has_disallowed_ambient_git_overrides(std::env::vars_os()) {
        return Err(invalid(
            "ambient Git repository or configuration overrides must be removed before historical proof use",
        ));
    }
    let trusted = crate::readiness_installed_tool(root, "git")?;
    let resolved = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        })
        .find_map(|path| {
            let path = path.join("git");
            path.is_file().then(|| path.canonicalize().ok()).flatten()
        });
    if resolved.as_ref() != Some(&trusted) {
        return Err(invalid(
            "shared repository resolver requires the same installed Git as the proof reader",
        ));
    }
    workspace::resolve_readiness_repository(root)
}

/// Bounded references needed to remeasure a workunit observation. No command,
/// source snapshot, output blob, credential or new evidence store is introduced.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CurrentEvidenceInputs {
    schema: String,
    inputs: IdentityInputs,
    native_bindings: Vec<(evidence::CheckKey, String)>,
    toolchains: BTreeMap<String, ToolchainInputs>,
    remote_bindings: Option<Vec<(evidence::CheckKey, String)>>,
}
impl CurrentEvidenceInputs {
    pub(super) fn capture(
        inputs: &IdentityInputs,
        selection: &validation_runtime::ExecutionSelection,
    ) -> Result<Self, DecapodError> {
        let mut toolchains = BTreeMap::new();
        let mut native_bindings = Vec::new();
        for (key, invocation) in &selection.native_invocations {
            let tools = ToolchainInputs::from(invocation);
            let reference = digest(&tools)?;
            toolchains.entry(reference.clone()).or_insert(tools);
            native_bindings.push((key.clone(), reference));
        }
        Ok(Self {
            schema: "decapod.current-evidence-inputs.v1".into(),
            inputs: inputs.clone(),
            native_bindings,
            toolchains,
            remote_bindings: selection.policy.uses_remote_preflight().then(|| {
                selection
                    .bindings
                    .iter()
                    .filter(|(_, binding)| binding.executor != evidence::Provider::Native)
                    .map(|(key, binding)| (key.clone(), binding.toolchain_digest.clone()))
                    .collect()
            }),
        })
    }
    fn verify_current(&self, root: &Path, expected: &MaterialIdentity) -> Result<(), DecapodError> {
        if self.schema != "decapod.current-evidence-inputs.v1"
            || self.inputs.root != root.canonicalize()?
            || self.inputs.git_program != crate::readiness_installed_tool(root, "git")?
            || self.inputs.repository != expected.repository
            || self.inputs.base_branch != expected.base_branch
            || self.native_bindings.len() > 1024
            || self.toolchains.len() > 1024
            || self
                .remote_bindings
                .as_ref()
                .is_some_and(|bindings| bindings.len() > 1024)
        {
            return Err(invalid(
                "current proof input identity or bounds are invalid",
            ));
        }
        if expected.repository.starts_with("local-git:") {
            let repository = repository_identity(root)?;
            let target = repository
                .local_target_root
                .ok_or_else(|| invalid("local target authority changed"))?;
            let current = workspace::resolve_canonical_local_target_oid(
                &target,
                &self.inputs.git_program,
                &expected.base_branch,
            )?
            .oid;
            if repository.canonical_name != expected.repository
                || current != expected.accepted_base_revision
            {
                return Err(invalid(
                    "WORKUNIT_PROOF_STALE: canonical local accepted target changed; revalidate the resulting integration",
                ));
            }
        }
        for (reference, tools) in &self.toolchains {
            if digest(tools)? != *reference {
                return Err(invalid("canonical tool references changed"));
            }
        }
        let tools = self
            .native_bindings
            .iter()
            .map(|(key, reference)| {
                let tools = self
                    .toolchains
                    .get(reference)
                    .ok_or_else(|| invalid("canonical tool references are incomplete"))?;
                Ok((key.clone(), tools.clone()))
            })
            .collect::<Result<Vec<_>, DecapodError>>()?;
        let mut current = native_proof::capture_readonly_identity(
            &self.inputs,
            &tools,
            SuiteLimits {
                timeout: Duration::from_secs(30),
                max_checks: 1024,
                max_hashed_bytes: 2 * 1024 * 1024 * 1024,
                max_output_bytes: 1024 * 1024,
                git_output_limit: 1024 * 1024,
            },
            &Cancellation::default(),
        )?;
        if let Some(remote) = &self.remote_bindings {
            // Preserve the original declared/attested remote assurance scope;
            // rehashing local references never claims to measure remote tools.
            current.toolchain_digest = digest(&(&current.toolchain_digest, remote))?;
        }
        if &current != expected {
            return Err(invalid(
                "WORKUNIT_PROOF_STALE: source, candidate, accepted target, policy, history or measured tool identity changed; obtain fresh full validation",
            ));
        }
        Ok(())
    }
}

pub(crate) fn ensure_full_validation_plan(gates: &[String]) -> Result<(), DecapodError> {
    if gates.len() != 1 || !matches!(gates[0].as_str(), "validate_passes" | "validated_commit") {
        return Err(DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_PROOF_UNSUPPORTED: recorded full validation cannot discharge additional or missing task proof obligations".into(),
        ));
    }
    Ok(())
}

/// Captured before any validation execution, not reconstructed from its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidationBinding {
    repository: String,
    candidate_sha: String,
    governance_digest: String,
    trajectory_digest: String,
    trajectory_run_id: String,
    task: HistoricalTaskBinding,
    epoch: ValidationEpochMetadata,
    workunit_subject: Option<super::workunit::WorkUnitValidationSubject>,
    requirement_binding: Option<(String, String)>,
}

impl ValidationBinding {
    /// Exact `(task_id, assignee, lease_generation)` custody tuple captured
    /// before validation started, used for inline poll-loop heartbeat renewal (#2907).
    pub(crate) fn task_custody(&self) -> (&str, &str, i64) {
        (
            self.task.task_id.as_str(),
            self.task.assignee.as_str(),
            self.task.lease_generation,
        )
    }

    fn matches_custody_authority(&self, current: &Self, include_workunit: bool) -> bool {
        self.repository == current.repository
            && self.candidate_sha == current.candidate_sha
            && self.governance_digest == current.governance_digest
            && self.trajectory_digest == current.trajectory_digest
            && self.trajectory_run_id == current.trajectory_run_id
            && self.epoch == current.epoch
            && (!include_workunit || self.workunit_subject == current.workunit_subject)
            && self.requirement_binding == current.requirement_binding
            && self.task.same_custody_authority(&current.task)
    }
}

fn verify_task_binding_current(
    store: &Store,
    expected: &HistoricalTaskBinding,
    current: &HistoricalTaskBinding,
) -> Result<(), DecapodError> {
    if !expected.same_custody_authority(current) {
        return Err(invalid(
            "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task revision, status, contract, assignee or lease generation changed",
        ));
    }
    if super::state_runtime::is_state_store_root(&store.root) {
        return todo::check_validation_binding_state(&store.root, expected, false);
    }
    DbBroker::new(&store.root).with_conn(
        &todo::todo_db_path(&store.root),
        "decapod",
        None,
        "validation.history.custody_recheck",
        |conn| todo::check_validation_binding_on_conn(conn, expected, false),
    )
}

/// A live validation result carried to publication, never loaded from a receipt.
/// Retains the existing proof and custody owners across push and forge I/O.
pub(crate) struct PublicationReadiness {
    proof: CompletedReadinessEvidence,
    binding: Option<ValidationBinding>,
    evidence_path: PathBuf,
    snapshot_handoff: Option<PathBuf>,
}

impl PublicationReadiness {
    pub(crate) fn from_report(
        mut report: ValidationReport,
        binding: Option<ValidationBinding>,
    ) -> Result<Self, DecapodError> {
        if !report.publication_ready() || !report.proof_ready || !report.blockers.is_empty() {
            return Err(invalid(
                "PUBLICATION_NOT_READY: complete live proof is required",
            ));
        }
        let proof = report.completed_evidence.take().ok_or_else(|| {
            invalid("PUBLICATION_PROOF_MISSING: a receipt or successful report alone cannot authorize a PR")
        })?;
        if proof.target_scope.is_some() || report.target.is_some() {
            return Err(invalid(
                "PUBLICATION_NOT_READY: target-scoped validation cannot authorize full-repository PR publication",
            ));
        }
        proof.verify()?;
        if proof.scope != report.scope
            || digest(&report.laya_readiness)? != digest(&Some(&proof.laya))?
            || proof.current_inputs.is_none()
            || binding.as_ref().is_some_and(|binding| {
                binding.repository != proof.material.repository
                    || binding.candidate_sha != proof.material.head_revision
                    || binding.governance_digest != proof.governance_digest
                    || binding.trajectory_digest != proof.trajectory_digest
            })
        {
            return Err(invalid(
                "PUBLICATION_PROOF_MISMATCH: live validation subject differs",
            ));
        }
        let evidence_path = report
            .evidence_path
            .ok_or_else(|| invalid("PUBLICATION_PROOF_MISSING: live evidence directory is absent"))?
            .canonicalize()?;
        let snapshot_handoff =
            Some(evidence_path.join("snapshot-handoff.json")).filter(|path| path.is_file());
        Ok(Self {
            proof,
            binding,
            evidence_path,
            snapshot_handoff,
        })
    }

    pub(crate) fn verify_subject(
        &self,
        repository: &str,
        branch: &str,
        head: &str,
        base_branch: &str,
        base: &str,
    ) -> Result<(), DecapodError> {
        let material = &self.proof.material;
        if !material.repository.eq_ignore_ascii_case(repository)
            || material.work_branch != branch
            || material.head_revision != head
            || material.base_branch != base_branch
            || material.accepted_base_revision != base
        {
            return Err(invalid(
                "PUBLICATION_PROOF_SUBJECT_CHANGED: repository, branch, head or accepted base differs from successful validation; reconcile and revalidate",
            ));
        }
        Ok(())
    }

    pub(crate) fn verify_current(&self, root: &Path) -> Result<(), DecapodError> {
        validation_runtime::require_full_readiness_environment()?;
        let (governance, trajectory, _) = governance(root)?;
        self.proof
            .verify_current(&self.proof.material, &governance, &trajectory)?;
        self.proof
            .current_inputs
            .as_ref()
            .ok_or_else(|| invalid("PUBLICATION_PROOF_MISSING: current input witness is absent"))?
            .verify_current(root, &self.proof.material)?;
        self.proof.verify_observed_authority(root)?;
        let laya = laya_readiness::configuration(root)?;
        if laya.mode != self.proof.laya.mode
            || digest(&laya)? != self.proof.laya.binding.configuration_digest
        {
            return Err(invalid(
                "PUBLICATION_LAYA_CHANGED: readiness decision policy changed; revalidate",
            ));
        }
        if laya.mode == laya_readiness::Mode::Required {
            let captured = laya_readiness::capture_installation(&laya);
            let installation = captured
                .as_ref()
                .map_err(invalid)?
                .as_ref()
                .ok_or_else(|| {
                    invalid("PUBLICATION_LAYA_CHANGED: required installation is absent")
                })?;
            let runtime = self.proof.laya.runtime_sha256.as_deref();
            if runtime != Some(installation.runtime_sha256.as_str())
                && runtime
                    != installation
                        .cpu_runtime
                        .as_ref()
                        .map(|cpu| cpu.runtime_sha256.as_str())
            {
                return Err(invalid(
                    "PUBLICATION_LAYA_CHANGED: actual decision runtime differs from successful proof; revalidate",
                ));
            }
            laya_readiness::verify_installation_snapshot(
                &laya,
                &captured,
                std::time::Instant::now() + Duration::from_secs(30),
                &Cancellation::default(),
            )?;
        }
        if let Some(binding) = &self.binding {
            let store = Store {
                kind: super::store::StoreKind::Repo,
                root: super::store::find_governance_root(root).join(".decapod/data"),
            };
            let current = capture_task_binding(&store, root)?.ok_or_else(|| {
                invalid(
                    "PUBLICATION_CUSTODY_CHANGED: task, lease, epoch or workunit changed after validation; revalidate",
                )
            })?;
            if !binding.matches_custody_authority(&current, true) {
                return Err(invalid(
                    "PUBLICATION_CUSTODY_CHANGED: task, lease, epoch or workunit changed after validation; revalidate",
                ));
            }
            if let Err(err) = verify_task_binding_current(&store, &binding.task, &current.task) {
                return Err(invalid(format!(
                    "PUBLICATION_CUSTODY_CHANGED: task, lease, epoch or workunit changed after validation; revalidate ({err})"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn snapshot_handoff(&self) -> Option<&Path> {
        self.snapshot_handoff.as_deref()
    }

    pub(crate) fn record_publication_rejection(
        &self,
        reason: &str,
    ) -> Result<PathBuf, DecapodError> {
        // Append a separate rejection; never rewrite successful historical proof.
        let metadata = std::fs::symlink_metadata(&self.evidence_path)?;
        if !metadata.is_dir()
            || metadata.file_type().is_symlink()
            || self.evidence_path.canonicalize()? != self.evidence_path
        {
            return Err(invalid("publication evidence directory changed"));
        }
        let path = self.evidence_path.join(format!(
            "publication-rejection-{}.json",
            super::ulid::new_ulid()
        ));
        let value = serde_json::json!({
            "schema": "decapod.publication-rejection.v1",
            "admitted": false,
            "merge_authorized": false,
            "material": self.proof.material,
            "proof_plan_digest": self.proof.expected_plan.digest().map_err(invalid)?,
            "reason": reason.chars().take(16_384).collect::<String>(),
        });
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        file.write_all(&serde_json::to_vec_pretty(&value).map_err(invalid)?)?;
        file.sync_all()?;
        Ok(path)
    }
}

pub(crate) fn capture_task_binding(
    store: &Store,
    root: &Path,
) -> Result<Option<ValidationBinding>, DecapodError> {
    capture_task_binding_inner(store, root, true)
}

#[allow(dead_code)]
pub(crate) fn capture_task_binding_with_budget(
    store: &Store,
    root: &Path,
    validation_budget: Duration,
) -> Result<Option<ValidationBinding>, DecapodError> {
    capture_task_binding_with_budget_for_actor(
        store,
        root,
        &crate::current_agent_id(),
        validation_budget,
    )
}

pub(crate) fn capture_task_binding_with_budget_for_actor(
    store: &Store,
    root: &Path,
    agent_id: &str,
    validation_budget: Duration,
) -> Result<Option<ValidationBinding>, DecapodError> {
    if history_is_cloud(store, root)? {
        return Ok(None);
    }
    let (_, _, trajectory) = governance(root)?;
    let task_id = trajectory
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| invalid("full validation requires a task-bound trajectory"))?;
    // Warn by default. An explicitly enabled heartbeat only extends the deadline.
    let mode = todo::ValidationLeaseTtlMode::from_env_value(
        std::env::var("DECAPOD_VALIDATE_LEASE_TTL").ok().as_deref(),
    );
    let min_ttl_secs = validation_budget.as_secs().saturating_add(300);
    if let todo::ValidationLeaseTtl::Low { advisory, .. } =
        todo::ensure_validation_lease_ttl_for_actor(
            &store.root,
            task_id,
            agent_id,
            min_ttl_secs,
            mode,
        )?
    {
        eprintln!("{advisory}");
    }
    capture_task_binding_inner(store, root, true)
}
fn capture_task_binding_inner(
    store: &Store,
    root: &Path,
    include_workunit: bool,
) -> Result<Option<ValidationBinding>, DecapodError> {
    // Cloud readiness retains its existing authority. The local history
    // feature makes no unsupported claim about cloud journal durability.
    if history_is_cloud(store, root)? {
        return Ok(None);
    }
    let repository = repository_identity(root)?.canonical_name;
    let candidate_sha = git_text(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    require_sha(&candidate_sha)?;
    let (governance_digest, trajectory_digest, trajectory) = governance(root)?;
    let task_id = trajectory
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| invalid("full validation requires a task-bound trajectory"))?;
    let trajectory_run_id = trajectory
        .get("run_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| invalid("trajectory run identity is missing"))?
        .to_owned();
    let task = todo::capture_validation_binding(&store.root, task_id)?;
    let requirement_binding = if history_uses_sidecar(store, root)? {
        todo::capture_requirement_binding_state(&store.root, task_id)?
    } else {
        None
    };
    let epoch = validation_epoch::active_validation_epoch_bounded(root)?;
    let workunit_subject = if include_workunit {
        super::workunit::capture_validation_subject(root, task_id)?
    } else {
        None
    };
    Ok(Some(ValidationBinding {
        repository,
        candidate_sha,
        governance_digest,
        trajectory_digest,
        trajectory_run_id,
        task,
        epoch,
        workunit_subject,
        requirement_binding,
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct TargetProofScope {
    pub(crate) target: String,
    pub(crate) resolved_targets: Vec<String>,
}

/// Owned by ValidationReport and skipped in its public JSON. The constructor is
/// private to the runtime's successful proof path; deserialization alone is not
/// a way to mint a report or append a canonical completion record.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompletedReadinessEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observed_path: Option<super::trajectory::path::Judgment>,
    schema: String,
    decapod_version: String,
    invocation_id: String,
    scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_scope: Option<TargetProofScope>,
    material: MaterialIdentity,
    governance_digest: String,
    trajectory_digest: String,
    expected_plan: ExpectedPlan,
    suite: SuiteEvidence,
    laya: laya_readiness::Receipt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_inputs: Option<CurrentEvidenceInputs>,
}

impl CompletedReadinessEvidence {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn from_runtime(
        invocation_id: &str,
        scope: &str,
        target_scope: Option<TargetProofScope>,
        material: &MaterialIdentity,
        governance_digest: &str,
        trajectory_digest: &str,
        expected_plan: &ExpectedPlan,
        suite: &SuiteEvidence,
        laya: &laya_readiness::Receipt,
        current_inputs: Option<CurrentEvidenceInputs>,
    ) -> Result<Self, DecapodError> {
        let value = Self {
            observed_path: None,
            schema: SCHEMA.into(),
            decapod_version: env!("CARGO_PKG_VERSION").into(),
            invocation_id: invocation_id.into(),
            scope: scope.into(),
            target_scope,
            material: material.clone(),
            governance_digest: governance_digest.into(),
            trajectory_digest: trajectory_digest.into(),
            expected_plan: expected_plan.clone(),
            suite: suite.clone(),
            laya: laya.clone(),
            current_inputs,
        };
        value.verify()?;
        Ok(value)
    }
    pub(super) fn bind_observed_path(
        mut self,
        observation: &super::trajectory::path::OwnedObservation,
    ) -> Result<Self, DecapodError> {
        observation
            .judgment()
            .verify_retained(&self.material, &self.suite)
            .map_err(invalid)?;
        self.observed_path = Some(observation.judgment().clone());
        self.schema = "decapod.validation-history-proof.v1.1".into();
        self.verify()?;
        Ok(self)
    }
    pub(crate) fn changed_paths(&self) -> &std::collections::BTreeSet<String> {
        &self.suite.facts.changed_paths
    }
    pub(crate) fn verify_observed_authority(&self, root: &Path) -> Result<(), DecapodError> {
        if let Some(path) = &self.observed_path {
            path.verify_current_authority(root).map_err(invalid)?;
        }
        Ok(())
    }
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn target_scope(&self) -> Option<&TargetProofScope> {
        self.target_scope.as_ref()
    }
    pub(crate) fn verify_current(
        &self,
        material: &MaterialIdentity,
        governance_digest: &str,
        trajectory_digest: &str,
    ) -> Result<(), DecapodError> {
        self.verify()?;
        if &self.material != material
            || self.governance_digest != governance_digest
            || self.trajectory_digest != trajectory_digest
        {
            return Err(invalid(
                "terminal proof is bound to stale source or governance",
            ));
        }
        Ok(())
    }
    pub(crate) fn verify(&self) -> Result<(), DecapodError> {
        let local = self
            .expected_plan
            .checks
            .iter()
            .any(|check| check.kind == evidence::CheckKind::RepositoryLocal);
        let is_local_git = self.material.repository.starts_with("local-git:sha256:");
        let scope = match (&self.target_scope, local, is_local_git) {
            (Some(target_scope), true, true) => {
                if target_scope.target.trim().is_empty()
                    || !target_scope.resolved_targets.contains(&target_scope.target)
                {
                    return Err(invalid(
                        "target-scoped readiness lacks valid target closure",
                    ));
                }
                super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE
            }
            (Some(target_scope), true, false) => {
                if target_scope.target.trim().is_empty()
                    || !target_scope.resolved_targets.contains(&target_scope.target)
                {
                    return Err(invalid(
                        "target-scoped readiness lacks valid target closure",
                    ));
                }
                super::repository_profile::TARGET_READINESS_SCOPE
            }
            (Some(_), false, _) => {
                return Err(invalid(
                    "target-scoped readiness requires repository-local checks",
                ));
            }
            (None, true, true) => super::repository_profile::LOCAL_GIT_READINESS_SCOPE,
            (None, true, false) => super::repository_profile::READINESS_SCOPE,
            (None, false, _) => validation_runtime::READINESS_SCOPE,
        };
        if (self.schema != SCHEMA && self.schema != "decapod.validation-history-proof.v1.1")
            || (self.schema == SCHEMA && self.observed_path.is_some())
            || (self.schema == "decapod.validation-history-proof.v1.1"
                && self.observed_path.is_none())
            || self.decapod_version.is_empty()
            || self.invocation_id.is_empty()
            || self.scope != scope
            || self.governance_digest.is_empty()
            || self.trajectory_digest.is_empty()
        {
            return Err(invalid("unsupported or incomplete full-readiness record"));
        }
        let verified = evidence::verify(
            &self.expected_plan,
            &self.material,
            &self.suite.facts,
            &self.suite,
        );
        if verified.verdict != evidence::Verdict::Ready {
            return Err(invalid(format!(
                "stored complete-suite proof is invalid: {:?}",
                verified.failures
            )));
        }
        if let Some(path) = &self.observed_path {
            path.verify_retained(&self.material, &self.suite)
                .map_err(invalid)?;
        }
        let binding = &self.laya.binding;
        if !self.laya.permits_readiness()
            || self.laya.schema != "decapod.laya-readiness.v1"
            || self.laya.decapod_version != self.decapod_version
            || binding.material != self.material
            || binding.governance_digest != self.governance_digest
            || binding.proof_plan_digest != self.expected_plan.digest().map_err(invalid)?
            || binding.evidence_digest != digest(&self.suite)?
        {
            return Err(invalid(
                "Laya decision is missing, blocking, or bound to different proof",
            ));
        }
        verify_laya_receipt(&self.laya)
    }
}

fn verify_laya_receipt(receipt: &laya_readiness::Receipt) -> Result<(), DecapodError> {
    use super::laya_protocol as wire;
    match receipt.mode {
        laya_readiness::Mode::Disabled => {
            if receipt.decision != laya_readiness::Decision::Disabled
                || receipt.request_id != digest(&receipt.binding)?
                || !receipt.attempts.is_empty()
                || receipt.judgment.is_some()
            {
                return Err(invalid(
                    "disabled Laya disposition has inconsistent runtime binding",
                ));
            }
        }
        laya_readiness::Mode::Advisory => {
            use laya_readiness::Decision;
            if receipt.decision == Decision::Disabled || receipt.attempts.len() > 2 {
                return Err(invalid("advisory Laya disposition is inconsistent"));
            }
            if matches!(receipt.decision, Decision::Unavailable | Decision::NotRun)
                && (receipt.request_id != digest(&receipt.binding)?
                    || !receipt.attempts.is_empty()
                    || receipt.judgment.is_some()
                    || receipt.runtime_sha256.is_some())
            {
                return Err(invalid(
                    "unexecuted advisory Laya disposition contains worker evidence",
                ));
            }
        }
        laya_readiness::Mode::Required => {
            let manifest = receipt
                .manifest
                .as_ref()
                .ok_or_else(|| invalid("required Laya manifest is missing"))?;
            let judgment = receipt
                .judgment
                .as_ref()
                .ok_or_else(|| invalid("required Laya judgment is missing"))?;
            let response = receipt
                .attempts
                .last()
                .ok_or_else(|| invalid("required Laya response is missing"))?;
            if receipt.decision != laya_readiness::Decision::Accept
                || receipt.attempts.len() > 2
                || receipt.rubric != wire::RUBRIC
                || receipt.input_bytes == 0
                || receipt
                    .runtime_sha256
                    .as_ref()
                    .is_none_or(|value| value.is_empty())
                || digest(&response.judgment)? != digest(&receipt.judgment)?
            {
                return Err(invalid(
                    "required Laya completion is incomplete or inconsistent",
                ));
            }
            // Required request IDs also bind the frozen installation, backend
            // and attempt number. They are not digest(binding), and the live
            // producer already authenticated those request/response pairs.
            // Replay checks their retained identity and the existing numerical
            // decision contract without inventing a different request ID.
            let request = wire::Request {
                schema: wire::WORKER_SCHEMA.into(),
                rubric: receipt.rubric.clone(),
                request_id: receipt.request_id.clone(),
                input_digest: receipt.input_digest.clone(),
                manifest_digest: super::laya_assets::manifest_digest(manifest).map_err(invalid)?,
                installation: PathBuf::new(),
                backend: judgment.backend,
                state: String::new(),
            };
            if response
                .decision(&request, manifest.max_tokens)
                .map_err(invalid)?
                != wire::Decision::Accept
            {
                return Err(invalid(
                    "required Laya response does not establish its recorded acceptance",
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompletionRecord {
    schema: String,
    result: String,
    event_id: String,
    event_type: String,
    ts: String,
    actor: String,
    candidate_sha: String,
    task_binding: HistoricalTaskBinding,
    validation_epoch: ValidationEpochMetadata,
    proof: CompletedReadinessEvidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workunit_subject: Option<super::workunit::WorkUnitValidationSubject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requirement_binding: Option<(String, String)>,
    record_digest: String,
}
impl CompletionRecord {
    fn calculated_digest(&self) -> Result<String, DecapodError> {
        let mut value = serde_json::to_value(self).map_err(invalid)?;
        value
            .as_object_mut()
            .ok_or_else(|| invalid("invalid record"))?
            .remove("record_digest");
        digest(&value)
    }
    fn verify(&self) -> Result<(), DecapodError> {
        require_sha(&self.candidate_sha)?;
        if self.schema != SCHEMA
            || self.result != "success"
            || self.event_type != EVENT_TYPE
            || self.event_id.is_empty()
            || self.event_id != self.proof.invocation_id
            || self.ts.is_empty()
            || self.actor.is_empty()
            || self.actor != self.task_binding.assignee
            || self.task_binding.task_id.is_empty()
            || self.task_binding.revision < 0
            || self.task_binding.contract_digest.is_empty()
            || self.task_binding.checkpoint_digest.is_empty()
            || self.validation_epoch.schema_version
                != validation_epoch::VALIDATION_EPOCH_SCHEMA_VERSION
            || self.validation_epoch.epoch_id.is_empty()
            || self.proof.material.head_revision != self.candidate_sha
            || self.record_digest != self.calculated_digest()?
        {
            return Err(invalid(
                "canonical completion record failed identity or integrity checks",
            ));
        }
        if self.workunit_subject.is_some() != self.proof.current_inputs.is_some() {
            return Err(invalid(
                "workunit observation and current-input provenance disagree",
            ));
        }
        if let Some(subject) = &self.workunit_subject {
            let sha256 = |value: &str| {
                value.strip_prefix("sha256:").is_some_and(|v| {
                    v.len() == 64
                        && v.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
            };
            if subject.generation == 0
                || !sha256(&subject.contract_digest)
                || !sha256(&format!("sha256:{}", subject.manifest_digest))
            {
                return Err(invalid(
                    "workunit observation has malformed identity or generation",
                ));
            }
        }
        self.proof.verify()
    }
}

fn history_is_cloud(store: &Store, root: &Path) -> Result<bool, DecapodError> {
    let selected = crate::cli::DecapodProjectConfig::load(root)?
        .repo
        .effective_backend();
    let store_project = super::store::find_decapod_project_root(&store.root)
        .ok()
        .filter(|found| store.root.starts_with(found.join(".decapod")))
        .unwrap_or_else(|| root.into());
    let routed = crate::cli::DecapodProjectConfig::load(&store_project)?
        .repo
        .effective_backend();
    if selected != routed {
        return Err(invalid(
            "workspace and canonical store disagree about backend routing",
        ));
    }
    Ok(selected.is_cloud())
}

fn history_uses_sidecar(store: &Store, root: &Path) -> Result<bool, DecapodError> {
    if history_is_cloud(store, root)? {
        return Ok(false);
    }
    let store_project = super::store::find_decapod_project_root(&store.root)
        .ok()
        .filter(|found| store.root.starts_with(found.join(".decapod")))
        .unwrap_or_else(|| root.into());
    Ok(crate::core::state_runtime::is_state_project(&store_project))
}

fn require_local(store: &Store, root: &Path) -> Result<(), DecapodError> {
    if history_is_cloud(store, root)? {
        Err(DecapodError::NotImplemented("VALIDATION_HISTORY_BACKEND_UNSUPPORTED: history requires the local or sidecar canonical verification journal".into()))
    } else {
        Ok(())
    }
}

/// Append-only disposition event persisted in `refs/decapod/governance/verification`
/// (`DatagramPlane::ControlPlane`) to revoke or supersede a historical validation proof
/// without deleting or mutating the original immutable `CompletionRecord` (#2781).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ValidationProofDisposition {
    pub schema: String,
    pub target_record_id: String,
    pub target_record_digest: String,
    pub target_task_id: String,
    pub candidate_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_record_id: Option<String>,
    pub reason: String,
    pub actor: String,
    pub ts: String,
}

/// Read-only proof applicability outcome evaluated against immutable sidecar governance
/// state (`refs/decapod/governance/verification` + `refs/decapod/governance/requirements`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SidecarProofStatus {
    Applicable {
        proof_ref: String,
        candidate_sha: String,
        record_id: String,
        record_digest: String,
    },
    Archived,
    ClaimedOnly,
    Missing {
        reason: String,
    },
    Invalid {
        reason: String,
    },
    Revoked {
        reason: String,
    },
    Superseded {
        reason: String,
    },
    RequirementStale {
        reason: String,
    },
    RequirementUnknown {
        reason: String,
    },
}

impl SidecarProofStatus {
    pub(crate) fn validation_status_label(&self) -> Option<&'static str> {
        match self {
            Self::Applicable { .. } => Some("verified"),
            Self::Archived => None,
            Self::ClaimedOnly => Some("claimed"),
            Self::Missing { .. } => Some("missing"),
            Self::Invalid { .. } => Some("failed"),
            Self::Revoked { .. } => Some("revoked"),
            Self::Superseded { .. } => Some("superseded"),
            Self::RequirementStale { .. } => Some("stale"),
            Self::RequirementUnknown { .. } => Some("unknown"),
        }
    }

    pub(crate) fn proof_refs(&self) -> Vec<String> {
        match self {
            Self::Applicable { proof_ref, .. } => vec![proof_ref.clone()],
            _ => Vec::new(),
        }
    }
}

fn decode_sidecar_completion_record(
    event: &super::state_backend::GovernanceAuditRecord,
) -> Result<CompletionRecord, DecapodError> {
    let record: CompletionRecord = serde_json::from_str(&event.payload_json).map_err(invalid)?;
    record.verify()?;
    if event.stream != "verification"
        || event.event_id != record.event_id
        || event.op != record.event_type
        || event.actor != record.actor
        || event.subject_id.as_deref() != Some(record.candidate_sha.as_str())
    {
        return Err(invalid(
            "canonical sidecar event envelope disagrees with its completion record",
        ));
    }
    if let Some(meta_digest) = event.metadata.get("record_digest")
        && meta_digest != &record.record_digest
    {
        return Err(invalid(
            "canonical sidecar event metadata digest disagrees with its completion record",
        ));
    }
    Ok(record)
}

fn check_sidecar_disposition(
    events: &[super::state_backend::GovernanceAuditRecord],
    record_id: &str,
    record_digest: &str,
) -> Option<SidecarProofStatus> {
    let mut superseded: Option<SidecarProofStatus> = None;
    for ev in events {
        if !matches!(ev.op.as_str(), REVOKED_EVENT_TYPE | SUPERSEDED_EVENT_TYPE) {
            continue;
        }
        let Ok(disp) = serde_json::from_str::<ValidationProofDisposition>(&ev.payload_json) else {
            continue;
        };
        if disp.schema != DISPOSITION_SCHEMA {
            continue;
        }
        if disp.target_record_id == record_id && disp.target_record_digest == record_digest {
            if ev.op == REVOKED_EVENT_TYPE {
                return Some(SidecarProofStatus::Revoked {
                    reason: disp.reason,
                });
            }
            superseded = Some(SidecarProofStatus::Superseded {
                reason: disp.reason,
            });
        }
    }
    superseded
}

/// Input parameters for recording an immutable revocation or supersession disposition
/// against an existing sidecar validation proof record (#2781).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct SidecarProofDispositionInput<'a> {
    pub(crate) target_record_id: &'a str,
    pub(crate) target_record_digest: &'a str,
    pub(crate) target_task_id: &'a str,
    pub(crate) candidate_sha: &'a str,
    pub(crate) actor: &'a str,
    pub(crate) reason: &'a str,
    pub(crate) now_secs: u64,
}

/// Append an explicit immutable revocation event targeting an existing validation proof
/// record in `refs/decapod/governance/verification`. Preserves the original historical
/// `CompletionRecord` intact while withdrawing its ongoing applicability (#2781).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn revoke_sidecar_validation_proof(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    input: &SidecarProofDispositionInput<'_>,
) -> Result<(), DecapodError> {
    require_sha(input.candidate_sha)?;
    let disp = ValidationProofDisposition {
        schema: DISPOSITION_SCHEMA.to_string(),
        target_record_id: input.target_record_id.to_string(),
        target_record_digest: input.target_record_digest.to_string(),
        target_task_id: input.target_task_id.to_string(),
        candidate_sha: input.candidate_sha.to_string(),
        superseded_by_record_id: None,
        reason: input.reason.to_string(),
        actor: input.actor.to_string(),
        ts: format!("{}Z", input.now_secs),
    };
    let disp_digest = digest(&disp)?;
    let payload_json = serde_json::to_string(&disp).map_err(invalid)?;
    let event_id = format!("revoke:{}:{disp_digest}", input.target_record_id);
    sidecar.append_validation_history_event(
        &event_id,
        input.actor,
        input.candidate_sha,
        REVOKED_EVENT_TYPE,
        &disp_digest,
        &payload_json,
        input.now_secs,
    )
}

/// Append an explicit immutable supersession event targeting an existing validation proof
/// record in `refs/decapod/governance/verification`. Preserves the original historical
/// `CompletionRecord` intact while marking it superseded (#2781).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn supersede_sidecar_validation_proof(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    input: &SidecarProofDispositionInput<'_>,
    superseded_by_record_id: Option<&str>,
) -> Result<(), DecapodError> {
    require_sha(input.candidate_sha)?;
    let disp = ValidationProofDisposition {
        schema: DISPOSITION_SCHEMA.to_string(),
        target_record_id: input.target_record_id.to_string(),
        target_record_digest: input.target_record_digest.to_string(),
        target_task_id: input.target_task_id.to_string(),
        candidate_sha: input.candidate_sha.to_string(),
        superseded_by_record_id: superseded_by_record_id.map(str::to_string),
        reason: input.reason.to_string(),
        actor: input.actor.to_string(),
        ts: format!("{}Z", input.now_secs),
    };
    let disp_digest = digest(&disp)?;
    let payload_json = serde_json::to_string(&disp).map_err(invalid)?;
    let event_id = format!("supersede:{}:{disp_digest}", input.target_record_id);
    sidecar.append_validation_history_event(
        &event_id,
        input.actor,
        input.candidate_sha,
        SUPERSEDED_EVENT_TYPE,
        &disp_digest,
        &payload_json,
        input.now_secs,
    )
}

/// Evaluate whether a `TaskCompletionReceipt` is backed by a verified, currently applicable
/// canonical validation proof in the local pinned sidecar governance state (#2479, #2781).
///
/// Strictly read-only: never creates, refreshes, or mutates evidence or refs.
pub(crate) fn evaluate_receipt_proof_applicability_local(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    expected_repository: Option<&str>,
    receipt: &super::state_backend::TaskCompletionReceipt,
) -> Result<SidecarProofStatus, DecapodError> {
    if receipt.is_archived() {
        return Ok(SidecarProofStatus::Archived);
    }
    if receipt.migrated_no_proof {
        return Ok(SidecarProofStatus::Missing {
            reason: "migrated terminal identifier lacks verifiable completion proof".to_string(),
        });
    }
    if receipt.is_claimed_only() {
        return Ok(SidecarProofStatus::ClaimedOnly);
    }
    let (Some(candidate_sha), Some(record_id), Some(record_digest)) = (
        receipt.validated_commit_sha.as_deref(),
        receipt.validation_record_id.as_deref(),
        receipt.validation_record_digest.as_deref(),
    ) else {
        return Ok(SidecarProofStatus::Missing {
            reason: "receipt lacks commit-bound canonical validation provenance".to_string(),
        });
    };
    if !full_sha(candidate_sha) || record_id.trim().is_empty() || record_digest.trim().is_empty() {
        return Ok(SidecarProofStatus::Invalid {
            reason: "malformed commit-bound proof reference on completion receipt".to_string(),
        });
    }
    if let (Some(expected), Some(recorded_repo)) =
        (expected_repository, receipt.repository_identity.as_deref())
        && expected != recorded_repo
    {
        return Ok(SidecarProofStatus::Invalid {
            reason: format!(
                "completion receipt belongs to repository '{recorded_repo}', not '{expected}'"
            ),
        });
    }

    let events = sidecar.list_validation_history_events_local()?;
    let matching = events.iter().find(|ev| {
        ev.op == EVENT_TYPE
            && ev.event_id == record_id
            && ev.subject_id.as_deref() == Some(candidate_sha)
    });
    let Some(ev) = matching else {
        return Ok(SidecarProofStatus::Missing {
            reason: format!(
                "canonical validation record '{record_id}' for commit '{candidate_sha}' is missing"
            ),
        });
    };
    let record = match decode_sidecar_completion_record(ev) {
        Ok(rec) => rec,
        Err(err) => {
            return Ok(SidecarProofStatus::Invalid {
                reason: format!("canonical validation record failed verification: {err}"),
            });
        }
    };
    if is_target_scoped_record(&record) {
        return Ok(SidecarProofStatus::Invalid {
            reason: "target-scoped validation record cannot satisfy full task completion proof"
                .to_string(),
        });
    }
    if record.record_digest != record_digest {
        return Ok(SidecarProofStatus::Invalid {
            reason: "canonical validation record digest mismatch".to_string(),
        });
    }
    if record.task_binding.task_id != receipt.task_id {
        return Ok(SidecarProofStatus::Invalid {
            reason: format!(
                "canonical validation record belongs to task '{}', not '{}'",
                record.task_binding.task_id, receipt.task_id
            ),
        });
    }
    if let Some(expected) = expected_repository
        && record.proof.material.repository != expected
    {
        return Ok(SidecarProofStatus::Invalid {
            reason: format!(
                "canonical validation record belongs to repository '{}', not '{expected}'",
                record.proof.material.repository
            ),
        });
    }
    if let Some(recorded_repo) = receipt.repository_identity.as_deref()
        && record.proof.material.repository != recorded_repo
    {
        return Ok(SidecarProofStatus::Invalid {
            reason: "receipt repository identity disagrees with canonical validation record"
                .to_string(),
        });
    }

    if let Some(disposed) = check_sidecar_disposition(&events, record_id, record_digest) {
        return Ok(disposed);
    }

    // Check binding requirement applicability (if the task declares an in-force rule or
    // pinned decision version).
    if let Some(selector) = super::state_backend::TaskRequirementSelector::from_tags(&receipt.tags)
    {
        match selector {
            super::state_backend::TaskRequirementSelector::PinnedVersion {
                rule_id,
                version_id,
            } => {
                if receipt.requirement_rule_id.as_deref() != Some(rule_id.as_str())
                    || receipt.requirement_version_id.as_deref() != Some(version_id.as_str())
                {
                    return Ok(SidecarProofStatus::RequirementStale {
                        reason: format!(
                            "receipt does not bind pinned requirement '{rule_id}@{version_id}'"
                        ),
                    });
                }
            }
            super::state_backend::TaskRequirementSelector::InForceRule { rule_id } => {
                let effective = sidecar.effective_requirement_version_local(&rule_id)?;
                let Some(effective) = effective else {
                    return Ok(SidecarProofStatus::RequirementUnknown {
                        reason: format!(
                            "effective requirement version for '{rule_id}' is unknown or unavailable"
                        ),
                    });
                };
                if receipt.requirement_rule_id.as_deref() != Some(rule_id.as_str())
                    || receipt.requirement_version_id.as_deref()
                        != Some(effective.version_id.as_str())
                {
                    return Ok(SidecarProofStatus::RequirementStale {
                        reason: format!(
                            "proof bound '{rule_id}@{:?}' but in-force requirement is '{rule_id}@{}'",
                            receipt.requirement_version_id, effective.version_id
                        ),
                    });
                }
            }
        }
    } else if let (Some(rule_id), Some(recorded_ver)) = (
        receipt.requirement_rule_id.as_deref(),
        receipt.requirement_version_id.as_deref(),
    ) {
        // Explicit rule recorded on receipt without pinned tag: check in-force version.
        if let Some(effective) = sidecar.effective_requirement_version_local(rule_id)?
            && effective.version_id != recorded_ver
        {
            return Ok(SidecarProofStatus::RequirementStale {
                reason: format!(
                    "proof bound '{rule_id}@{recorded_ver}' but in-force requirement is '{rule_id}@{}'",
                    effective.version_id
                ),
            });
        }
    }

    Ok(SidecarProofStatus::Applicable {
        proof_ref: format!(
            "proof:{}:validated_commit:{}",
            receipt.task_id, record.record_digest
        ),
        candidate_sha: candidate_sha.to_string(),
        record_id: record_id.to_string(),
        record_digest: record_digest.to_string(),
    })
}

/// Evaluate whether a `HistoricalValidationProof` is currently applicable for completing
/// a task on a sidecar repository (checks revocation/supersession and any in-force or
/// pinned binding requirement version) (#2781).
pub(crate) fn check_sidecar_proof_applicable_for_completion(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    proof: &HistoricalValidationProof,
    task_tags: &[String],
    proof_requirement_version: Option<(&str, &str)>,
) -> Result<Option<(String, String)>, DecapodError> {
    let events = sidecar.list_validation_history_events_local()?;
    if let Some(disposed) =
        check_sidecar_disposition(&events, proof.record_id(), proof.record_digest())
    {
        return match disposed {
            SidecarProofStatus::Revoked { reason } => Err(invalid(format!(
                "VALIDATION_HISTORY_REVOKED: canonical validation proof was revoked ({reason})"
            ))),
            SidecarProofStatus::Superseded { reason } => Err(invalid(format!(
                "VALIDATION_HISTORY_SUPERSEDED: canonical validation proof was superseded ({reason})"
            ))),
            _ => Err(invalid(
                "canonical validation proof is no longer applicable",
            )),
        };
    }

    let Some(selector) = super::state_backend::TaskRequirementSelector::from_tags(task_tags) else {
        return Ok(None);
    };
    match selector {
        super::state_backend::TaskRequirementSelector::PinnedVersion {
            rule_id,
            version_id,
        } => {
            if let Some((bound_rule, bound_ver)) = proof_requirement_version
                && (bound_rule != rule_id || bound_ver != version_id)
            {
                return Err(invalid(format!(
                    "VALIDATION_HISTORY_REQUIREMENT_MISMATCH: proof bound '{bound_rule}@{bound_ver}', not pinned '{rule_id}@{version_id}'"
                )));
            }
            Ok(Some((rule_id, version_id)))
        }
        super::state_backend::TaskRequirementSelector::InForceRule { rule_id } => {
            let effective = sidecar
                .effective_requirement_version_local(&rule_id)?
                .ok_or_else(|| {
                    invalid(format!(
                        "VALIDATION_HISTORY_REQUIREMENT_UNKNOWN: in-force requirement '{rule_id}' has no active effective version"
                    ))
                })?;
            let (bound_rule, bound_ver) = proof_requirement_version.ok_or_else(|| {
                invalid(format!(
                    "VALIDATION_HISTORY_REQUIREMENT_UNBOUND: proof does not bind in-force requirement '{rule_id}@{}'",
                    effective.version_id
                ))
            })?;
            if bound_rule != rule_id || bound_ver != effective.version_id {
                return Err(invalid(format!(
                    "VALIDATION_HISTORY_REQUIREMENT_SUPERSEDED: proof bound '{bound_rule}@{bound_ver}', but in-force requirement is '{rule_id}@{}'; reverting wording alone does not revive prior approvals",
                    effective.version_id
                )));
            }
            Ok(Some((rule_id, effective.version_id)))
        }
    }
}

/// Resolve canonical repository identity for a project root when available (best-effort
/// helper used by sidecar read projections so foreign-repo proofs are always rejected).
pub(crate) fn canonical_repository_identity_opt(root: &Path) -> Option<String> {
    repository_identity(root).ok().map(|r| r.canonical_name)
}

/// Publish success only after complete proof, stable source binding and exact
/// task revision have all been rechecked. A write failure must revoke the live
/// report's success at the caller; no partial canonical record is published.
pub(crate) fn finish_archive(
    store: &Store,
    root: &Path,
    binding: &ValidationBinding,
    report: &ValidationReport,
) -> Result<(), DecapodError> {
    if !report.ready {
        if let Some(subject) = &binding.workunit_subject
            && matches!(
                report.scope,
                validation_runtime::READINESS_SCOPE
                    | super::repository_profile::READINESS_SCOPE
                    | super::repository_profile::LOCAL_GIT_READINESS_SCOPE
            )
        {
            let current = capture_task_binding_inner(store, root, false)?
                .ok_or_else(|| invalid("current task authority is unavailable"))?;
            if !binding.matches_custody_authority(&current, false) {
                return Err(invalid(
                    "task, custody or validation context changed during validation",
                ));
            }
            verify_task_binding_current(store, &binding.task, &current.task)?;
            super::workunit::invalidate_current_validation(root, &binding.task, subject)?;
        }
        return Ok(());
    }
    require_local(store, root)?;
    if !report.proof_ready || !report.blockers.is_empty() {
        return Err(invalid("successful report lacks complete proof"));
    }
    let proof = report
        .completed_evidence
        .as_ref()
        .ok_or_else(|| invalid("live runtime completion is missing"))?;
    proof.verify()?;
    let path = report
        .evidence_path
        .as_ref()
        .ok_or_else(|| invalid("runtime evidence directory is missing"))?;
    let diagnostic: CompletedReadinessEvidence =
        serde_json::from_slice(&read_bounded(path, &path.join(PROOF_FILE))?).map_err(invalid)?;
    if digest(&diagnostic)? != digest(proof)? {
        return Err(invalid("runtime evidence changed before durable append"));
    }
    let (governance_digest, trajectory_digest, _) = governance(root)?;
    if proof.material.repository != binding.repository
        || proof.material.head_revision != binding.candidate_sha
        || proof.governance_digest != binding.governance_digest
        || proof.trajectory_digest != binding.trajectory_digest
        || (proof.laya.mode != laya_readiness::Mode::Disabled
            && proof.laya.binding.trajectory_run_id != binding.trajectory_run_id)
        || report.scope != proof.scope
        || digest(&report.laya_readiness)? != digest(&Some(&proof.laya))?
        || governance_digest != binding.governance_digest
        || trajectory_digest != binding.trajectory_digest
        || git_text(root, &["rev-parse", "--verify", "HEAD^{commit}"])? != binding.candidate_sha
        || repository_identity(root)?.canonical_name != binding.repository
        || validation_epoch::active_validation_epoch_bounded(root)? != binding.epoch
    {
        return Err(invalid(
            "candidate, governance, repository, or epoch changed during validation",
        ));
    }
    if binding.workunit_subject
        != super::workunit::capture_validation_subject(root, &binding.task.task_id)?
    {
        return Err(invalid("workunit changed during full validation"));
    }
    let mut archived = proof.clone();
    archived.verify_observed_authority(root)?;
    if binding.workunit_subject.is_some() {
        archived
            .current_inputs
            .as_ref()
            .ok_or_else(|| invalid("workunit lacks observed current-proof inputs"))?
            .verify_current(root, &archived.material)?;
    } else {
        // Non-workunit history retains its existing bounded representation.
        // A later workunit cannot borrow that observation without fresh proof.
        archived.current_inputs = None;
    }
    let mut record = CompletionRecord {
        schema: SCHEMA.into(),
        result: "success".into(),
        event_id: proof.invocation_id.clone(),
        event_type: EVENT_TYPE.into(),
        ts: super::time::now_epoch_z(),
        actor: binding.task.assignee.clone(),
        candidate_sha: binding.candidate_sha.clone(),
        task_binding: binding.task.clone(),
        validation_epoch: binding.epoch.clone(),
        proof: archived,
        workunit_subject: binding.workunit_subject.clone(),
        requirement_binding: binding.requirement_binding.clone(),
        record_digest: String::new(),
    };
    record.record_digest = record.calculated_digest()?;
    record.verify()?;
    if history_uses_sidecar(store, root)? {
        todo::check_validation_binding_state(&store.root, &binding.task, false)?;
        let current_req =
            todo::capture_requirement_binding_state(&store.root, &binding.task.task_id)?;
        if current_req != binding.requirement_binding {
            return Err(invalid(
                "VALIDATION_HISTORY_REQUIREMENT_CHANGED: binding requirement version changed during validation",
            ));
        }
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root)?;
        let payload_json = serde_json::to_string(&record).map_err(invalid)?;
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        return sidecar.append_validation_history_event(
            &record.event_id,
            &record.actor,
            &record.candidate_sha,
            EVENT_TYPE,
            &record.record_digest,
            &payload_json,
            now_secs,
        );
    }
    let event = serde_json::to_value(&record).map_err(invalid)?;
    DbBroker::new(&store.root).with_transaction(
        &events::canonical_db_path(&store.root),
        &record.actor,
        Some(&record.task_binding.task_id),
        "validation.history.complete",
        |conn| {
            todo::check_validation_binding_on_conn(conn, &binding.task, false)?;
            events::ensure_tables(conn)?;
            events::check_subject_append_capacity(
                conn,
                events::VERIFICATION,
                "commit",
                &record.candidate_sha,
                &event,
                MAX_RECORDS,
            )?;
            events::append_on_conn(conn, events::VERIFICATION, &event)?;
            Ok(())
        },
    )
}

/// Typed read of a canonical producer record. No public deserializer or import
/// constructor: history consumption always returns through the bounded journal.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct HistoricalValidationProof {
    #[serde(flatten)]
    record: CompletionRecord,
    #[serde(skip)]
    store_root: PathBuf,
}
impl HistoricalValidationProof {
    /// Read-only applicability projection. Historical evidence never becomes a
    /// live PublicationReadiness object, even when its current inputs match.
    pub(crate) fn diagnostic_summary(&self, root: &Path, offline: bool) -> Value {
        let source = &self.record.proof.material;
        let current = || -> Result<(), DecapodError> {
            let (governance, trajectory, _) = governance(root)?;
            self.record
                .proof
                .verify_current(source, &governance, &trajectory)?;
            if validation_epoch::active_validation_epoch_bounded(root)?
                != self.record.validation_epoch
            {
                return Err(invalid("diagnostic observed a changed validation epoch"));
            }
            self.record
                .proof
                .current_inputs
                .as_ref()
                .ok_or_else(|| invalid("no retained current input witness"))?
                .verify_current(root, source)?;
            let task = todo::capture_execution_custody(
                &self.store_root,
                &self.record.task_binding.task_id,
                &crate::current_agent_id(),
            )?;
            if task["revision"].as_i64() != Some(self.record.task_binding.revision)
                || task["lease_generation"].as_i64()
                    != Some(self.record.task_binding.lease_generation)
                || task["assignee"].as_str() != Some(self.record.task_binding.assignee.as_str())
            {
                return Err(invalid("diagnostic observed changed task custody"));
            }
            Ok(())
        };
        let status = if current().is_err() {
            "stale_or_unproven"
        } else if offline && !source.repository.starts_with("local-git:") {
            "historical_target_unverified"
        } else {
            "current_historical_inputs"
        };
        serde_json::json!({"status":status,"source":"canonical_full_validation_history",
            "record_id":self.record_id(),"record_digest":self.record_digest(),
            "candidate":source.head_revision,"accepted_base":source.accepted_base_revision,
            "configuration_digest":source.configuration_digest,"scope":self.record.proof.scope,
            "required_plan_digest":self.record.proof.expected_plan.digest().ok(),
            "publication_ready":false,"latest_provider_attempt":"requires_live_verification",
            "next_action":"Use workspace publish for live current-attempt validation and final readback; this diagnostic does not recreate admission"})
    }

    pub(crate) fn task_binding(&self) -> &HistoricalTaskBinding {
        &self.record.task_binding
    }
    pub(crate) fn candidate_sha(&self) -> &str {
        &self.record.candidate_sha
    }
    pub(crate) fn accepted_base(&self) -> &str {
        &self.record.proof.material.accepted_base_revision
    }
    pub(crate) fn record_id(&self) -> &str {
        &self.record.event_id
    }
    pub(crate) fn record_digest(&self) -> &str {
        &self.record.record_digest
    }
    pub(crate) fn validation_epoch(&self) -> &ValidationEpochMetadata {
        &self.record.validation_epoch
    }
    pub(crate) fn repository(&self) -> &str {
        &self.record.proof.material.repository
    }
    pub(crate) fn requirement_binding(&self) -> Option<(&str, &str)> {
        self.record
            .requirement_binding
            .as_ref()
            .map(|(rule_id, version_id)| (rule_id.as_str(), version_id.as_str()))
    }
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn target_scope(&self) -> Option<&TargetProofScope> {
        self.record.proof.target_scope()
    }
    pub(crate) fn check_integration_witness(
        &self,
        root: &Path,
        witness: &IntegrationWitness,
    ) -> Result<(), DecapodError> {
        let material = &self.record.proof.material;
        if witness.candidate_sha != self.candidate_sha()
            || witness.accepted_base != self.accepted_base()
            || witness.repository != material.repository
            || witness.base_branch != material.base_branch
        {
            return Err(invalid(
                "integration witness is bound to different proof material or accepted branch",
            ));
        }
        witness.recheck_local(root)
    }
    pub(crate) fn recheck_on_conn(&self, conn: &Connection) -> Result<(), DecapodError> {
        let event = events::query_subject_event_on_conn(
            conn,
            events::VERIFICATION,
            "commit",
            self.candidate_sha(),
            self.record_id(),
        )?
        .ok_or_else(|| invalid("original canonical completion record is missing"))?;
        let record = decode(&event)?;
        if record.record_digest != self.record.record_digest {
            return Err(invalid("original canonical completion record changed"));
        }
        Ok(())
    }
}
fn decode(event: &events::StoredEvent) -> Result<CompletionRecord, DecapodError> {
    let record: CompletionRecord =
        serde_json::from_value(event.payload.clone()).map_err(invalid)?;
    record.verify()?;
    if event.stream != events::VERIFICATION
        || event.event_id != record.event_id
        || event.event_type != record.event_type
        || event.ts != record.ts
        || event.actor != record.actor
    {
        return Err(invalid(
            "canonical event envelope disagrees with its completion record",
        ));
    }
    Ok(record)
}

fn is_target_scoped_record(record: &CompletionRecord) -> bool {
    record.proof.target_scope.is_some()
        || matches!(
            record.proof.scope.as_str(),
            super::repository_profile::TARGET_READINESS_SCOPE
                | super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE
        )
}

fn target_only_message(target: &str) -> String {
    format!(
        "TARGET_SCOPED_PROOF_REJECTED: recorded validation for deployment target {target:?} cannot satisfy full-repository readiness. Run unscoped `decapod validate` for full-repository proof before PR publication or VERIFIED promotion."
    )
}

enum FullHistoryLookup {
    Full(Box<HistoricalValidationProof>),
    TargetOnly(String),
}

impl FullHistoryLookup {
    fn require_full(self) -> Result<HistoricalValidationProof, DecapodError> {
        match self {
            Self::Full(proof) => Ok(*proof),
            Self::TargetOnly(target) => Err(invalid(target_only_message(&target))),
        }
    }
}

fn lookup_inner(
    root: &Path,
    store: &Store,
    sha: &str,
    id: Option<&str>,
) -> Result<FullHistoryLookup, DecapodError> {
    require_sha(sha)?;
    require_local(store, root)?;
    let repository = repository_identity(root)?.canonical_name;
    if history_uses_sidecar(store, root)? {
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root)?;
        let events = sidecar.list_validation_history_events()?;
        let record = if let Some(id) = id {
            let ev = events
                .iter()
                .find(|ev| {
                    ev.op == EVENT_TYPE
                        && ev.event_id == id
                        && ev.subject_id.as_deref() == Some(sha)
                })
                .ok_or_else(|| {
                    invalid("no canonical full validation proof was recorded for this commit")
                })?;
            decode_sidecar_completion_record(ev)?
        } else {
            let mut binding: Option<HistoricalTaskBinding> = None;
            let mut selected = None;
            let mut target_only = None;
            for ev in events
                .iter()
                .filter(|ev| ev.op == EVENT_TYPE && ev.subject_id.as_deref() == Some(sha))
            {
                let record = decode_sidecar_completion_record(ev)?;
                if record.candidate_sha != sha || record.proof.material.repository != repository {
                    return Err(invalid(
                        "subject journal contains another commit or repository",
                    ));
                }
                if let Some(scope) = record.proof.target_scope() {
                    target_only = Some(scope.target.clone());
                    continue;
                }
                if let Some(previous) = &binding {
                    let next = &record.task_binding;
                    if previous.task_id != next.task_id
                        || previous.contract_digest != next.contract_digest
                        || previous.assignee != next.assignee
                        || previous.lease_generation != next.lease_generation
                    {
                        return Err(invalid(
                            "commit has successful records for different task contracts or custody; select the original record explicitly",
                        ));
                    }
                }
                binding = Some(record.task_binding.clone());
                selected = Some(record);
            }
            match (selected, target_only) {
                (Some(record), _) => record,
                (None, Some(target)) => return Ok(FullHistoryLookup::TargetOnly(target)),
                (None, None) => {
                    return Err(invalid(
                        "no canonical full validation proof was recorded for this commit",
                    ));
                }
            }
        };
        if record.candidate_sha != sha || record.proof.material.repository != repository {
            return Err(invalid(
                "historical proof belongs to a different commit or repository",
            ));
        }
        if let Some(scope) = record.proof.target_scope() {
            return Ok(FullHistoryLookup::TargetOnly(scope.target.clone()));
        }
        return Ok(FullHistoryLookup::Full(Box::new(
            HistoricalValidationProof {
                record,
                store_root: store.root.clone(),
            },
        )));
    }
    let path = events::canonical_db_path(&store.root);
    if !path.is_file() {
        return Err(invalid(
            "no canonical full validation proof was recorded for this commit",
        ));
    }
    let conn = db::db_connect_for_validate(&path.to_string_lossy())?;
    let record = if let Some(id) = id {
        let event =
            events::query_subject_event_on_conn(&conn, events::VERIFICATION, "commit", sha, id)?
                .ok_or_else(|| {
                    invalid("no canonical full validation proof was recorded for this commit")
                })?;
        decode(&event)?
    } else {
        let history =
            events::query_subject_on_conn(&conn, events::VERIFICATION, "commit", sha, MAX_RECORDS)?;
        let mut binding: Option<HistoricalTaskBinding> = None;
        let mut selected = None;
        let mut target_only = None;
        for event in &history {
            let record = decode(event)?;
            if record.candidate_sha != sha || record.proof.material.repository != repository {
                return Err(invalid(
                    "subject journal contains another commit or repository",
                ));
            }
            if let Some(scope) = record.proof.target_scope() {
                target_only = Some(scope.target.clone());
                continue;
            }
            if let Some(previous) = &binding {
                let next = &record.task_binding;
                if previous.task_id != next.task_id
                    || previous.contract_digest != next.contract_digest
                    || previous.assignee != next.assignee
                    || previous.lease_generation != next.lease_generation
                {
                    return Err(invalid(
                        "commit has successful records for different task contracts or custody; select the original record explicitly",
                    ));
                }
            }
            binding = Some(record.task_binding.clone());
            selected = Some(record);
        }
        match (selected, target_only) {
            (Some(record), _) => record,
            (None, Some(target)) => return Ok(FullHistoryLookup::TargetOnly(target)),
            (None, None) => {
                return Err(invalid(
                    "no canonical full validation proof was recorded for this commit",
                ));
            }
        }
    };
    if record.candidate_sha != sha || record.proof.material.repository != repository {
        return Err(invalid(
            "historical proof belongs to a different commit or repository",
        ));
    }
    if let Some(scope) = record.proof.target_scope() {
        return Ok(FullHistoryLookup::TargetOnly(scope.target.clone()));
    }
    Ok(FullHistoryLookup::Full(Box::new(
        HistoricalValidationProof {
            record,
            store_root: store.root.clone(),
        },
    )))
}

/// A diagnostic only. Full validation still decides whether publication or
/// replay can proceed, and unavailable history cannot hide its failure.
pub(crate) fn current_target_only_diagnostic(root: &Path, store: &Store) -> Option<String> {
    let head = git_text(root, &["rev-parse", "--verify", "HEAD^{commit}"]).ok()?;
    match lookup_inner(root, store, &head, None).ok()? {
        FullHistoryLookup::TargetOnly(target) => Some(target_only_message(&target)),
        FullHistoryLookup::Full(_) => None,
    }
}
pub(crate) fn lookup(
    root: &Path,
    store: &Store,
    sha: &str,
) -> Result<HistoricalValidationProof, DecapodError> {
    lookup_inner(root, store, sha, None)?.require_full()
}
pub(crate) fn lookup_record(
    root: &Path,
    store: &Store,
    sha: &str,
    record_id: &str,
) -> Result<HistoricalValidationProof, DecapodError> {
    lookup_inner(root, store, sha, Some(record_id))?.require_full()
}

/// Look up historical proof for an exact candidate SHA and deployment target.
/// Full-repository records or records for other deployment targets are rejected.
/// On sidecar-backed repositories, reads from `refs/decapod/governance/verification`
/// preserving deterministic total order and disposition/revocation filtering (#2868).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn lookup_for_target(
    root: &Path,
    store: &Store,
    sha: &str,
    target: &str,
) -> Result<HistoricalValidationProof, DecapodError> {
    require_sha(sha)?;
    require_local(store, root)?;
    let repository = repository_identity(root)?.canonical_name;
    if history_uses_sidecar(store, root)? {
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root).map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification history is unavailable ({err})"
            ))
        })?;
        let events = sidecar.list_validation_history_events().map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification stream could not be read ({err})"
            ))
        })?;
        let mut selected = None;
        let mut disposed_reason: Option<SidecarProofStatus> = None;
        for ev in events
            .iter()
            .filter(|ev| ev.op == EVENT_TYPE && ev.subject_id.as_deref() == Some(sha))
        {
            let record = decode_sidecar_completion_record(ev)?;
            if record.candidate_sha != sha || record.proof.material.repository != repository {
                return Err(invalid(
                    "subject journal contains another commit or repository",
                ));
            }
            if record
                .proof
                .target_scope
                .as_ref()
                .is_some_and(|scope| scope.target == target)
            {
                if let Some(disposed) =
                    check_sidecar_disposition(&events, &record.event_id, &record.record_digest)
                {
                    disposed_reason = Some(disposed);
                    continue;
                }
                selected = Some(record);
            }
        }
        return Ok(HistoricalValidationProof {
            record: selected.ok_or_else(|| match disposed_reason {
                Some(SidecarProofStatus::Revoked { reason }) => invalid(format!(
                    "VALIDATION_HISTORY_REVOKED (TARGET_SCOPED_PROOF_REVOKED): target-scoped proof for {sha} ({target:?}) was revoked ({reason})"
                )),
                Some(SidecarProofStatus::Superseded { reason }) => invalid(format!(
                    "VALIDATION_HISTORY_SUPERSEDED (TARGET_SCOPED_PROOF_SUPERSEDED): target-scoped proof for {sha} ({target:?}) was superseded ({reason})"
                )),
                _ => invalid(format!(
                    "TARGET_SCOPED_PROOF_MISSING: no validation record for candidate {sha} and deployment target {target:?}"
                )),
            })?,
            store_root: store.root.clone(),
        });
    }
    let path = events::canonical_db_path(&store.root);
    if !path.is_file() {
        return Err(invalid(
            "TARGET_SCOPED_PROOF_MISSING: no canonical validation proof was recorded for this commit",
        ));
    }
    let conn = db::db_connect_for_validate(&path.to_string_lossy())?;
    let history =
        events::query_subject_on_conn(&conn, events::VERIFICATION, "commit", sha, MAX_RECORDS)?;
    let mut selected = None;
    for event in &history {
        let record = decode(event)?;
        if record.candidate_sha != sha || record.proof.material.repository != repository {
            return Err(invalid(
                "subject journal contains another commit or repository",
            ));
        }
        if record
            .proof
            .target_scope
            .as_ref()
            .is_some_and(|scope| scope.target == target)
        {
            selected = Some(record);
        }
    }
    Ok(HistoricalValidationProof {
        record: selected.ok_or_else(|| {
            invalid(format!(
                "TARGET_SCOPED_PROOF_MISSING: no validation record for candidate {sha} and deployment target {target:?}"
            ))
        })?,
        store_root: store.root.clone(),
    })
}

/// Find a full recorded candidate whose original task custody still passes
/// journal replay. This is advisory; completion also verifies integration.
pub(crate) fn latest_candidate_for_task(store: &Store, task_id: &str) -> Option<String> {
    if super::state_runtime::is_state_store_root(&store.root) {
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root).ok()?;
        let events = sidecar.list_validation_history_events_local().ok()?;
        let candidate = events
            .iter()
            .rev()
            .take(256)
            .filter(|ev| ev.op == EVENT_TYPE)
            .filter_map(|ev| decode_sidecar_completion_record(ev).ok())
            .find(|record| {
                record.task_binding.task_id == task_id
                    && !is_target_scoped_record(record)
                    && check_sidecar_disposition(&events, &record.event_id, &record.record_digest)
                        .is_none()
                    && todo::check_validation_binding_state(&store.root, &record.task_binding, true)
                        .is_ok()
            });
        return candidate.map(|record| record.candidate_sha);
    }
    let path = events::canonical_db_path(&store.root);
    if !path.is_file() {
        return None;
    }
    DbBroker::new(&store.root)
        .with_conn(
            &path,
            "decapod",
            None,
            "verify.history.candidate_hint",
            |conn| {
                let history = events::query_all_on_conn(conn, events::VERIFICATION)?;
                let candidate = history
                    .iter()
                    .rev()
                    .take(256)
                    .filter(|event| {
                        event.event_type == EVENT_TYPE
                            && event
                                .payload
                                .pointer("/task_binding/task_id")
                                .and_then(Value::as_str)
                                == Some(task_id)
                    })
                    .filter_map(|event| decode(event).ok())
                    .find(|record| {
                        !is_target_scoped_record(record)
                            && todo::check_validation_binding_on_conn(
                                conn,
                                &record.task_binding,
                                true,
                            )
                            .is_ok()
                    });
                Ok(candidate.map(|record| record.candidate_sha))
            },
        )
        .ok()
        .flatten()
}

/// Find a full recorded candidate whose original task custody still passes
/// journal replay and is locally observable as an ancestor of its recorded
/// accepted base branch (used for offline remediation hints; completion still
/// performs full integration verification).
pub(crate) fn latest_integrated_candidate_for_task(
    repo_root: &Path,
    store: &Store,
    task_id: &str,
) -> Option<String> {
    let candidates: Vec<(String, String)> =
        if super::state_runtime::is_state_store_root(&store.root) {
            let sidecar = super::state_runtime::open_sidecar_for_store(&store.root).ok()?;
            let events = sidecar.list_validation_history_events_local().ok()?;
            events
                .iter()
                .rev()
                .take(256)
                .filter(|ev| ev.op == EVENT_TYPE)
                .filter_map(|ev| decode_sidecar_completion_record(ev).ok())
                .filter(|record| {
                    record.task_binding.task_id == task_id
                        && !is_target_scoped_record(record)
                        && check_sidecar_disposition(
                            &events,
                            &record.event_id,
                            &record.record_digest,
                        )
                        .is_none()
                        && todo::check_validation_binding_state(
                            &store.root,
                            &record.task_binding,
                            true,
                        )
                        .is_ok()
                })
                .map(|record| (record.candidate_sha, record.proof.material.base_branch))
                .collect()
        } else {
            let path = events::canonical_db_path(&store.root);
            if !path.is_file() {
                return None;
            }
            DbBroker::new(&store.root)
                .with_conn(
                    &path,
                    "decapod",
                    None,
                    "verify.history.integrated_candidate_hint",
                    |conn| {
                        let history = events::query_all_on_conn(conn, events::VERIFICATION)?;
                        let records = history
                            .iter()
                            .rev()
                            .take(256)
                            .filter(|event| {
                                event.event_type == EVENT_TYPE
                                    && event
                                        .payload
                                        .pointer("/task_binding/task_id")
                                        .and_then(Value::as_str)
                                        == Some(task_id)
                            })
                            .filter_map(|event| decode(event).ok())
                            .filter(|record| {
                                !is_target_scoped_record(record)
                                    && todo::check_validation_binding_on_conn(
                                        conn,
                                        &record.task_binding,
                                        true,
                                    )
                                    .is_ok()
                            })
                            .map(|record| (record.candidate_sha, record.proof.material.base_branch))
                            .collect();
                        Ok(records)
                    },
                )
                .ok()?
        };
    for (candidate_sha, base_branch) in candidates {
        let base_refs = [
            format!("refs/remotes/origin/{base_branch}"),
            format!("refs/heads/{base_branch}"),
        ];
        for base_ref in base_refs {
            let valid_ref = git_output(repo_root, &["check-ref-format", &base_ref])
                .map(|out| out.status.success())
                .unwrap_or(false);
            if !valid_ref {
                continue;
            }
            if git_output(
                repo_root,
                &["merge-base", "--is-ancestor", &candidate_sha, &base_ref],
            )
            .map(|out| out.status.success())
            .unwrap_or(false)
            {
                return Some(candidate_sha);
            }
        }
    }
    None
}

/// Current custody is an exact selector, never permission to borrow a prior
/// owner's result. Generic historical lookup deliberately remains ambiguous.
/// On sidecar-backed repositories, reads from `refs/decapod/governance/verification`
/// preserving deterministic total order and disposition/revocation filtering (#2868).
fn lookup_current_workunit(
    root: &Path,
    store: &Store,
    binding: &ValidationBinding,
) -> Result<HistoricalValidationProof, DecapodError> {
    require_sha(&binding.candidate_sha)?;
    require_local(store, root)?;
    if history_uses_sidecar(store, root)? {
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root).map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification history is unavailable ({err})"
            ))
        })?;
        let events = sidecar.list_validation_history_events().map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification stream could not be read ({err})"
            ))
        })?;
        let matching_commit: Vec<_> = events
            .iter()
            .filter(|ev| {
                ev.op == EVENT_TYPE
                    && ev.subject_id.as_deref() == Some(binding.candidate_sha.as_str())
            })
            .collect();
        if matching_commit.is_empty() {
            return Err(invalid(
                "no canonical full validation proof was recorded for this commit",
            ));
        }
        let mut selected = None;
        let mut target_only = None;
        let mut disposed_reason: Option<SidecarProofStatus> = None;
        for ev in matching_commit {
            let record = decode_sidecar_completion_record(ev)?;
            if record.candidate_sha != binding.candidate_sha
                || record.proof.material.repository != binding.repository
            {
                return Err(invalid(
                    "subject journal contains another commit or repository",
                ));
            }
            let task_matches = if record.task_binding == binding.task {
                true
            } else if record.task_binding.same_custody_authority(&binding.task) {
                todo::check_validation_binding_state(&store.root, &record.task_binding, false)
                    .is_ok()
            } else {
                false
            };
            if !task_matches || record.requirement_binding != binding.requirement_binding {
                continue;
            }
            if let Some(disposed) =
                check_sidecar_disposition(&events, &record.event_id, &record.record_digest)
            {
                if record.proof.target_scope().is_none() || disposed_reason.is_none() {
                    disposed_reason = Some(disposed);
                }
                continue;
            }
            if let Some(scope) = record.proof.target_scope() {
                target_only = Some(scope.target.clone());
            } else {
                selected = Some(record);
            }
        }
        return Ok(HistoricalValidationProof {
            record: selected.ok_or_else(|| match (disposed_reason, target_only) {
                (Some(SidecarProofStatus::Revoked { reason }), _) => invalid(format!(
                    "VALIDATION_HISTORY_REVOKED (WORKUNIT_PROOF_REVOKED): workunit proof was revoked ({reason}); obtain fresh full validation"
                )),
                (Some(SidecarProofStatus::Superseded { reason }), _) => invalid(format!(
                    "VALIDATION_HISTORY_SUPERSEDED (WORKUNIT_PROOF_SUPERSEDED): workunit proof was superseded ({reason}); obtain fresh full validation"
                )),
                (_, Some(target)) => invalid(target_only_message(&target)),
                (_, None) => invalid(
                    "WORKUNIT_PROOF_STALE: no successful full validation for current task and custody; obtain fresh full validation",
                ),
            })?,
            store_root: store.root.clone(),
        });
    }
    let path = events::canonical_db_path(&store.root);
    if !path.is_file() {
        return Err(invalid(
            "no canonical full validation proof was recorded for this commit",
        ));
    }
    let conn = db::db_connect_for_validate(&path.to_string_lossy())?;
    let history = events::query_subject_on_conn(
        &conn,
        events::VERIFICATION,
        "commit",
        &binding.candidate_sha,
        MAX_RECORDS,
    )?;
    if history.is_empty() {
        return Err(invalid(
            "no canonical full validation proof was recorded for this commit",
        ));
    }
    let mut selected = None;
    let mut target_only = None;
    for event in &history {
        let record = decode(event)?;
        if record.candidate_sha != binding.candidate_sha
            || record.proof.material.repository != binding.repository
        {
            return Err(invalid(
                "subject journal contains another commit or repository",
            ));
        }
        let task_matches = if record.task_binding == binding.task {
            true
        } else if record.task_binding.same_custody_authority(&binding.task) {
            todo::check_validation_binding_on_conn(&conn, &record.task_binding, false).is_ok()
        } else {
            false
        };
        if !task_matches {
            continue;
        }
        if let Some(scope) = record.proof.target_scope() {
            target_only = Some(scope.target.clone());
        } else {
            selected = Some(record);
        }
    }
    Ok(HistoricalValidationProof {
        record: selected.ok_or_else(|| match target_only {
            Some(target) => invalid(target_only_message(&target)),
            None => invalid(
                "WORKUNIT_PROOF_STALE: no successful full validation for current task and custody; obtain fresh full validation",
            ),
        })?,
        store_root: store.root.clone(),
    })
}

/// Accepted policy governing narrow release exemptions without forcing unrelated
/// governance document rewrites (#2868).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseExemptionPolicy {
    pub(crate) policy_revision: String,
    pub(crate) exemption_rule_id: String,
    pub(crate) allowed_exemption_paths: std::collections::BTreeSet<String>,
    pub(crate) require_authorized_release_actor: String,
    pub(crate) allow_byte_identical_governance_carryover: bool,
}

/// Candidate transition metadata evaluated against `ReleaseExemptionPolicy` (#2868).
/// A superficially identical PR/commit label NEVER authorizes an exemption on its own.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseTransitionClaim {
    pub(crate) label: String,
    pub(crate) actor: String,
    pub(crate) changed_paths: std::collections::BTreeSet<String>,
    pub(crate) independently_verified_base_sha: Option<String>,
}

/// Target verification disposition separating verified receipts, explicitly
/// authorized policy exemptions, missing/revoked/superseded records, demonstrated
/// check failures, and unavailable sidecar history (#2868).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TargetVerificationStatus {
    Verified {
        candidate_sha: String,
        record_id: String,
        record_digest: String,
    },
    AuthorizedExemption {
        policy_revision: String,
        exemption_rule_id: String,
        reason: String,
    },
    Missing,
    Revoked {
        reason: String,
    },
    Superseded {
        reason: String,
    },
    DemonstratedFailed {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

fn normalize_exemption_rel_path(raw: &str) -> Option<String> {
    let mut trimmed = raw.trim();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    (!trimmed.is_empty() && !trimmed.contains('\0')).then(|| trimmed.to_string())
}

/// Resolve current verification status for an exact target SHA and deployment target
/// without inferring proof from a byte-identical tracked `.decapod/governance.json` (#2868).
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_target_verification_status(
    root: &Path,
    store: &Store,
    sha: &str,
    target: &str,
    demonstrated_failure: Option<&str>,
    exemption_policy: Option<&ReleaseExemptionPolicy>,
    transition_claim: Option<&ReleaseTransitionClaim>,
) -> TargetVerificationStatus {
    if let Some(reason) = demonstrated_failure {
        return TargetVerificationStatus::DemonstratedFailed {
            reason: reason.to_string(),
        };
    }
    if let Err(err) = require_sha(sha) {
        return TargetVerificationStatus::Unavailable {
            reason: format!("INVALID_CANDIDATE_SHA: {err}"),
        };
    }
    match lookup_for_target(root, store, sha, target) {
        Ok(proof) => TargetVerificationStatus::Verified {
            candidate_sha: proof.candidate_sha().to_string(),
            record_id: proof.record_id().to_string(),
            record_digest: proof.record_digest().to_string(),
        },
        Err(DecapodError::NotImplemented(reason)) => {
            TargetVerificationStatus::Unavailable { reason }
        }
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("VALIDATION_HISTORY_REVOKED") {
                return TargetVerificationStatus::Revoked { reason: msg };
            }
            if msg.contains("VALIDATION_HISTORY_SUPERSEDED") {
                return TargetVerificationStatus::Superseded { reason: msg };
            }
            // Any backend-unsupported, sidecar-unavailable, or integrity/digest tamper error
            // fails closed as Unavailable and NEVER falls through to Missing or AuthorizedExemption (#2868).
            if !msg.contains("TARGET_SCOPED_PROOF_MISSING") {
                return TargetVerificationStatus::Unavailable { reason: msg };
            }
            // Only an explicitly authorized policy exemption backed by actual Git ancestry and
            // actual `git diff --name-only base..sha` paths can exempt; self-claimed paths or
            // superficially identical labels are NEVER trusted (#2868).
            if let (Some(policy), Some(claim)) = (exemption_policy, transition_claim) {
                let allowed_paths_norm: Option<std::collections::BTreeSet<String>> = policy
                    .allowed_exemption_paths
                    .iter()
                    .map(|p| normalize_exemption_rel_path(p))
                    .collect();
                let policy_valid = policy.allow_byte_identical_governance_carryover
                    && !policy.policy_revision.trim().is_empty()
                    && !policy.exemption_rule_id.trim().is_empty()
                    && !policy.require_authorized_release_actor.trim().is_empty()
                    && allowed_paths_norm
                        .as_ref()
                        .is_some_and(|set| !set.is_empty());
                let actor_authorized = !claim.actor.trim().is_empty()
                    && claim.actor.trim() == policy.require_authorized_release_actor.trim();
                let claimed_paths_norm: Option<std::collections::BTreeSet<String>> = claim
                    .changed_paths
                    .iter()
                    .map(|p| normalize_exemption_rel_path(p))
                    .collect();
                let claimed_paths_allowed =
                    match (allowed_paths_norm.as_ref(), claimed_paths_norm.as_ref()) {
                        (Some(allowed), Some(claimed)) => {
                            !claimed.is_empty() && claimed.iter().all(|p| allowed.contains(p))
                        }
                        _ => false,
                    };
                let git_verified_exemption = if policy_valid
                    && actor_authorized
                    && claimed_paths_allowed
                {
                    let allowed_set = allowed_paths_norm.as_ref().unwrap();
                    let claimed_set = claimed_paths_norm.as_ref().unwrap();
                    claim
                        .independently_verified_base_sha
                        .as_deref()
                        .is_some_and(|base_sha| {
                            if require_sha(base_sha).is_err() || base_sha == sha {
                                return false;
                            }
                            if lookup_for_target(root, store, base_sha, target).is_err() {
                                return false;
                            }
                            let sha_exists =
                                git_output(root, &["cat-file", "-e", &format!("{sha}^{{commit}}")])
                                    .is_ok_and(|o| o.status.success());
                            let is_ancestor =
                                git_output(root, &["merge-base", "--is-ancestor", base_sha, sha])
                                    .is_ok_and(|o| o.status.success());
                            if !sha_exists || !is_ancestor {
                                return false;
                            }
                            let Ok(diff_out) = git_output(
                                root,
                                &["diff", "--name-only", &format!("{base_sha}..{sha}")],
                            ) else {
                                return false;
                            };
                            if !diff_out.status.success() {
                                return false;
                            }
                            let actual_paths: std::collections::BTreeSet<String> =
                                String::from_utf8_lossy(&diff_out.stdout)
                                    .lines()
                                    .map(str::trim)
                                    .filter(|l| !l.is_empty())
                                    .map(str::to_string)
                                    .collect();
                            !actual_paths.is_empty()
                                && actual_paths == *claimed_set
                                && actual_paths.iter().all(|p| allowed_set.contains(p))
                        })
                } else {
                    false
                };
                if git_verified_exemption {
                    return TargetVerificationStatus::AuthorizedExemption {
                        policy_revision: policy.policy_revision.clone(),
                        exemption_rule_id: policy.exemption_rule_id.clone(),
                        reason: format!(
                            "explicit accepted policy '{}' authorizes Git-verified release-only transition without forcing governance rewrite",
                            policy.exemption_rule_id
                        ),
                    };
                }
            }
            TargetVerificationStatus::Missing
        }
    }
}

/// Fence the canonical task/custody and producer reference in the same
/// transaction that accepts a VERIFIED workunit. No second connection, command
/// execution or agent-supplied success is trusted at this commit boundary.
pub(crate) fn check_workunit_append_on_conn(
    conn: &Connection,
    manifest: &super::workunit::WorkUnitManifest,
) -> Result<(), DecapodError> {
    let reference = manifest
        .validation_record
        .as_ref()
        .ok_or_else(|| invalid("WORKUNIT_PROOF_UNVERIFIABLE: no canonical reference"))?;
    require_sha(&reference.candidate_sha)?;
    let event = events::query_subject_event_on_conn(
        conn,
        events::VERIFICATION,
        "commit",
        &reference.candidate_sha,
        &reference.record_id,
    )?
    .ok_or_else(|| invalid("WORKUNIT_PROOF_UNVERIFIABLE: canonical record is missing"))?;
    let record = decode(&event)?;
    if is_target_scoped_record(&record)
        || record.record_digest != reference.record_digest
        || record.candidate_sha != reference.candidate_sha
        || record.task_binding.task_id != manifest.task_id
        || record.actor != crate::current_agent_id()
        || manifest.validation_epoch.as_ref() != Some(&record.validation_epoch)
        || record.workunit_subject.as_ref().is_none_or(|subject| {
            super::workunit::validation_contract_digest(manifest)
                .ok()
                .as_ref()
                != Some(&subject.contract_digest)
        })
    {
        return Err(invalid(
            "WORKUNIT_PROOF_UNVERIFIABLE: canonical task or observation binding differs",
        ));
    }
    todo::check_validation_binding_on_conn(conn, &record.task_binding, false)?;
    todo::ensure_task_full_validation_plan_on_conn(conn, &manifest.task_id)
}

/// Resolve an explicit `(candidate, record_id)` reference for the current workunit,
/// enforcing sidecar revocation/supersession disposition and `requirement_binding` (#2868).
fn lookup_current_workunit_record(
    root: &Path,
    store: &Store,
    binding: &ValidationBinding,
    candidate: &str,
    record_id: &str,
) -> Result<HistoricalValidationProof, DecapodError> {
    if candidate != binding.candidate_sha {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: reference belongs to another candidate",
        ));
    }
    let resolved = lookup_record(root, store, candidate, record_id)?;
    if history_uses_sidecar(store, root)? {
        let sidecar = super::state_runtime::open_sidecar_for_store(&store.root).map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification history is unavailable ({err})"
            ))
        })?;
        let events = sidecar.list_validation_history_events().map_err(|err| {
            invalid(format!(
                "VALIDATION_HISTORY_UNAVAILABLE: sidecar verification stream could not be read ({err})"
            ))
        })?;
        if let Some(disposed) = check_sidecar_disposition(
            &events,
            &resolved.record.event_id,
            &resolved.record.record_digest,
        ) {
            return Err(match disposed {
                SidecarProofStatus::Revoked { reason } => invalid(format!(
                    "VALIDATION_HISTORY_REVOKED (WORKUNIT_PROOF_REVOKED): workunit proof was revoked ({reason}); obtain fresh full validation"
                )),
                SidecarProofStatus::Superseded { reason } => invalid(format!(
                    "VALIDATION_HISTORY_SUPERSEDED (WORKUNIT_PROOF_SUPERSEDED): workunit proof was superseded ({reason}); obtain fresh full validation"
                )),
                other => invalid(format!(
                    "VALIDATION_HISTORY_UNAVAILABLE: workunit proof disposition is not applicable ({other:?})"
                )),
            });
        }
    }
    if resolved.record.requirement_binding != binding.requirement_binding {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: requirement binding changed after observed validation",
        ));
    }
    Ok(resolved)
}

/// Current workunit applicability comes only from the canonical full producer.
/// A reference selects a record; the caller cannot supply proof bytes or success.
pub(crate) fn current_workunit_proof(
    root: &Path,
    manifest: &super::workunit::WorkUnitManifest,
    reference: Option<(&str, &str)>,
) -> Result<HistoricalValidationProof, DecapodError> {
    ensure_full_validation_plan(&manifest.proof_plan)?;
    let store = Store {
        kind: super::store::StoreKind::Repo,
        root: super::store::find_governance_root(root).join(".decapod/data"),
    };
    let binding = capture_task_binding_inner(&store, root, false)?.ok_or_else(|| {
        invalid("WORKUNIT_PROOF_UNVERIFIABLE: no supported canonical local proof authority")
    })?;
    if binding.task.task_id != manifest.task_id
        || binding.task.assignee != crate::current_agent_id()
    {
        return Err(invalid(
            "WORKUNIT_PROOF_UNVERIFIABLE: current task or caller custody differs",
        ));
    }
    todo::ensure_task_full_validation_plan(&store.root, &manifest.task_id)?;
    let proof = if let Some((candidate, record)) = reference {
        lookup_current_workunit_record(root, &store, &binding, candidate, record)?
    } else {
        lookup_current_workunit(root, &store, &binding)?
    };
    let record = &proof.record;
    if !record.task_binding.same_custody_authority(&binding.task)
        || record.requirement_binding != binding.requirement_binding
        || record.validation_epoch != binding.epoch
        || record.proof.governance_digest != binding.governance_digest
        || record.proof.trajectory_digest != binding.trajectory_digest
        || record.proof.material.repository != binding.repository
    {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: task, custody, epoch, repository or accepted governance changed",
        ));
    }
    if record.task_binding != binding.task
        && let Err(err) = verify_task_binding_current(&store, &record.task_binding, &binding.task)
    {
        return Err(invalid(format!(
            "WORKUNIT_PROOF_STALE: task custody changed after observed validation; obtain fresh full validation ({err})"
        )));
    }
    let subject = record.workunit_subject.as_ref().ok_or_else(|| {
        invalid("WORKUNIT_PROOF_UNVERIFIABLE: historical declaration or prior validation did not observe this workunit; obtain fresh full validation")
    })?;
    if subject.contract_digest != super::workunit::validation_contract_digest(manifest)? {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: workunit intent, scope, requirements or references changed",
        ));
    }
    if manifest.status != super::workunit::WorkUnitStatus::Verified
        && super::workunit::capture_validation_subject(root, &manifest.task_id)?.as_ref()
            != Some(subject)
    {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: workunit manifest or journal generation changed after observed validation; obtain fresh full validation before promotion",
        ));
    }
    let execution = super::trajectory::capture_execution_binding(root, &manifest.task_id)?;
    if execution.intent_id != manifest.intent_ref
        || execution.head_revision != record.candidate_sha
        || execution.material_digest != record.proof.material.tree_digest
    {
        return Err(invalid(
            "WORKUNIT_PROOF_STALE: current execution binding differs from observed proof",
        ));
    }
    record
        .proof
        .current_inputs
        .as_ref()
        .ok_or_else(|| {
            invalid(
                "WORKUNIT_PROOF_UNVERIFIABLE: legacy record has no current tool/input provenance",
            )
        })?
        .verify_current(root, &record.proof.material)?;
    record.proof.verify_observed_authority(root)?;
    Ok(proof)
}

/// The accepted integration is distinct from the source candidate that ran the
/// suite. This witness never claims that accepted_sha itself was tested.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct IntegrationWitness {
    pub candidate_sha: String,
    pub accepted_sha: String,
    pub integration_sha: String,
    pub accepted_base: String,
    pub mode: String,
    pub repository: String,
    pub base_branch: String,
}
impl HistoricalValidationProof {
    /// Remote observation belongs before the task transaction. Authorization
    /// may consult the store; transaction-time rechecks only read Git objects.
    pub(crate) fn verify_integration(
        &self,
        root: &Path,
    ) -> Result<IntegrationWitness, DecapodError> {
        let repository = repository_identity(root)?;
        let material = &self.record.proof.material;
        if repository.canonical_name != material.repository {
            return Err(invalid("integration repository differs from proof"));
        }
        let branch_ref = format!("refs/heads/{}", material.base_branch);
        if !git_output(root, &["check-ref-format", &branch_ref])?
            .status
            .success()
        {
            return Err(invalid("accepted branch is not a valid Git ref"));
        }
        let program = crate::readiness_installed_tool(root, "git")?;
        external_action::authorize(
            &self.store_root,
            ExternalCapability::VcsRead,
            "validation.history.integration",
            &program.to_string_lossy(),
        )?;
        let remote = if let Some(local_root) = &repository.local_target_root {
            let resolved = workspace::resolve_canonical_local_target_oid(
                local_root,
                &program,
                &material.base_branch,
            )?;
            format!("{}\t{branch_ref}", resolved.oid)
        } else {
            accepted_target_for_repository(
                root,
                &self.store_root,
                &program,
                &repository,
                &branch_ref,
            )?
        };
        let lines: Vec<_> = remote.lines().collect();
        let (accepted_sha, returned_ref) = lines
            .first()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(|| invalid("accepted target lookup returned no exact branch"))?;
        require_sha(accepted_sha)?;
        if lines.len() != 1 || returned_ref != branch_ref {
            return Err(invalid("accepted target lookup was ambiguous"));
        }
        // Observation is read-only. Fetching is an explicit governed VCS action,
        // never an implicit run of repository-configured transport helpers.
        if !git_output(
            root,
            &["cat-file", "-e", &format!("{accepted_sha}^{{commit}}")],
        )?
        .status
        .success()
        {
            return Err(invalid(
                "accepted target objects are missing; fetch the accepted branch through the governed VCS path, then retry",
            ));
        }
        integration_for_target(root, material, accepted_sha)
    }
}

fn integration_for_target(
    root: &Path,
    material: &MaterialIdentity,
    accepted_sha: &str,
) -> Result<IntegrationWitness, DecapodError> {
    require_sha(accepted_sha)?;
    require_sha(&material.head_revision)?;
    require_sha(&material.accepted_base_revision)?;
    reject_history_overrides(root)?;
    if !ancestor(root, &material.accepted_base_revision, accepted_sha)? {
        return Err(invalid(
            "accepted history does not descend from the proof's accepted base",
        ));
    }
    let (mode, integration_sha) = if ancestor(root, &material.head_revision, accepted_sha)? {
        ("ancestor", material.head_revision.clone())
    } else {
        // Squash/rebase receipt reuse is conservative: an actual accepted
        // commit must contain the complete candidate tree. Patch similarity,
        // PR labels and a green provider wrapper do not establish equivalence.
        let candidate_tree = tree(root, &material.head_revision)?;
        let range = format!("{}..{accepted_sha}", material.accepted_base_revision);
        let commits = git_text(
            root,
            &[
                "log",
                "--first-parent",
                "--max-count=257",
                "--format=%H %T",
                &range,
            ],
        )?;
        let mut found = None;
        let mut count = 0;
        for row in commits.lines() {
            count += 1;
            if count > 256 {
                return Err(invalid(
                    "exact-tree integration was not found within the supported 256 accepted commits; historical completion cannot establish this squash/rebase relation",
                ));
            }
            let (commit, commit_tree) = row
                .split_once(' ')
                .ok_or_else(|| invalid("invalid accepted commit/tree observation"))?;
            require_sha(commit)?;
            require_sha(commit_tree)?;
            if commit_tree == candidate_tree {
                found = Some(commit.to_owned());
                break;
            }
        }
        ("equivalent_tree", found.ok_or_else(|| invalid("candidate is not in accepted history and no exact accepted candidate tree was found"))?)
    };
    let witness = IntegrationWitness {
        candidate_sha: material.head_revision.clone(),
        accepted_sha: accepted_sha.into(),
        integration_sha,
        accepted_base: material.accepted_base_revision.clone(),
        mode: mode.into(),
        repository: material.repository.clone(),
        base_branch: material.base_branch.clone(),
    };
    witness.recheck_local(root)?;
    Ok(witness)
}
impl IntegrationWitness {
    pub(crate) fn recheck_local(&self, root: &Path) -> Result<(), DecapodError> {
        for sha in [
            &self.candidate_sha,
            &self.accepted_sha,
            &self.integration_sha,
            &self.accepted_base,
        ] {
            require_sha(sha)?;
        }
        if !git_output(
            root,
            &[
                "check-ref-format",
                &format!("refs/heads/{}", self.base_branch),
            ],
        )?
        .status
        .success()
        {
            return Err(invalid(
                "integration witness contains an invalid accepted branch",
            ));
        }
        reject_history_overrides(root)?;
        if repository_identity(root)?.canonical_name != self.repository
            || !ancestor(root, &self.accepted_base, &self.accepted_sha)?
            || !ancestor(root, &self.integration_sha, &self.accepted_sha)?
        {
            return Err(invalid(
                "accepted integration witness no longer matches repository or history",
            ));
        }
        match self.mode.as_str() {
            "ancestor"
                if self.integration_sha == self.candidate_sha
                    && ancestor(root, &self.candidate_sha, &self.accepted_sha)? =>
            {
                Ok(())
            }
            "equivalent_tree"
                if ancestor(root, &self.accepted_base, &self.integration_sha)?
                    && tree(root, &self.candidate_sha)? == tree(root, &self.integration_sha)? =>
            {
                Ok(())
            }
            _ => Err(invalid(
                "accepted integration witness is not supported or no longer matches the candidate",
            )),
        }
    }
}
fn git_output(root: &Path, args: &[&str]) -> Result<Output, DecapodError> {
    let program = crate::readiness_installed_tool(root, "git")?;
    let capture = Command::new(program)
        .args([
            "--no-optional-locks",
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.allow=never",
            "-c",
            "submodule.recurse=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
        ])
        .args(args)
        .current_dir(root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_PROTOCOL_FROM_USER", "0")
        .bounded_capture(
            ProcessLimits {
                timeout: Duration::from_secs(30),
                max_output_bytes: 1024 * 1024,
            },
            &Cancellation::default(),
        )?;
    if capture.termination != Termination::Exited {
        return Err(invalid("bounded Git observation did not finish"));
    }
    Ok(capture.output)
}
fn accepted_target(program: &Path, remote: &str, branch_ref: &str) -> Result<String, DecapodError> {
    // No checkout configuration, URL rewriting, credential helpers, hooks or
    // inherited Git environment can influence this exact public HTTPS read.
    let scratch = tempfile::tempdir()?;
    let mut command = Command::new(program);
    command
        .current_dir(scratch.path())
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CEILING_DIRECTORIES", scratch.path())
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "http.followRedirects=false",
            "ls-remote",
            "--refs",
            "--exit-code",
            remote,
            branch_ref,
        ]);
    for name in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let capture = command.bounded_capture(
        ProcessLimits {
            timeout: Duration::from_secs(30),
            max_output_bytes: 4096,
        },
        &Cancellation::default(),
    )?;
    if capture.termination != Termination::Exited || !capture.output.status.success() {
        return Err(invalid(
            "accepted target is unavailable through the reviewed public HTTPS read; private-repository historical integration is not supported by this transport",
        ));
    }
    Ok(String::from_utf8(capture.output.stdout)
        .map_err(invalid)?
        .trim()
        .to_owned())
}

#[derive(Deserialize)]
struct GithubGitRefResponse {
    #[serde(rename = "ref")]
    ref_name: String,
    object: GithubGitRefObject,
}

#[derive(Deserialize)]
struct GithubGitRefObject {
    sha: String,
    #[serde(rename = "type")]
    object_type: String,
}

fn github_ref_api_endpoint(
    owner: &str,
    repository: &str,
    branch_ref: &str,
) -> Result<String, DecapodError> {
    let repo = super::snapshot_provider::Repository::new(owner, repository).map_err(invalid)?;
    let suffix = branch_ref
        .strip_prefix("refs/")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("accepted branch must start with refs/"))?;
    let encoded_segments: Vec<String> = suffix
        .split('/')
        .map(super::snapshot_provider::encode_path)
        .collect();
    Ok(format!(
        "{}/git/ref/{}",
        repo.api(),
        encoded_segments.join("/")
    ))
}

fn accepted_target_via_gh_runner(
    runner: &mut impl super::snapshot_provider::Runner,
    root: &Path,
    owner: &str,
    repository: &str,
    branch_ref: &str,
) -> Result<String, DecapodError> {
    let endpoint = github_ref_api_endpoint(owner, repository, branch_ref)?;
    let spec = super::snapshot_provider::CommandSpec {
        program: super::snapshot_provider::Program::Github,
        args: vec![
            "api".into(),
            "--hostname".into(),
            "github.com".into(),
            "--method".into(),
            "GET".into(),
            "--header".into(),
            "Accept: application/vnd.github+json".into(),
            endpoint.clone(),
        ],
        cwd: root.to_path_buf(),
        organization: None,
        provider_request: Some(super::snapshot_provider::ProviderRequest::GithubGet {
            path: endpoint,
        }),
    };
    let cancel = Cancellation::default();
    let budget = super::snapshot_provider::Budget::new(Duration::from_secs(30), 64 * 1024, &cancel)
        .map_err(invalid)?;
    let reply = runner
        .execute(&spec, &budget)
        .map_err(|_| invalid("authenticated GitHub CLI accepted target read did not complete"))?;
    if reply.exit_code != 0 {
        return Err(invalid(
            "authenticated GitHub CLI accepted target read failed",
        ));
    }
    let parsed: GithubGitRefResponse = serde_json::from_slice(&reply.stdout)
        .map_err(|_| invalid("authenticated GitHub CLI returned invalid branch ref payload"))?;
    if parsed.ref_name != branch_ref || parsed.object.object_type != "commit" {
        return Err(invalid(
            "authenticated GitHub CLI returned an unexpected ref or non-commit object",
        ));
    }
    require_sha(&parsed.object.sha)?;
    Ok(format!("{}\t{branch_ref}", parsed.object.sha))
}

fn accepted_target_authenticated_git(
    program: &Path,
    remote: &str,
    branch_ref: &str,
) -> Result<String, DecapodError> {
    // Isolate from checkout .git/config and hooks, but retain host-user
    // credential helper / environment lookups over strict non-redirect HTTPS.
    let scratch = tempfile::tempdir()?;
    let mut command = Command::new(program);
    command
        .current_dir(scratch.path())
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", scratch.path())
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "http.followRedirects=false",
            "ls-remote",
            "--refs",
            "--exit-code",
            remote,
            branch_ref,
        ]);
    for name in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "GIT_ASKPASS",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let capture = command.bounded_capture(
        ProcessLimits {
            timeout: Duration::from_secs(30),
            max_output_bytes: 4096,
        },
        &Cancellation::default(),
    )?;
    if capture.termination != Termination::Exited || !capture.output.status.success() {
        return Err(invalid(
            "isolated host-user authenticated Git accepted target read failed",
        ));
    }
    Ok(String::from_utf8(capture.output.stdout)
        .map_err(invalid)?
        .trim()
        .to_owned())
}

fn accepted_target_for_repository(
    root: &Path,
    store_root: &Path,
    program: &Path,
    repository: &workspace::ReadinessRepository,
    branch_ref: &str,
) -> Result<String, DecapodError> {
    if repository.delivery_tier == workspace::DeliveryTier::GitPublished {
        let allow_local_file = workspace::is_local_filesystem_remote_url(&repository.remote_url);
        return workspace::read_git_remote_ref_line(
            program,
            &repository.remote_url,
            branch_ref,
            allow_local_file,
        );
    }
    if let Ok(public) = accepted_target(program, &repository.remote_url, branch_ref) {
        return Ok(public);
    }
    if !repository.owner.is_empty()
        && !repository.repository.is_empty()
        && let Ok(gh_path) = crate::readiness_installed_tool(root, "gh")
    {
        let auth_store = store_root.to_path_buf();
        if let Ok(mut runner) = super::snapshot_provider::OfficialCli::new(
            program.to_path_buf(),
            gh_path,
            None,
            move |spec, executable| {
                let request = spec.authorize_provider_read()?;
                external_action::authorize_official_github_read(&auth_store, executable, &request)
                    .map_err(std::io::Error::other)
            },
        ) && let Ok(authenticated) = accepted_target_via_gh_runner(
            &mut runner,
            root,
            &repository.owner,
            &repository.repository,
            branch_ref,
        ) {
            return Ok(authenticated);
        }
    }
    if let Ok(authenticated) =
        accepted_target_authenticated_git(program, &repository.remote_url, branch_ref)
    {
        return Ok(authenticated);
    }
    Err(invalid(
        "accepted target is unavailable through reviewed public HTTPS and isolated host-user authenticated transport; check host GitHub CLI (`gh auth status`) or Git credentials and repository access (raw transport diagnostics are withheld to protect credentials)",
    ))
}
fn reject_history_overrides(root: &Path) -> Result<(), DecapodError> {
    // Git ancestry must describe object parents, never a mutable graft file.
    // Alternates can disappear after the transaction and cannot own this proof.
    // Resolve their common directory rather than --git-path: the isolated
    // reader deliberately redirects GIT_GRAFT_FILE to /dev/null. Both physical
    // metadata files belong to the common directory, including in worktrees.
    let output = git_output(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if !output.status.success() {
        return Err(invalid("Git common directory observation failed"));
    }
    let raw = String::from_utf8(output.stdout).map_err(invalid)?;
    // Directory names may end in whitespace; trim only Git's terminal LF.
    let common_dir = Path::new(
        raw.strip_suffix('\n')
            .ok_or_else(|| invalid("Git common directory output is incomplete"))?,
    );
    if !common_dir.is_absolute() {
        return Err(invalid("Git common directory is not an absolute path"));
    }
    for name in ["info/grafts", "objects/info/alternates"] {
        match std::fs::symlink_metadata(common_dir.join(name)) {
            Ok(_) => {
                return Err(invalid(
                    "historical integration does not support Git grafts or alternate object stores",
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
fn git_text(root: &Path, args: &[&str]) -> Result<String, DecapodError> {
    let output = git_output(root, args)?;
    if !output.status.success() {
        return Err(invalid(format!(
            "Git {} observation failed; ensure accepted commit objects are available",
            args.first().unwrap_or(&"read")
        )));
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(invalid)?
        .trim()
        .to_owned())
}
fn ancestor(root: &Path, before: &str, after: &str) -> Result<bool, DecapodError> {
    let output = git_output(root, &["merge-base", "--is-ancestor", before, after])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(invalid("accepted history is missing or unreadable")),
    }
}
fn tree(root: &Path, commit: &str) -> Result<String, DecapodError> {
    let value = git_text(
        root,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
    )?;
    require_sha(&value)?;
    Ok(value)
}

/// Real complete-suite fixtures for task transaction tests. This helper exists
/// only in test builds and exercises the same record verifier and event store.
#[cfg(test)]
pub(crate) mod test_fixture {
    use super::*;

    pub(crate) fn persist(
        conn: &Connection,
        store_root: &Path,
        material: MaterialIdentity,
        task: HistoricalTaskBinding,
        epoch: ValidationEpochMetadata,
    ) -> Result<HistoricalValidationProof, DecapodError> {
        let mut record = record();
        record.event_id = super::super::ulid::new_ulid();
        record.proof.invocation_id = record.event_id.clone();
        record.candidate_sha = material.head_revision.clone();
        record.proof.material = material.clone();
        record.proof.suite.before = material.clone();
        record.proof.suite.after = material.clone();
        record.proof.suite.facts.target_branch = material.base_branch.clone();
        for result in &mut record.proof.suite.results {
            result.identity = material.clone();
        }
        record.proof.laya.binding.material = material;
        record.proof.laya.binding.evidence_digest = digest(&record.proof.suite)?;
        record.proof.laya.request_id = digest(&record.proof.laya.binding)?;
        record.actor = task.assignee.clone();
        record.task_binding = task;
        record.validation_epoch = epoch;
        record.record_digest = record.calculated_digest()?;
        record.verify()?;
        events::ensure_tables(conn)?;
        events::append_on_conn(
            conn,
            events::VERIFICATION,
            &serde_json::to_value(&record).map_err(invalid)?,
        )?;
        Ok(HistoricalValidationProof {
            record,
            store_root: store_root.into(),
        })
    }
    #[allow(dead_code)]
    pub(crate) fn persist_sidecar(
        sidecar: &crate::core::sidecar_state::SidecarStateRepo,
        store_root: &Path,
        material: MaterialIdentity,
        task: HistoricalTaskBinding,
        epoch: ValidationEpochMetadata,
        requirement_binding: Option<(String, String)>,
        now_secs: u64,
    ) -> Result<HistoricalValidationProof, DecapodError> {
        let mut record = record();
        record.event_id = super::super::ulid::new_ulid();
        record.proof.invocation_id = record.event_id.clone();
        record.candidate_sha = material.head_revision.clone();
        record.proof.material = material.clone();
        record.proof.suite.before = material.clone();
        record.proof.suite.after = material.clone();
        record.proof.suite.facts.target_branch = material.base_branch.clone();
        for result in &mut record.proof.suite.results {
            result.identity = material.clone();
        }
        record.proof.laya.binding.material = material;
        record.proof.laya.binding.evidence_digest = digest(&record.proof.suite)?;
        record.proof.laya.request_id = digest(&record.proof.laya.binding)?;
        record.actor = task.assignee.clone();
        record.task_binding = task;
        record.validation_epoch = epoch;
        record.requirement_binding = requirement_binding;
        record.record_digest = record.calculated_digest()?;
        record.verify()?;
        let payload_json = serde_json::to_string(&record).map_err(invalid)?;
        sidecar.append_validation_history_event(
            &record.event_id,
            &record.actor,
            &record.candidate_sha,
            EVENT_TYPE,
            &record.record_digest,
            &payload_json,
            now_secs,
        )?;
        Ok(HistoricalValidationProof {
            record,
            store_root: store_root.into(),
        })
    }
    pub(crate) fn completed() -> CompletedReadinessEvidence {
        record().proof
    }
    pub(super) fn record() -> CompletionRecord {
        use evidence::*;
        let hash = |label: &str| evidence::digest(&label).unwrap();
        let material = MaterialIdentity {
            repository: "DecapodLabs/decapod".into(),
            work_branch: "work/readiness".into(),
            head_revision: "a".repeat(40),
            base_branch: "master".into(),
            accepted_base_revision: "b".repeat(40),
            history_digest: hash("history"),
            tree_digest: hash("tree"),
            configuration_digest: hash("config"),
            workflow_digest: hash("workflow"),
            toolchain_digest: hash("tools"),
            candidate_digest: hash("candidate"),
        };
        let checks = [
            CheckKind::SourceCi,
            CheckKind::DerivedRelease,
            CheckKind::CandidateBuild,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ExpectedCheck {
            key: CheckKey {
                provider: Provider::GithubActions,
                workflow: ".github/workflows/ci.yml".into(),
                job: format!("check-{index}"),
                matrix: Default::default(),
                profile: "linux-x86_64-debug".into(),
            },
            kind,
            definition_digest: hash(&format!("definition-{index}")),
            invocation_digest: hash(&format!("invocation-{index}")),
            toolchain_digest: hash("tools"),
            executor: Provider::Native,
            dependencies: vec![],
            requirement: Requirement::Execute,
        })
        .collect();
        let plan = ExpectedPlan {
            schema_version: SCHEMA_VERSION.into(),
            policy_digest: hash("policy"),
            source_inventory_digest: hash("inventory"),
            buildkite_enabled: false,
            checks,
        };
        let suite = SuiteEvidence {
            schema_version: SCHEMA_VERSION.into(),
            expected_plan_digest: plan.digest().unwrap(),
            before: material.clone(),
            after: material.clone(),
            facts: ApplicabilityFacts {
                event: "pull_request".into(),
                target_branch: "master".into(),
                changed_paths: ["src/lib.rs".into()].into(),
            },
            results: plan
                .checks
                .iter()
                .map(|check| CheckResult {
                    key: check.key.clone(),
                    definition_digest: check.definition_digest.clone(),
                    invocation_digest: check.invocation_digest.clone(),
                    toolchain_digest: check.toolchain_digest.clone(),
                    executor: Provider::Native,
                    identity: material.clone(),
                    observation: Observation::Executed {
                        execution_id: format!("run-{}", check.key.job),
                        conclusion: Conclusion::Success,
                        exit_code: Some(0),
                        output_digest: hash("output"),
                        artifact_digest: (check.kind == CheckKind::CandidateBuild)
                            .then(|| hash("built artifact")),
                    },
                })
                .collect(),
        };
        let binding = laya_readiness::Binding {
            material: material.clone(),
            governance_digest: hash("governance"),
            proof_plan_digest: plan.digest().unwrap(),
            evidence_digest: evidence::digest(&suite).unwrap(),
            configuration_digest: hash("laya configuration"),
            trajectory_run_id: "run-trajectory".into(),
        };
        let laya = laya_readiness::Receipt {
            schema: "decapod.laya-readiness.v1".into(),
            decapod_version: env!("CARGO_PKG_VERSION").into(),
            request_id: evidence::digest(&binding).unwrap(),
            binding,
            rubric: "test".into(),
            input_digest: hash("input"),
            input_bytes: 0,
            mode: laya_readiness::Mode::Disabled,
            decision: laya_readiness::Decision::Disabled,
            reason: "disabled".into(),
            judgment: None,
            manifest: None,
            attempts: vec![],
            runtime_sha256: None,
            capability: None,
            cpu_fallback_reason: None,
            accuracy_scope: "test fixture".into(),
        };
        let proof = CompletedReadinessEvidence::from_runtime(
            "runtime-invocation",
            validation_runtime::READINESS_SCOPE,
            None,
            &material,
            &hash("governance"),
            &hash("trajectory"),
            &plan,
            &suite,
            &laya,
            None,
        )
        .unwrap();
        let epoch = ValidationEpochMetadata {
            schema_version: validation_epoch::VALIDATION_EPOCH_SCHEMA_VERSION.into(),
            epoch_id: "ve_test".into(),
            evaluator_identity: "test".into(),
            evaluator_set_hash: hash("evaluators"),
            constitution_version: "test".into(),
            constitution_hash: hash("constitution"),
            validation_profile: "test".into(),
            validation_profile_hash: hash("profile"),
            proof_rubric: "test".into(),
            proof_rubric_hash: hash("rubric"),
            generated_specs_manifest_hash: hash("manifest"),
            generated_specs_fingerprint: hash("specs"),
            material_hashes: Default::default(),
        };
        let mut record = CompletionRecord {
            schema: SCHEMA.into(),
            result: "success".into(),
            event_id: "runtime-invocation".into(),
            event_type: EVENT_TYPE.into(),
            ts: "2026-11-11T00:00:00Z".into(),
            actor: "agent-a".into(),
            candidate_sha: material.head_revision,
            task_binding: HistoricalTaskBinding {
                task_id: "task-a".into(),
                revision: 7,
                status: "doing".into(),
                contract_digest: hash("contract"),
                checkpoint_digest: hash("checkpoint"),
                assignee: "agent-a".into(),
                lease_generation: 2,
            },
            validation_epoch: epoch,
            proof,
            workunit_subject: None,
            requirement_binding: None,
            record_digest: String::new(),
        };
        record.record_digest = record.calculated_digest().unwrap();
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_fixture::record;

    fn reseal(record: &mut CompletionRecord) {
        record.proof.laya.binding.evidence_digest = digest(&record.proof.suite).unwrap();
        record.proof.laya.request_id = digest(&record.proof.laya.binding).unwrap();
        record.record_digest = record.calculated_digest().unwrap();
    }

    #[test]
    fn terminal_proof_rejects_partial_forged_and_current_binding_mismatches() {
        let original = record().proof;
        assert!(
            original
                .verify_current(
                    &original.material,
                    &original.governance_digest,
                    &original.trajectory_digest
                )
                .is_ok()
        );
        for field in ["source", "accepted_target", "governance", "trajectory"] {
            let mut material = original.material.clone();
            let mut governance = original.governance_digest.clone();
            let mut trajectory = original.trajectory_digest.clone();
            match field {
                "source" => material.tree_digest = digest(&"different source").unwrap(),
                "accepted_target" => material.accepted_base_revision = "c".repeat(40),
                "governance" => governance = digest(&"different governance").unwrap(),
                _ => trajectory = digest(&"different trajectory").unwrap(),
            }
            assert!(
                original
                    .verify_current(&material, &governance, &trajectory)
                    .is_err(),
                "{field}"
            );
        }
        for defect in ["empty", "partial", "failed", "unknown", "forged_output"] {
            let mut proof = original.clone();
            match defect {
                "empty" => proof.suite.results.clear(),
                "partial" => {
                    proof.suite.results.pop();
                }
                "failed" => {
                    proof.suite.results[0].observation = evidence::Observation::Executed {
                        execution_id: "failed".into(),
                        conclusion: evidence::Conclusion::Failure,
                        exit_code: Some(1),
                        output_digest: digest(&"failure").unwrap(),
                        artifact_digest: None,
                    }
                }
                "unknown" => proof.schema = "unknown".into(),
                _ => proof.suite.results[0].identity.head_revision = "d".repeat(40),
            }
            assert!(
                proof
                    .verify_current(
                        &proof.material,
                        &proof.governance_digest,
                        &proof.trajectory_digest
                    )
                    .is_err(),
                "{defect}"
            );
        }
    }

    #[test]
    fn runner_hardening_is_inert_but_active_git_overrides_are_rejected() {
        for (name, value) in [
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_COUNT", "0"),
        ] {
            assert!(
                !ambient_git_override(OsStr::new(name), OsStr::new(value)),
                "reviewed runner hardening rejected: {name}={value}"
            );
        }
        for (name, value) in [
            ("GIT_CONFIG_NOSYSTEM", "0"),
            ("GIT_CONFIG_NOSYSTEM", ""),
            ("GIT_CONFIG_GLOBAL", "/tmp/injected-config"),
            ("GIT_CONFIG_GLOBAL", "/dev/null "),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_COUNT", "00"),
            ("GIT_CONFIG", ""),
            (
                "GIT_CONFIG_PARAMETERS",
                "'remote.origin.url=https://example.invalid'",
            ),
            ("GIT_CONFIG_KEY_0", "remote.origin.url"),
            ("GIT_CONFIG_VALUE_0", "https://example.invalid"),
            ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ("GIT_DIR", "/tmp/other-repository"),
            ("GIT_WORK_TREE", "/tmp/other-worktree"),
            ("GIT_COMMON_DIR", "/tmp/other-common-dir"),
            ("GIT_INDEX_FILE", "/tmp/other-index"),
            ("GIT_OBJECT_DIRECTORY", "/tmp/other-objects"),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", "/tmp/other-objects"),
            ("GIT_GRAFT_FILE", "/dev/null"),
            ("GIT_REPLACE_REF_BASE", "refs/other-replacements"),
            ("GIT_NAMESPACE", "other-namespace"),
            ("GIT_EXEC_PATH", "/tmp/other-git-tools"),
            ("GIT_CEILING_DIRECTORIES", "/tmp/other-discovery-root"),
            ("GIT_DISCOVERY_ACROSS_FILESYSTEM", "1"),
        ] {
            assert!(
                ambient_git_override(OsStr::new(name), OsStr::new(value)),
                "active or unsupported Git override accepted: {name}={value}"
            );
        }
    }

    #[test]
    fn safe_ambient_harness_git_config_vectors_are_accepted_while_unsafe_or_malformed_are_rejected()
    {
        // GitHub Copilot CLI default ambient safety hardening (#2356).
        let copilot_cli_defaults = [
            ("GIT_CONFIG_COUNT", "3"),
            ("GIT_CONFIG_KEY_0", "safe.bareRepository"),
            ("GIT_CONFIG_VALUE_0", "explicit"),
            ("GIT_CONFIG_KEY_1", "credential.interactive"),
            ("GIT_CONFIG_VALUE_1", "never"),
            ("GIT_CONFIG_KEY_2", "core.fsmonitor"),
            ("GIT_CONFIG_VALUE_2", "false"),
        ];
        assert!(
            !has_disallowed_ambient_git_overrides(copilot_cli_defaults),
            "Copilot CLI safe ambient Git config defaults must be accepted"
        );

        // Full allowlisted inert hardening set combined with runner hardening and case variations.
        let full_safe_set = [
            ("PATH", "/usr/bin:/bin"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_COUNT", "7"),
            ("GIT_CONFIG_KEY_0", "safe.barerepository"),
            ("GIT_CONFIG_VALUE_0", "explicit"),
            ("GIT_CONFIG_KEY_1", "CREDENTIAL.INTERACTIVE"),
            ("GIT_CONFIG_VALUE_1", "false"),
            ("GIT_CONFIG_KEY_2", "Core.FSMonitor"),
            ("GIT_CONFIG_VALUE_2", "false"),
            ("GIT_CONFIG_KEY_3", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_3", "/dev/null"),
            ("GIT_CONFIG_KEY_4", "gc.auto"),
            ("GIT_CONFIG_VALUE_4", "0"),
            ("GIT_CONFIG_KEY_5", "maintenance.auto"),
            ("GIT_CONFIG_VALUE_5", "false"),
            ("GIT_CONFIG_KEY_6", "submodule.recurse"),
            ("GIT_CONFIG_VALUE_6", "false"),
        ];
        assert!(
            !has_disallowed_ambient_git_overrides(full_safe_set),
            "exact inert hardening GIT_CONFIG_* vector must be accepted"
        );

        // Adversarial / malformed / mixed cases that MUST remain rejected fail-closed.
        let rejected_cases: &[(&str, &[(&str, &str)])] = &[
            (
                "safe entries mixed with remote.origin.url override",
                &[
                    ("GIT_CONFIG_COUNT", "4"),
                    ("GIT_CONFIG_KEY_0", "safe.bareRepository"),
                    ("GIT_CONFIG_VALUE_0", "explicit"),
                    ("GIT_CONFIG_KEY_1", "credential.interactive"),
                    ("GIT_CONFIG_VALUE_1", "never"),
                    ("GIT_CONFIG_KEY_2", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_2", "false"),
                    ("GIT_CONFIG_KEY_3", "remote.origin.url"),
                    ("GIT_CONFIG_VALUE_3", "https://example.invalid/evil.git"),
                ],
            ),
            (
                "signing override commit.gpgsign=false",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "commit.gpgsign"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                ],
            ),
            (
                "url rewrite override",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "url.https://evil.invalid/.insteadOf"),
                    ("GIT_CONFIG_VALUE_0", "https://github.com/"),
                ],
            ),
            (
                "safe.directory relaxation",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "safe.directory"),
                    ("GIT_CONFIG_VALUE_0", "*"),
                ],
            ),
            (
                "unsafe value for safe.bareRepository",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "safe.bareRepository"),
                    ("GIT_CONFIG_VALUE_0", "all"),
                ],
            ),
            (
                "unsafe command value for core.fsmonitor",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "/tmp/evil-fsmonitor"),
                ],
            ),
            (
                "unsafe value for credential.interactive",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "credential.interactive"),
                    ("GIT_CONFIG_VALUE_0", "always"),
                ],
            ),
            (
                "unsafe directory value for core.hooksPath",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.hooksPath"),
                    ("GIT_CONFIG_VALUE_0", "/tmp/evil-hooks"),
                ],
            ),
            (
                "trailing whitespace in core.hooksPath",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.hooksPath"),
                    ("GIT_CONFIG_VALUE_0", "/dev/null "),
                ],
            ),
            (
                "orphan safe key/value without GIT_CONFIG_COUNT",
                &[
                    ("GIT_CONFIG_KEY_0", "safe.bareRepository"),
                    ("GIT_CONFIG_VALUE_0", "explicit"),
                ],
            ),
            (
                "GIT_CONFIG_COUNT=0 with stray key/value",
                &[
                    ("GIT_CONFIG_COUNT", "0"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                ],
            ),
            (
                "missing GIT_CONFIG_VALUE_0",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                ],
            ),
            (
                "out-of-range extra key beyond GIT_CONFIG_COUNT",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                    ("GIT_CONFIG_KEY_1", "credential.interactive"),
                    ("GIT_CONFIG_VALUE_1", "never"),
                ],
            ),
            (
                "non-contiguous index starting at 1",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_1", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_1", "false"),
                ],
            ),
            (
                "non-canonical leading-zero count",
                &[
                    ("GIT_CONFIG_COUNT", "01"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                ],
            ),
            (
                "non-canonical leading-zero index",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_00", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_00", "false"),
                ],
            ),
            (
                "safe vector combined with GIT_DIR redirect",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                    ("GIT_DIR", "/tmp/other-repository"),
                ],
            ),
            (
                "safe vector combined with GIT_CONFIG_PARAMETERS",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                    ("GIT_CONFIG_PARAMETERS", "'safe.bareRepository=explicit'"),
                ],
            ),
            (
                "duplicate GIT_CONFIG_KEY_0 entry",
                &[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                    ("GIT_CONFIG_VALUE_0", "false"),
                ],
            ),
        ];

        for (label, vars) in rejected_cases {
            assert!(
                has_disallowed_ambient_git_overrides(vars.iter().copied()),
                "case must be rejected fail-closed: {label}"
            );
        }
    }

    #[test]
    fn complete_native_proof_roundtrips_and_commits_to_all_material() {
        let proof = record();
        proof.verify().unwrap();
        let mut changed: CompletionRecord =
            serde_json::from_slice(&serde_json::to_vec(&proof).unwrap()).unwrap();
        changed.verify().unwrap();
        changed.task_binding.contract_digest = digest(&"other intent").unwrap();
        assert!(changed.verify().is_err());
    }

    #[test]
    fn failed_missing_reused_and_stale_evidence_cannot_be_resealed_as_success() {
        for mutation in 0..4 {
            let mut proof = record();
            match mutation {
                0 => {
                    proof.proof.suite.results.pop();
                }
                1 => {
                    if let evidence::Observation::Executed {
                        conclusion,
                        exit_code,
                        ..
                    } = &mut proof.proof.suite.results[0].observation
                    {
                        *conclusion = evidence::Conclusion::Failure;
                        *exit_code = Some(1);
                    }
                }
                2 => {
                    proof.proof.suite.results[0].observation = evidence::Observation::Reused {
                        evidence_digest: digest(&"old success").unwrap(),
                    };
                }
                _ => {
                    proof.proof.suite.after.head_revision = "c".repeat(40);
                }
            }
            reseal(&mut proof);
            assert!(proof.verify().is_err(), "mutation {mutation} was accepted");
        }
    }

    #[test]
    fn ci_local_partial_success_and_blocking_laya_are_not_full_readiness() {
        let mut proof = record();
        proof.proof.scope = "ci_local".into();
        reseal(&mut proof);
        assert!(proof.verify().is_err());
        let mut proof = record();
        proof.proof.laya.decision = laya_readiness::Decision::Abstain;
        reseal(&mut proof);
        assert!(proof.verify().is_err());
        let mut proof = record();
        proof.proof.laya.binding.material.head_revision = "c".repeat(40);
        reseal(&mut proof);
        assert!(proof.verify().is_err());
    }

    #[test]
    fn advisory_laya_retains_an_honest_unavailable_receipt() {
        let mut proof = record();
        proof.proof.laya.mode = laya_readiness::Mode::Advisory;
        proof.proof.laya.decision = laya_readiness::Decision::Unavailable;
        proof.proof.laya.reason = "advisory_runtime_unavailable".into();
        reseal(&mut proof);
        assert!(proof.verify().is_ok());

        proof.proof.laya.runtime_sha256 = Some(digest(&"unobserved worker").unwrap());
        reseal(&mut proof);
        assert!(proof.verify().is_err());
    }

    #[test]
    fn required_laya_retains_the_real_attempt_request_id_and_rejects_response_drift() {
        use super::super::laya_protocol as wire;
        let mut proof = record();
        let receipt = &mut proof.proof.laya;
        receipt.mode = laya_readiness::Mode::Required;
        receipt.decision = laya_readiness::Decision::Accept;
        receipt.rubric = wire::RUBRIC.into();
        receipt.input_bytes = 100;
        let manifest = super::super::laya_assets::baseline();
        let manifest_digest = super::super::laya_assets::manifest_digest(&manifest).unwrap();
        let runtime_hash = digest(&"frozen runtime executable").unwrap();
        let installation = laya_readiness::Installation {
            directory: PathBuf::from("/trusted/model"),
            manifest_digest: manifest_digest.clone(),
            runtime: PathBuf::from("/trusted/runtime"),
            runtime_sha256: runtime_hash.clone(),
            cpu_runtime: None,
        };
        receipt.request_id = digest(&(
            &receipt.binding,
            wire::RUBRIC,
            &receipt.input_digest,
            &installation,
            wire::Backend::Cpu,
            &runtime_hash,
            0,
        ))
        .unwrap();
        assert_ne!(receipt.request_id, digest(&receipt.binding).unwrap());
        receipt.runtime_sha256 = Some(runtime_hash);
        receipt.manifest = Some(manifest);
        let judgment = wire::Judgment {
            true_probability: 0.8,
            action_probability: 0.9,
            probability_quantum: 1e-4,
            input_tokens: 20,
            backend: wire::Backend::Cpu,
            runtime: "onnxruntime-cpu".into(),
            inference_ms: 2.0,
        };
        receipt.judgment = Some(judgment.clone());
        receipt.attempts = vec![wire::Response {
            schema: wire::WORKER_SCHEMA.into(),
            rubric: wire::RUBRIC.into(),
            request_id: receipt.request_id.clone(),
            input_digest: receipt.input_digest.clone(),
            manifest_digest,
            publication_ready: false,
            judgment: Some(judgment),
            error_kind: None,
            error: None,
            metrics: None,
        }];
        proof.record_digest = proof.calculated_digest().unwrap();
        proof.verify().unwrap();
        proof.proof.laya.attempts[0].request_id = digest(&"another validation").unwrap();
        proof.record_digest = proof.calculated_digest().unwrap();
        assert!(proof.verify().is_err());
    }

    #[test]
    fn canonical_event_keeps_complete_proof_and_detects_envelope_or_payload_changes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(dir.path().join("decapod.db")).unwrap();
        events::ensure_tables(&conn).unwrap();
        let record = record();
        let event = serde_json::to_value(&record).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        events::check_subject_append_capacity(
            &conn,
            events::VERIFICATION,
            "commit",
            &record.candidate_sha,
            &event,
            MAX_RECORDS,
        )
        .unwrap();
        events::append_on_conn(&conn, events::VERIFICATION, &event).unwrap();
        conn.execute_batch("COMMIT").unwrap();
        let mut stored = events::query_subject_event_on_conn(
            &conn,
            events::VERIFICATION,
            "commit",
            &record.candidate_sha,
            &record.event_id,
        )
        .unwrap()
        .unwrap();
        let decoded = decode(&stored).unwrap();
        assert_eq!(decoded.proof.expected_plan, record.proof.expected_plan);
        assert_eq!(decoded.proof.suite, record.proof.suite);
        // No runtime evidence path or surviving temporary directory is needed.
        let proof = HistoricalValidationProof {
            record,
            store_root: dir.path().into(),
        };
        proof.recheck_on_conn(&conn).unwrap();
        stored.actor = "other-agent".into();
        assert!(decode(&stored).is_err());
        conn.execute(
            "UPDATE events SET payload = '{}' WHERE stream = ?1 AND event_id = ?2",
            db::params![events::VERIFICATION, proof.record_id()],
        )
        .unwrap();
        assert!(proof.recheck_on_conn(&conn).is_err());
    }

    #[test]
    fn historical_lookup_is_read_only_and_rejects_symbolic_or_abbreviated_refs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: dir.path().join("absent"),
        };
        for sha in ["HEAD", "abc123", "--all", &"A".repeat(40)] {
            assert!(lookup(dir.path(), &store, sha).is_err());
        }
        assert!(lookup(dir.path(), &store, &"a".repeat(40)).is_err());
        assert!(!store.root.exists());
    }

    #[test]
    fn outer_archive_failure_revokes_publication_and_retains_execution_evidence() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".decapod")).unwrap();
        std::fs::write(
            dir.path().join(".decapod/config.toml"),
            toml::to_string(&crate::cli::DecapodProjectConfig::default()).unwrap(),
        )
        .unwrap();
        let record = record();
        let path = dir.path().join("missing-runtime-evidence");
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: dir.path().join("store"),
        };
        let binding = ValidationBinding {
            repository: record.proof.material.repository.clone(),
            candidate_sha: record.candidate_sha.clone(),
            governance_digest: record.proof.governance_digest.clone(),
            trajectory_digest: record.proof.trajectory_digest.clone(),
            trajectory_run_id: "run-trajectory".into(),
            task: record.task_binding.clone(),
            epoch: record.validation_epoch.clone(),
            workunit_subject: None,
            requirement_binding: None,
        };
        let mut report = ValidationReport {
            observed_path: crate::core::trajectory::path::Judgment::unavailable(
                false,
                "fixture has no path witness",
            ),
            ready: true,
            proof_ready: true,
            laya_readiness: Some(record.proof.laya.clone()),
            scope: validation_runtime::READINESS_SCOPE,
            target: None,
            resolved_targets: vec![],
            agent_guidance: validation_runtime::ValidationGuidance::for_outcome(true),
            stage_dispositions: vec![],
            blockers: vec![],
            detector_evidence: vec![],
            evidence_path: Some(path.clone()),
            carrier: None,
            completed_evidence: Some(record.proof),
        };
        crate::archive_workbranch_readiness(&store, dir.path(), Some(&binding), &mut report);
        assert!(!report.ready);
        assert!(report.proof_ready);
        assert_eq!(report.evidence_path.as_ref(), Some(&path));
        assert_eq!(
            report.agent_guidance.next_action,
            validation_runtime::ValidationGuidance::for_outcome(false).next_action
        );
        assert!(
            report
                .blockers
                .iter()
                .any(|blocker| blocker.code == "VALIDATION_HISTORY_PERSIST_FAILED")
        );
        assert!(!store.root.exists());
    }

    #[test]
    fn target_scoped_completed_evidence_cannot_authorize_full_repo_or_other_target() {
        let mut base = record();
        let mut plan = base.proof.expected_plan.clone();
        plan.checks.truncate(1);
        plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
        plan.checks[0].executor = evidence::Provider::Native;
        plan.checks[0].key = evidence::CheckKey {
            provider: evidence::Provider::Native,
            workflow: ".decapod/config.toml".into(),
            job: "check-linux".into(),
            matrix: BTreeMap::new(),
            profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
        };
        let mut result = base.proof.suite.results[0].clone();
        result.key = plan.checks[0].key.clone();
        if let evidence::Observation::Executed {
            artifact_digest, ..
        } = &mut result.observation
        {
            *artifact_digest = None;
        }
        let suite = evidence::SuiteEvidence {
            expected_plan_digest: plan.digest().unwrap(),
            results: vec![result],
            ..base.proof.suite.clone()
        };
        let mut laya = base.proof.laya.clone();
        laya.binding.proof_plan_digest = plan.digest().unwrap();
        laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
        laya.request_id = evidence::digest(&laya.binding).unwrap();

        let target_scope = Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into(), "shared".into()],
        });

        // Claiming full-repo scope with target_scope present fails verification.
        assert!(
            CompletedReadinessEvidence::from_runtime(
                "target-inv",
                super::super::repository_profile::READINESS_SCOPE,
                target_scope.clone(),
                &base.proof.material,
                &base.proof.governance_digest,
                &base.proof.trajectory_digest,
                &plan,
                &suite,
                &laya,
                None,
            )
            .is_err()
        );

        let completed = CompletedReadinessEvidence::from_runtime(
            "target-inv",
            super::super::repository_profile::TARGET_READINESS_SCOPE,
            target_scope.clone(),
            &base.proof.material,
            &base.proof.governance_digest,
            &base.proof.trajectory_digest,
            &plan,
            &suite,
            &laya,
            None,
        )
        .unwrap();
        assert_eq!(completed.target_scope(), target_scope.as_ref());

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        std::fs::write(
            repo.join(".decapod/config.toml"),
            toml::to_string(&crate::cli::DecapodProjectConfig::default()).unwrap(),
        )
        .unwrap();
        let git_bin = crate::readiness_installed_tool(&repo, "git").unwrap();
        let run_git = |args: &[&str]| {
            let out = Command::new(&git_bin)
                .current_dir(&repo)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "History Test")
                .env("GIT_COMMITTER_NAME", "History Test")
                .env("GIT_AUTHOR_EMAIL", "history@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "history@example.invalid")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        run_git(&["init", "-b", "master"]);
        run_git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ]);
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);
        let head = run_git(&["rev-parse", "HEAD"]);

        let mut material = base.proof.material.clone();
        material.head_revision = head.clone();
        let mut suite = suite;
        suite.before = material.clone();
        suite.after = material.clone();
        suite.results[0].identity = material.clone();
        laya.binding.material = material.clone();
        laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
        laya.request_id = evidence::digest(&laya.binding).unwrap();

        let completed = CompletedReadinessEvidence::from_runtime(
            "target-inv",
            super::super::repository_profile::TARGET_READINESS_SCOPE,
            target_scope,
            &material,
            &base.proof.governance_digest,
            &base.proof.trajectory_digest,
            &plan,
            &suite,
            &laya,
            None,
        )
        .unwrap();
        base.candidate_sha = head.clone();
        base.proof = completed.clone();
        base.event_id = "target-inv".into();
        base.record_digest = base.calculated_digest().unwrap();
        base.verify().unwrap();

        let evidence_dir = tempfile::tempdir().unwrap();
        let report = ValidationReport {
            ready: true,
            proof_ready: true,
            observed_path: crate::core::trajectory::path::Judgment::unavailable(
                false,
                "fixture has no path witness",
            ),
            laya_readiness: Some(completed.laya.clone()),
            scope: super::super::repository_profile::TARGET_READINESS_SCOPE,
            target: Some("linux".into()),
            resolved_targets: vec!["linux".into(), "shared".into()],
            agent_guidance: validation_runtime::ValidationGuidance::for_outcome(true),
            stage_dispositions: vec![],
            blockers: vec![],
            detector_evidence: vec![],
            evidence_path: Some(evidence_dir.path().to_path_buf()),
            carrier: None,
            completed_evidence: Some(completed),
        };
        assert!(!report.publication_ready());
        assert!(PublicationReadiness::from_report(report, None).is_err());

        // Write target-scoped record into canonical events DB and verify lookup isolation.
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };
        crate::subsystems::initialize_all_dbs(&store.root).unwrap();
        let event = serde_json::to_value(&base).unwrap();
        let conn =
            db::db_connect(&events::canonical_db_path(&store.root).to_string_lossy()).unwrap();
        events::ensure_tables(&conn).unwrap();
        events::append_on_conn(&conn, events::VERIFICATION, &event).unwrap();

        assert!(is_target_scoped_record(&base));
        // Full-repo lookup and explicit record lookup must reject target-scoped records.
        let diagnostic = current_target_only_diagnostic(&repo, &store).unwrap();
        assert!(diagnostic.contains("TARGET_SCOPED_PROOF_REJECTED"));
        assert!(diagnostic.contains("linux"));
        assert!(diagnostic.contains("unscoped `decapod validate`"));
        assert!(
            lookup(&repo, &store, &head)
                .unwrap_err()
                .to_string()
                .contains(&diagnostic)
        );
        assert!(
            lookup_record(&repo, &store, &head, "target-inv")
                .unwrap_err()
                .to_string()
                .contains(&diagnostic)
        );
        // Target-scoped lookup succeeds only for the exact target and SHA.
        let found = lookup_for_target(&repo, &store, &head, "linux").unwrap();
        assert_eq!(found.target_scope().unwrap().target, "linux");
        assert!(lookup_for_target(&repo, &store, &head, "macos").is_err());
        assert!(lookup_for_target(&repo, &store, &"f".repeat(40), "linux").is_err());
        run_git(&["commit", "--allow-empty", "-m", "advance candidate"]);
        assert!(current_target_only_diagnostic(&repo, &store).is_none());
    }

    #[test]
    fn sidecar_lookup_for_target_and_current_workunit_2868() {
        let dir = tempfile::tempdir().unwrap();
        let remote_bare = dir.path().join("app.decapod.git");
        std::fs::create_dir_all(&remote_bare).unwrap();

        let git_bin = crate::readiness_installed_tool(dir.path(), "git").unwrap();
        let run_git_in = |cwd: &Path, args: &[&str]| {
            let out = Command::new(&git_bin)
                .current_dir(cwd)
                .args(args)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "History Test")
                .env("GIT_COMMITTER_NAME", "History Test")
                .env("GIT_AUTHOR_EMAIL", "history@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "history@example.invalid")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} in {cwd:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        run_git_in(&remote_bare, &["init", "--bare", "--quiet"]);

        let sidecar_cfg = |remote_url: &str| {
            format!(
                "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\nremote_url = \"{remote_url}\"\n"
            )
        };
        let remote_url = remote_bare.to_str().unwrap();

        // Clone A (producer) and Clone B (isolated observer with zero decapod.db).
        let clone_a_parent = dir.path().join("host-a");
        let clone_b_parent = dir.path().join("host-b");
        let repo_a = clone_a_parent.join("app");
        let repo_b = clone_b_parent.join("app");
        std::fs::create_dir_all(repo_a.join(".decapod/data")).unwrap();
        std::fs::write(repo_a.join(".decapod/config.toml"), sidecar_cfg(remote_url)).unwrap();
        run_git_in(&repo_a, &["init", "-b", "master"]);
        run_git_in(
            &repo_a,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/DecapodLabs/decapod.git",
            ],
        );
        run_git_in(&repo_a, &["add", "."]);
        run_git_in(&repo_a, &["commit", "-m", "init"]);
        let head_full = run_git_in(&repo_a, &["rev-parse", "HEAD"]);
        run_git_in(
            &repo_a,
            &["commit", "--allow-empty", "-m", "target-only commit"],
        );
        let head_target_only = run_git_in(&repo_a, &["rev-parse", "HEAD"]);

        std::fs::create_dir_all(repo_b.join(".decapod/data")).unwrap();
        std::fs::write(repo_b.join(".decapod/config.toml"), sidecar_cfg(remote_url)).unwrap();
        run_git_in(&repo_b, &["init", "-b", "master"]);
        run_git_in(
            &repo_b,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/DecapodLabs/decapod.git",
            ],
        );
        run_git_in(&repo_b, &["add", "."]);
        run_git_in(&repo_b, &["commit", "-m", "init-b"]);

        let sidecar_a_dir = clone_a_parent.join("app.decapod");
        let sidecar_b_dir = clone_b_parent.join("app.decapod");
        let mut sidecar_a =
            crate::core::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_a_dir, "app", true)
                .unwrap();
        sidecar_a.attach_remote_url(remote_url).unwrap();
        sidecar_a.push_bootstrap_refs().unwrap();
        crate::core::sidecar_state::SidecarStateRepo::clone_partial_from_remote(
            remote_url,
            &sidecar_b_dir,
            true,
        )
        .unwrap();

        let make_record = |event_id: &str, sha: &str, target: Option<&str>, task_id: &str| {
            let mut rec = record();
            let mut material = rec.proof.material.clone();
            material.head_revision = sha.to_string();
            let mut plan = rec.proof.expected_plan.clone();
            let mut suite = rec.proof.suite.clone();
            let mut laya = rec.proof.laya.clone();
            if target.is_some() {
                plan.checks.truncate(1);
                plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
                plan.checks[0].executor = evidence::Provider::Native;
                plan.checks[0].key = evidence::CheckKey {
                    provider: evidence::Provider::Native,
                    workflow: ".decapod/config.toml".into(),
                    job: "check-linux".into(),
                    matrix: BTreeMap::new(),
                    profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
                };
                let mut result = suite.results[0].clone();
                result.key = plan.checks[0].key.clone();
                if let evidence::Observation::Executed {
                    artifact_digest, ..
                } = &mut result.observation
                {
                    *artifact_digest = None;
                }
                suite.results = vec![result];
                suite.expected_plan_digest = plan.digest().unwrap();
            }
            suite.before = material.clone();
            suite.after = material.clone();
            for res in &mut suite.results {
                res.identity = material.clone();
            }
            laya.binding.material = material.clone();
            laya.binding.proof_plan_digest = plan.digest().unwrap();
            laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
            laya.request_id = evidence::digest(&laya.binding).unwrap();

            let (scope_name, target_scope) = match target {
                Some(t) => (
                    super::super::repository_profile::TARGET_READINESS_SCOPE,
                    Some(TargetProofScope {
                        target: t.to_string(),
                        resolved_targets: vec![t.to_string()],
                    }),
                ),
                None => (validation_runtime::READINESS_SCOPE, None),
            };
            rec.proof = CompletedReadinessEvidence::from_runtime(
                event_id,
                scope_name,
                target_scope,
                &material,
                &rec.proof.governance_digest,
                &rec.proof.trajectory_digest,
                &plan,
                &suite,
                &laya,
                None,
            )
            .unwrap();
            rec.candidate_sha = sha.to_string();
            rec.event_id = event_id.to_string();
            rec.task_binding.task_id = task_id.to_string();
            rec.record_digest = rec.calculated_digest().unwrap();
            rec.verify().unwrap();
            rec
        };

        let append_rec =
            |sc: &crate::core::sidecar_state::SidecarStateRepo, rec: &CompletionRecord, ts: u64| {
                let payload = serde_json::to_string(rec).unwrap();
                sc.append_validation_history_event(
                    &rec.event_id,
                    &rec.actor,
                    &rec.candidate_sha,
                    &rec.event_type,
                    &rec.record_digest,
                    &payload,
                    ts,
                )
                .unwrap();
            };

        let rec_target_v1 = make_record("evt-target-v1", &head_full, Some("linux"), "task_a");
        let rec_target_v2 = make_record("evt-target-v2", &head_full, Some("linux"), "task_a");
        let rec_full_v1 = make_record("evt-full-v1", &head_full, None, "task_a");
        let rec_full_v2 = make_record("evt-full-v2", &head_full, None, "task_a");
        let rec_target_only = make_record(
            "evt-target-only",
            &head_target_only,
            Some("linux"),
            "task_a",
        );

        append_rec(&sidecar_a, &rec_target_v1, 100);
        append_rec(&sidecar_a, &rec_target_v2, 101);
        append_rec(&sidecar_a, &rec_full_v1, 102);
        append_rec(&sidecar_a, &rec_full_v2, 103);
        append_rec(&sidecar_a, &rec_target_only, 104);

        let store_b = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo_b.join(".decapod/data"),
        };
        assert!(
            !events::canonical_db_path(&store_b.root).exists(),
            "isolated clone B must have zero SQLite decapod.db"
        );
        assert!(history_uses_sidecar(&store_b, &repo_b).unwrap());

        // 1. Target-scoped sidecar lookup across isolated clone B returns latest deterministic v2.
        let found_target = lookup_for_target(&repo_b, &store_b, &head_full, "linux").unwrap();
        assert_eq!(found_target.record_id(), "evt-target-v2");
        assert_eq!(found_target.target_scope().unwrap().target, "linux");
        assert!(
            lookup_for_target(&repo_b, &store_b, &head_full, "macos")
                .unwrap_err()
                .to_string()
                .contains("TARGET_SCOPED_PROOF_MISSING")
        );

        // 2. Workunit lookup across isolated clone B returns latest full-repo v2 for matching custody.
        let binding_match = ValidationBinding {
            repository: rec_full_v2.proof.material.repository.clone(),
            candidate_sha: head_full.clone(),
            governance_digest: rec_full_v2.proof.governance_digest.clone(),
            trajectory_digest: rec_full_v2.proof.trajectory_digest.clone(),
            trajectory_run_id: "run-trajectory".into(),
            task: rec_full_v2.task_binding.clone(),
            epoch: rec_full_v2.validation_epoch.clone(),
            workunit_subject: None,
            requirement_binding: None,
        };
        let found_wu = lookup_current_workunit(&repo_b, &store_b, &binding_match).unwrap();
        assert_eq!(found_wu.record_id(), "evt-full-v2");

        // Mismatched task binding fails closed with WORKUNIT_PROOF_STALE.
        let mut binding_wrong_task = binding_match.clone();
        binding_wrong_task.task.task_id = "task_other".into();
        assert!(
            lookup_current_workunit(&repo_b, &store_b, &binding_wrong_task)
                .unwrap_err()
                .to_string()
                .contains("WORKUNIT_PROOF_STALE")
        );

        // Target-only commit fails closed in lookup_current_workunit with TARGET_SCOPED_PROOF_REJECTED.
        let mut binding_target_only = binding_match.clone();
        binding_target_only.candidate_sha = head_target_only.clone();
        assert!(
            lookup_current_workunit(&repo_b, &store_b, &binding_target_only)
                .unwrap_err()
                .to_string()
                .contains("TARGET_SCOPED_PROOF_REJECTED")
        );

        // 3. Disposition filtering: revoking v2 falls back to active v1; revoking/superseding v1 fails closed.
        revoke_sidecar_validation_proof(
            &sidecar_a,
            &SidecarProofDispositionInput {
                target_record_id: &rec_target_v2.event_id,
                target_record_digest: &rec_target_v2.record_digest,
                target_task_id: &rec_target_v2.task_binding.task_id,
                candidate_sha: &head_full,
                actor: "reviewer",
                reason: "target v2 invalidated",
                now_secs: 200,
            },
        )
        .unwrap();
        let after_revoke_v2 = lookup_for_target(&repo_b, &store_b, &head_full, "linux").unwrap();
        assert_eq!(after_revoke_v2.record_id(), "evt-target-v1");

        supersede_sidecar_validation_proof(
            &sidecar_a,
            &SidecarProofDispositionInput {
                target_record_id: &rec_target_v1.event_id,
                target_record_digest: &rec_target_v1.record_digest,
                target_task_id: &rec_target_v1.task_binding.task_id,
                candidate_sha: &head_full,
                actor: "reviewer",
                reason: "target v1 superseded",
                now_secs: 201,
            },
            Some("evt-target-v3"),
        )
        .unwrap();
        // Both v2 (latest, revoked) and v1 (earlier, superseded) are now disposed;
        // deterministic append-order lookup reports the latest record's revocation.
        assert!(
            lookup_for_target(&repo_b, &store_b, &head_full, "linux")
                .unwrap_err()
                .to_string()
                .contains("VALIDATION_HISTORY_REVOKED")
        );

        revoke_sidecar_validation_proof(
            &sidecar_a,
            &SidecarProofDispositionInput {
                target_record_id: &rec_full_v2.event_id,
                target_record_digest: &rec_full_v2.record_digest,
                target_task_id: &rec_full_v2.task_binding.task_id,
                candidate_sha: &head_full,
                actor: "reviewer",
                reason: "full v2 revoked",
                now_secs: 202,
            },
        )
        .unwrap();
        let wu_fallback = lookup_current_workunit(&repo_b, &store_b, &binding_match).unwrap();
        assert_eq!(wu_fallback.record_id(), "evt-full-v1");

        revoke_sidecar_validation_proof(
            &sidecar_a,
            &SidecarProofDispositionInput {
                target_record_id: &rec_full_v1.event_id,
                target_record_digest: &rec_full_v1.record_digest,
                target_task_id: &rec_full_v1.task_binding.task_id,
                candidate_sha: &head_full,
                actor: "reviewer",
                reason: "full v1 revoked",
                now_secs: 203,
            },
        )
        .unwrap();
        assert!(
            lookup_current_workunit(&repo_b, &store_b, &binding_match)
                .unwrap_err()
                .to_string()
                .contains("VALIDATION_HISTORY_REVOKED")
        );

        // 4. Fail-closed cloud backend refusal for both helpers.
        let cloud_repo = dir.path().join("cloud-app");
        std::fs::create_dir_all(cloud_repo.join(".decapod/data")).unwrap();
        std::fs::write(
            cloud_repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"darkmatter\"\nbase_branch = \"master\"\n",
        )
        .unwrap();
        let cloud_store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: cloud_repo.join(".decapod/data"),
        };
        assert!(
            lookup_for_target(&cloud_repo, &cloud_store, &head_full, "linux")
                .unwrap_err()
                .to_string()
                .contains("VALIDATION_HISTORY_BACKEND_UNSUPPORTED")
        );
        assert!(
            lookup_current_workunit(&cloud_repo, &cloud_store, &binding_match)
                .unwrap_err()
                .to_string()
                .contains("VALIDATION_HISTORY_BACKEND_UNSUPPORTED")
        );
    }

    #[test]
    fn issue_2868_sidecar_lookup_for_target_and_current_workunit() {
        let dir = tempfile::tempdir().unwrap();
        let slug = "sidecar-2868";
        let repo = dir.path().join(slug);
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        let git_bin = crate::readiness_installed_tool(&repo, "git").unwrap();
        let run_git = |args: &[&str]| {
            let out = Command::new(&git_bin)
                .current_dir(&repo)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "Sidecar History Test")
                .env("GIT_COMMITTER_NAME", "Sidecar History Test")
                .env("GIT_AUTHOR_EMAIL", "sidecar@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "sidecar@example.invalid")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        run_git(&["init", "-b", "master"]);
        run_git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/example/sidecar-2868.git",
        ]);
        std::fs::write(
            repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        std::fs::write(repo.join("out.txt"), "v1\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "commit A"]);
        let head_a = run_git(&["rev-parse", "HEAD"]);

        let sidecar_dir = dir.path().join(format!("{slug}.decapod"));
        let sidecar =
            super::super::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
                .unwrap()
                .local_only();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        // Persist a target-scoped proof ONLY to sidecar refs/decapod/governance/verification (no SQLite DB!).
        let mut base = record();
        let mut plan = base.proof.expected_plan.clone();
        plan.checks.truncate(1);
        plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
        plan.checks[0].executor = evidence::Provider::Native;
        plan.checks[0].key = evidence::CheckKey {
            provider: evidence::Provider::Native,
            workflow: ".decapod/config.toml".into(),
            job: "check-linux".into(),
            matrix: BTreeMap::new(),
            profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
        };
        let mut material = base.proof.material.clone();
        material.repository = "example/sidecar-2868".into();
        material.head_revision = head_a.clone();
        let mut result = base.proof.suite.results[0].clone();
        result.key = plan.checks[0].key.clone();
        result.identity = material.clone();
        if let evidence::Observation::Executed {
            artifact_digest, ..
        } = &mut result.observation
        {
            *artifact_digest = None;
        }
        let suite = evidence::SuiteEvidence {
            expected_plan_digest: plan.digest().unwrap(),
            before: material.clone(),
            after: material.clone(),
            results: vec![result],
            ..base.proof.suite.clone()
        };
        let mut laya = base.proof.laya.clone();
        laya.binding.material = material.clone();
        laya.binding.proof_plan_digest = plan.digest().unwrap();
        laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
        laya.request_id = evidence::digest(&laya.binding).unwrap();
        let target_scope = Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into()],
        });
        let completed = CompletedReadinessEvidence::from_runtime(
            "target-sidecar-1",
            super::super::repository_profile::TARGET_READINESS_SCOPE,
            target_scope,
            &material,
            &base.proof.governance_digest,
            &base.proof.trajectory_digest,
            &plan,
            &suite,
            &laya,
            None,
        )
        .unwrap();
        base.event_id = "target-sidecar-1".into();
        base.candidate_sha = head_a.clone();
        base.proof = completed;
        base.record_digest = base.calculated_digest().unwrap();
        base.verify().unwrap();
        sidecar
            .append_validation_history_event(
                &base.event_id,
                &base.actor,
                &base.candidate_sha,
                EVENT_TYPE,
                &base.record_digest,
                &serde_json::to_string(&base).unwrap(),
                1000,
            )
            .unwrap();

        // Persist a full-repo proof for workunit lookup ONLY to sidecar.
        let full_proof = test_fixture::persist_sidecar(
            &sidecar,
            &store.root,
            material.clone(),
            base.task_binding.clone(),
            base.validation_epoch.clone(),
            None,
            1001,
        )
        .unwrap();
        let binding = ValidationBinding {
            repository: material.repository.clone(),
            candidate_sha: head_a.clone(),
            governance_digest: full_proof.record.proof.governance_digest.clone(),
            trajectory_digest: full_proof.record.proof.trajectory_digest.clone(),
            trajectory_run_id: "run-trajectory".into(),
            task: base.task_binding.clone(),
            epoch: base.validation_epoch.clone(),
            workunit_subject: None,
            requirement_binding: None,
        };

        assert!(!events::canonical_db_path(&store.root).exists());
        let found_target = lookup_for_target(&repo, &store, &head_a, "linux").unwrap();
        assert_eq!(found_target.record_id(), "target-sidecar-1");
        let found_wu = lookup_current_workunit(&repo, &store, &binding).unwrap();
        assert_eq!(found_wu.record_id(), full_proof.record_id());
    }

    #[test]
    fn issue_2868_real_commits_same_tree_second_clone_dispositions_and_byte_identical_governance() {
        let dir = tempfile::tempdir().unwrap();
        let slug = "sidecar-byte-identical-2868";
        let repo = dir.path().join(slug);
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        let git_bin = crate::readiness_installed_tool(&repo, "git").unwrap();
        let run_git_at = |cwd: &Path, args: &[&str]| {
            let out = Command::new(&git_bin)
                .current_dir(cwd)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "Sidecar History Test")
                .env("GIT_COMMITTER_NAME", "Sidecar History Test")
                .env("GIT_AUTHOR_EMAIL", "sidecar@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "sidecar@example.invalid")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} in {cwd:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };

        run_git_at(&repo, &["init", "-b", "master"]);
        run_git_at(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/example/{slug}.git"),
            ],
        );
        std::fs::write(
            repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();

        // Populate a real .decapod/governance.json with intent/run pointers.
        let gov_json = serde_json::json!({
            "schema_version": "1.0.0",
            "intents": {
                "intent:2868": {
                    "id": "intent:2868",
                    "raw_intent": "Verify commit-bound sidecar receipts",
                    "refined_intent": "Verify commit-bound sidecar receipts",
                    "status": "refined"
                }
            },
            "sections": {
                "trajectory": {
                    "schema_version": "1.2.0",
                    "run_id": "run_2868",
                    "intent_id": "intent:2868",
                    "task_id": "task-a"
                }
            }
        });
        let gov_bytes = serde_json::to_vec_pretty(&gov_json).unwrap();
        std::fs::write(repo.join(".decapod/governance.json"), &gov_bytes).unwrap();
        std::fs::write(repo.join("output.txt"), "governed-output-A\n").unwrap();
        run_git_at(&repo, &["add", "."]);
        run_git_at(&repo, &["commit", "-m", "target A"]);
        let commit_a = run_git_at(&repo, &["rev-parse", "HEAD"]);

        // Target B: changes governed output while keeping BYTE-IDENTICAL .decapod/governance.json!
        std::fs::write(repo.join("output.txt"), "governed-output-B\n").unwrap();
        run_git_at(&repo, &["add", "output.txt"]);
        run_git_at(
            &repo,
            &[
                "commit",
                "-m",
                "target B with byte-identical governance.json",
            ],
        );
        let commit_b = run_git_at(&repo, &["rev-parse", "HEAD"]);

        // Target C: EXACT SAME TREE as B, different commit SHA!
        run_git_at(
            &repo,
            &["commit", "--allow-empty", "-m", "target C same tree as B"],
        );
        let commit_c = run_git_at(&repo, &["rev-parse", "HEAD"]);

        assert_eq!(
            run_git_at(
                &repo,
                &["rev-parse", &format!("{commit_a}:.decapod/governance.json")]
            ),
            run_git_at(
                &repo,
                &["rev-parse", &format!("{commit_b}:.decapod/governance.json")]
            ),
            "target A and target B must carry byte-identical .decapod/governance.json"
        );
        assert_eq!(
            run_git_at(&repo, &["rev-parse", &format!("{commit_b}^{{tree}}")]),
            run_git_at(&repo, &["rev-parse", &format!("{commit_c}^{{tree}}")]),
            "target B and target C must share identical Git tree with distinct commit SHAs"
        );

        let sidecar_dir = dir.path().join(format!("{slug}.decapod"));
        let sidecar =
            super::super::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
                .unwrap()
                .local_only();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        let make_target_record = |sha: &str, target: &str, event_id: &str| {
            let mut base = record();
            let mut plan = base.proof.expected_plan.clone();
            plan.checks.truncate(1);
            plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
            plan.checks[0].executor = evidence::Provider::Native;
            plan.checks[0].key = evidence::CheckKey {
                provider: evidence::Provider::Native,
                workflow: ".decapod/config.toml".into(),
                job: format!("check-{target}"),
                matrix: BTreeMap::new(),
                profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
            };
            let mut material = base.proof.material.clone();
            material.repository = format!("example/{slug}");
            material.head_revision = sha.to_string();
            let mut res = base.proof.suite.results[0].clone();
            res.key = plan.checks[0].key.clone();
            res.identity = material.clone();
            if let evidence::Observation::Executed {
                artifact_digest, ..
            } = &mut res.observation
            {
                *artifact_digest = None;
            }
            let suite = evidence::SuiteEvidence {
                expected_plan_digest: plan.digest().unwrap(),
                before: material.clone(),
                after: material.clone(),
                results: vec![res],
                ..base.proof.suite.clone()
            };
            let mut laya = base.proof.laya.clone();
            laya.binding.material = material.clone();
            laya.binding.proof_plan_digest = plan.digest().unwrap();
            laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
            laya.request_id = evidence::digest(&laya.binding).unwrap();
            let completed = CompletedReadinessEvidence::from_runtime(
                event_id,
                super::super::repository_profile::TARGET_READINESS_SCOPE,
                Some(TargetProofScope {
                    target: target.into(),
                    resolved_targets: vec![target.into()],
                }),
                &material,
                &base.proof.governance_digest,
                &base.proof.trajectory_digest,
                &plan,
                &suite,
                &laya,
                None,
            )
            .unwrap();
            base.event_id = event_id.into();
            base.candidate_sha = sha.to_string();
            base.proof = completed;
            base.record_digest = base.calculated_digest().unwrap();
            base.verify().unwrap();
            base
        };

        let make_binding = |sha: &str, base: &CompletionRecord| ValidationBinding {
            repository: format!("example/{slug}"),
            candidate_sha: sha.to_string(),
            governance_digest: base.proof.governance_digest.clone(),
            trajectory_digest: base.proof.trajectory_digest.clone(),
            trajectory_run_id: "run_2868".into(),
            task: base.task_binding.clone(),
            epoch: base.validation_epoch.clone(),
            workunit_subject: None,
            requirement_binding: None,
        };

        // Only target A has qualifying verification initially (plus target C full proof to test same-tree isolation).
        let rec_a_linux = make_target_record(&commit_a, "linux", "target-a-linux");
        sidecar
            .append_validation_history_event(
                &rec_a_linux.event_id,
                &rec_a_linux.actor,
                &rec_a_linux.candidate_sha,
                EVENT_TYPE,
                &rec_a_linux.record_digest,
                &serde_json::to_string(&rec_a_linux).unwrap(),
                2000,
            )
            .unwrap();
        let mut mat_a = rec_a_linux.proof.material.clone();
        mat_a.head_revision = commit_a.clone();
        let full_a = test_fixture::persist_sidecar(
            &sidecar,
            &store.root,
            mat_a,
            rec_a_linux.task_binding.clone(),
            rec_a_linux.validation_epoch.clone(),
            None,
            2001,
        )
        .unwrap();

        let rec_c_linux = make_target_record(&commit_c, "linux", "target-c-linux");
        sidecar
            .append_validation_history_event(
                &rec_c_linux.event_id,
                &rec_c_linux.actor,
                &rec_c_linux.candidate_sha,
                EVENT_TYPE,
                &rec_c_linux.record_digest,
                &serde_json::to_string(&rec_c_linux).unwrap(),
                2002,
            )
            .unwrap();

        // Warm lookups on A first, then query B (byte-identical governance.json & same tree as C) -> ONLY A passes!
        assert_eq!(
            lookup_for_target(&repo, &store, &commit_a, "linux")
                .unwrap()
                .record_id(),
            "target-a-linux"
        );
        assert_eq!(
            lookup_current_workunit(&repo, &store, &make_binding(&commit_a, &full_a.record))
                .unwrap()
                .record_id(),
            full_a.record_id()
        );
        assert!(lookup_for_target(&repo, &store, &commit_b, "linux").is_err());
        assert!(
            lookup_current_workunit(&repo, &store, &make_binding(&commit_b, &full_a.record))
                .is_err()
        );

        // Second authorized clone with ONLY sidecar refs (no legacy SQLite DB), checked out at C,
        // querying B FIRST then A (reversed order in cold store!).
        let clone_parent = tempfile::tempdir().unwrap();
        let clone_repo = clone_parent.path().join(slug);
        run_git_at(
            clone_parent.path(),
            &[
                "clone",
                repo.to_str().unwrap(),
                clone_repo.to_str().unwrap(),
            ],
        );
        run_git_at(
            &clone_repo,
            &[
                "remote",
                "set-url",
                "origin",
                &format!("https://github.com/example/{slug}.git"),
            ],
        );
        let clone_sidecar = clone_parent.path().join(format!("{slug}.decapod"));
        run_git_at(
            clone_parent.path(),
            &[
                "clone",
                "--bare",
                sidecar_dir.to_str().unwrap(),
                clone_sidecar.to_str().unwrap(),
            ],
        );
        let clone_store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: clone_repo.join(".decapod/data"),
        };
        assert!(!events::canonical_db_path(&clone_store.root).exists());
        assert_eq!(run_git_at(&clone_repo, &["rev-parse", "HEAD"]), commit_c);
        // Reversed cold order: B fails, A succeeds!
        assert!(lookup_for_target(&clone_repo, &clone_store, &commit_b, "linux").is_err());
        assert_eq!(
            lookup_for_target(&clone_repo, &clone_store, &commit_a, "linux")
                .unwrap()
                .record_id(),
            "target-a-linux"
        );

        // Add matching second receipt for B WITHOUT changing tracked .decapod/governance.json!
        // Also deliver an OLDER event for B AFTER the newer event -> deterministic total order keeps newer!
        let rec_b_newer = make_target_record(&commit_b, "linux", "target-b-newer");
        let rec_b_older = make_target_record(&commit_b, "linux", "target-b-older");
        sidecar
            .append_validation_history_event(
                &rec_b_newer.event_id,
                &rec_b_newer.actor,
                &rec_b_newer.candidate_sha,
                EVENT_TYPE,
                &rec_b_newer.record_digest,
                &serde_json::to_string(&rec_b_newer).unwrap(),
                3000,
            )
            .unwrap();
        sidecar
            .append_validation_history_event(
                &rec_b_older.event_id,
                &rec_b_older.actor,
                &rec_b_older.candidate_sha,
                EVENT_TYPE,
                &rec_b_older.record_digest,
                &serde_json::to_string(&rec_b_older).unwrap(),
                2500,
            )
            .unwrap();
        assert_eq!(
            lookup_for_target(&repo, &store, &commit_b, "linux")
                .unwrap()
                .record_id(),
            "target-b-newer",
            "older event delivered last must not supersede newer event in deterministic total order"
        );
        // Wrong target (`macos`) never receives credit from `linux` receipt.
        assert!(lookup_for_target(&repo, &store, &commit_b, "macos").is_err());

        // Revoke B's newer receipt while leaving code history unchanged -> older non-revoked receipt or
        // revocation of all B receipts withdraws credit, while historical lookup still preserves record.
        revoke_sidecar_validation_proof(
            &sidecar,
            &SidecarProofDispositionInput {
                target_record_id: &rec_b_newer.event_id,
                target_record_digest: &rec_b_newer.record_digest,
                target_task_id: &rec_b_newer.task_binding.task_id,
                candidate_sha: &commit_b,
                actor: "operator",
                reason: "defect found in target B build",
                now_secs: 3100,
            },
        )
        .unwrap();
        revoke_sidecar_validation_proof(
            &sidecar,
            &SidecarProofDispositionInput {
                target_record_id: &rec_b_older.event_id,
                target_record_digest: &rec_b_older.record_digest,
                target_task_id: &rec_b_older.task_binding.task_id,
                candidate_sha: &commit_b,
                actor: "operator",
                reason: "defect found in older target B build",
                now_secs: 3101,
            },
        )
        .unwrap();
        assert!(matches!(
            evaluate_target_verification_status(
                &repo, &store, &commit_b, "linux", None, None, None
            ),
            TargetVerificationStatus::Revoked { .. }
        ));
        // Authorized historical lookup still sees A cleanly; B's target-only historical record still exists in stream.
        assert_eq!(
            lookup(&repo, &store, &commit_a).unwrap().record_id(),
            full_a.record_id()
        );

        // Authorized release exemption vs ordinary change with a superficially identical label!
        // Create real Git commits on top of verified `commit_a`: one editing only Cargo.toml,
        // and one ordinary change editing src/lib.rs with the exact same release label.
        run_git_at(&repo, &["checkout", "-b", "rel-bump", &commit_a]);
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.207.2\"\n",
        )
        .unwrap();
        run_git_at(&repo, &["add", "Cargo.toml"]);
        run_git_at(&repo, &["commit", "-m", "chore: release v0.207.2"]);
        let release_bump_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        run_git_at(&repo, &["checkout", "-b", "ord-change", &commit_a]);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/lib.rs"), "pub fn changed() {}\n").unwrap();
        run_git_at(&repo, &["add", "src/lib.rs"]);
        run_git_at(&repo, &["commit", "-m", "chore: release v0.207.2"]);
        let ordinary_change_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);
        run_git_at(&repo, &["checkout", "master"]);

        let exemption_policy = ReleaseExemptionPolicy {
            policy_revision: "policy-release-v1".into(),
            exemption_rule_id: "exemption:release-plz-version-bump".into(),
            allowed_exemption_paths: std::collections::BTreeSet::from([
                "Cargo.toml".into(),
                "Cargo.lock".into(),
            ]),
            require_authorized_release_actor: "release-bot".into(),
            allow_byte_identical_governance_carryover: true,
        };
        let valid_release_claim = ReleaseTransitionClaim {
            label: "chore: release v0.207.2".into(),
            actor: "release-bot".into(),
            changed_paths: std::collections::BTreeSet::from(["Cargo.toml".into()]),
            independently_verified_base_sha: Some(commit_a.clone()),
        };
        let ordinary_with_same_label = ReleaseTransitionClaim {
            label: "chore: release v0.207.2".into(),
            actor: "release-bot".into(),
            changed_paths: std::collections::BTreeSet::from(["src/lib.rs".into()]),
            independently_verified_base_sha: Some(commit_a.clone()),
        };
        assert!(matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &release_bump_sha,
                "linux",
                None,
                Some(&exemption_policy),
                Some(&valid_release_claim),
            ),
            TargetVerificationStatus::AuthorizedExemption { .. }
        ));
        assert_eq!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &ordinary_change_sha,
                "linux",
                None,
                Some(&exemption_policy),
                Some(&ordinary_with_same_label),
            ),
            TargetVerificationStatus::Missing,
            "ordinary change with superficially identical release label must NOT receive exemption"
        );

        // Demonstrated failure stays DemonstratedFailed, strictly distinct from Unavailable sidecar history!
        assert!(matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &commit_a,
                "linux",
                Some("unit tests failed on target"),
                None,
                None,
            ),
            TargetVerificationStatus::DemonstratedFailed { .. }
        ));

        // Simulate unavailable sidecar history (corrupt sidecar repo directory) -> Unavailable!
        let broken_parent = tempfile::tempdir().unwrap();
        let broken_repo = broken_parent.path().join("broken-sidecar");
        std::fs::create_dir_all(broken_repo.join(".decapod/data")).unwrap();
        run_git_at(&broken_repo, &["init", "-b", "master"]);
        run_git_at(
            &broken_repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example/broken-sidecar.git",
            ],
        );
        std::fs::write(
            broken_repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        // Place a regular file where `<repo>.decapod` directory would live so sidecar open fails!
        std::fs::write(
            broken_parent.path().join("broken-sidecar.decapod"),
            b"corrupt",
        )
        .unwrap();
        let broken_store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: broken_repo.join(".decapod/data"),
        };
        assert!(matches!(
            evaluate_target_verification_status(
                &broken_repo,
                &broken_store,
                &commit_a,
                "linux",
                None,
                None,
                None,
            ),
            TargetVerificationStatus::Unavailable { .. }
        ));

        // Fail-closed behavior for hosted cloud backend preserved!
        let cloud_dir = tempfile::tempdir().unwrap();
        let cloud_repo = cloud_dir.path().join("cloud-repo");
        std::fs::create_dir_all(cloud_repo.join(".decapod/data")).unwrap();
        std::fs::write(
            cloud_repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"darkmatter\"\nbase_branch = \"master\"\n",
        )
        .unwrap();
        let cloud_store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: cloud_repo.join(".decapod/data"),
        };
        assert!(matches!(
            lookup_for_target(&cloud_repo, &cloud_store, &commit_a, "linux"),
            Err(DecapodError::NotImplemented(_))
        ));
        assert!(matches!(
            lookup_current_workunit(
                &cloud_repo,
                &cloud_store,
                &make_binding(&commit_a, &full_a.record)
            ),
            Err(DecapodError::NotImplemented(_))
        ));
    }

    #[test]
    fn issue_2868_adversarial_round2_regressions() {
        let run_git_at = |dir: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_DATE", "1700000000 +0000")
                .env("GIT_COMMITTER_DATE", "1700000000 +0000")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        let parent = tempfile::tempdir().unwrap();
        let slug = "repo-2868-r2";
        let repo = parent.path().join(slug);
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        run_git_at(&repo, &["init", "-b", "master"]);
        run_git_at(&repo, &["config", "user.name", "Test"]);
        run_git_at(&repo, &["config", "user.email", "test@example.invalid"]);
        run_git_at(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/example/{slug}.git"),
            ],
        );
        std::fs::write(
            repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(repo.join("src_code.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
        run_git_at(&repo, &["add", "."]);
        run_git_at(&repo, &["commit", "-m", "base commit"]);
        let base_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        // Commit 2: real release-only bump touching ONLY Cargo.toml.
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.1\"\n",
        )
        .unwrap();
        run_git_at(&repo, &["add", "Cargo.toml"]);
        run_git_at(&repo, &["commit", "-m", "chore: release v0.1.1"]);
        let release_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        // Commit 3: sneaks in a src_code.rs edit on top of base_sha!
        run_git_at(&repo, &["checkout", "-b", "sneaky", &base_sha]);
        std::fs::write(repo.join("src_code.rs"), "pub fn v() -> u32 { 999 }\n").unwrap();
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.2\"\n",
        )
        .unwrap();
        run_git_at(&repo, &["add", "."]);
        run_git_at(&repo, &["commit", "-m", "chore: release v0.1.2"]);
        let sneaky_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        let sidecar_dir = parent.path().join(format!("{slug}.decapod"));
        let sidecar =
            super::super::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
                .unwrap()
                .local_only();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        let make_target_rec = |sha: &str, target: &str, event_id: &str| {
            let mut base = record();
            let mut plan = base.proof.expected_plan.clone();
            plan.checks.truncate(1);
            plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
            plan.checks[0].executor = evidence::Provider::Native;
            plan.checks[0].key = evidence::CheckKey {
                provider: evidence::Provider::Native,
                workflow: ".decapod/config.toml".into(),
                job: format!("check-{target}"),
                matrix: BTreeMap::new(),
                profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
            };
            let mut material = base.proof.material.clone();
            material.repository = format!("example/{slug}");
            material.head_revision = sha.to_string();
            let mut res = base.proof.suite.results[0].clone();
            res.key = plan.checks[0].key.clone();
            res.identity = material.clone();
            if let evidence::Observation::Executed {
                artifact_digest, ..
            } = &mut res.observation
            {
                *artifact_digest = None;
            }
            let suite = evidence::SuiteEvidence {
                expected_plan_digest: plan.digest().unwrap(),
                before: material.clone(),
                after: material.clone(),
                results: vec![res],
                ..base.proof.suite.clone()
            };
            let mut laya = base.proof.laya.clone();
            laya.binding.material = material.clone();
            laya.binding.proof_plan_digest = plan.digest().unwrap();
            laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
            laya.request_id = evidence::digest(&laya.binding).unwrap();
            let completed = CompletedReadinessEvidence::from_runtime(
                event_id,
                super::super::repository_profile::TARGET_READINESS_SCOPE,
                Some(TargetProofScope {
                    target: target.into(),
                    resolved_targets: vec![target.into()],
                }),
                &material,
                &base.proof.governance_digest,
                &base.proof.trajectory_digest,
                &plan,
                &suite,
                &laya,
                None,
            )
            .unwrap();
            base.event_id = event_id.into();
            base.candidate_sha = sha.to_string();
            base.proof = completed;
            base.record_digest = base.calculated_digest().unwrap();
            base.verify().unwrap();
            base
        };

        let rec_base = make_target_rec(&base_sha, "linux", "rec-base-linux");
        sidecar
            .append_validation_history_event(
                &rec_base.event_id,
                &rec_base.actor,
                &rec_base.candidate_sha,
                EVENT_TYPE,
                &rec_base.record_digest,
                &serde_json::to_string(&rec_base).unwrap(),
                2000,
            )
            .unwrap();

        let policy = ReleaseExemptionPolicy {
            policy_revision: "pol-v1".into(),
            exemption_rule_id: "rule-release".into(),
            allowed_exemption_paths: std::collections::BTreeSet::from(["Cargo.toml".into()]),
            require_authorized_release_actor: "release-bot".into(),
            allow_byte_identical_governance_carryover: true,
        };
        let self_claim = ReleaseTransitionClaim {
            label: "chore: release v0.1.2".into(),
            actor: "release-bot".into(),
            changed_paths: std::collections::BTreeSet::from(["Cargo.toml".into()]),
            independently_verified_base_sha: Some(base_sha.clone()),
        };

        // A.16: Invalid non-SHA must NOT become AuthorizedExemption!
        assert!(!matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                "not-a-valid-sha",
                "linux",
                None,
                Some(&policy),
                Some(&self_claim),
            ),
            TargetVerificationStatus::AuthorizedExemption { .. }
        ));

        // A.16: Sneaky commit editing src_code.rs while self-claiming Cargo.toml must NOT get AuthorizedExemption!
        assert!(!matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &sneaky_sha,
                "linux",
                None,
                Some(&policy),
                Some(&self_claim),
            ),
            TargetVerificationStatus::AuthorizedExemption { .. }
        ));

        // A.16 positive: Real release-only commit touching ONLY Cargo.toml DOES get AuthorizedExemption!
        assert!(matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &release_sha,
                "linux",
                None,
                Some(&policy),
                Some(&self_claim),
            ),
            TargetVerificationStatus::AuthorizedExemption { .. }
        ));

        // A.18: Blank policy/claim identity fields must NEVER yield AuthorizedExemption!
        let mut blank_pol = policy.clone();
        blank_pol.require_authorized_release_actor = " ".into();
        let mut blank_claim = self_claim.clone();
        blank_claim.actor = " ".into();
        assert!(!matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &release_sha,
                "linux",
                None,
                Some(&blank_pol),
                Some(&blank_claim),
            ),
            TargetVerificationStatus::AuthorizedExemption { .. }
        ));

        // A.17: Corrupt/tampered sidecar record digest must return Unavailable, NEVER Missing or AuthorizedExemption!
        let mut tampered = make_target_rec(&release_sha, "linux", "rec-tampered");
        tampered.record_digest = format!("sha256:{}", "f".repeat(64));
        sidecar
            .append_validation_history_event(
                &tampered.event_id,
                &tampered.actor,
                &tampered.candidate_sha,
                EVENT_TYPE,
                &tampered.record_digest,
                &serde_json::to_string(&tampered).unwrap(),
                2100,
            )
            .unwrap();
        assert!(matches!(
            evaluate_target_verification_status(
                &repo,
                &store,
                &release_sha,
                "linux",
                None,
                Some(&policy),
                Some(&self_claim),
            ),
            TargetVerificationStatus::Unavailable { .. }
        ));

        // B.4: Cloud backend (VALIDATION_HISTORY_BACKEND_UNSUPPORTED) maps to Unavailable, NOT Missing!
        let cloud_dir = tempfile::tempdir().unwrap();
        let cloud_repo = cloud_dir.path().join("cloud-r2");
        std::fs::create_dir_all(cloud_repo.join(".decapod/data")).unwrap();
        std::fs::write(
            cloud_repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"darkmatter\"\nbase_branch = \"master\"\n",
        )
        .unwrap();
        let cloud_store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: cloud_repo.join(".decapod/data"),
        };
        assert!(matches!(
            evaluate_target_verification_status(
                &cloud_repo,
                &cloud_store,
                &base_sha,
                "linux",
                None,
                None,
                None,
            ),
            TargetVerificationStatus::Unavailable { .. }
        ));

        // B.5: In lookup_current_workunit, a revoked full-repo proof is NOT masked by an unrevoked target-scoped proof!
        let mut mat_full = rec_base.proof.material.clone();
        mat_full.head_revision = base_sha.clone();
        let full_base = test_fixture::persist_sidecar(
            &sidecar,
            &store.root,
            mat_full,
            rec_base.task_binding.clone(),
            rec_base.validation_epoch.clone(),
            None,
            2005,
        )
        .unwrap();
        revoke_sidecar_validation_proof(
            &sidecar,
            &SidecarProofDispositionInput {
                target_record_id: full_base.record_id(),
                target_record_digest: full_base.record_digest(),
                target_task_id: &full_base.record.task_binding.task_id,
                candidate_sha: &base_sha,
                actor: "operator",
                reason: "revoked full proof",
                now_secs: 2010,
            },
        )
        .unwrap();
        let binding = ValidationBinding {
            repository: format!("example/{slug}"),
            candidate_sha: base_sha.clone(),
            governance_digest: full_base.record.proof.governance_digest.clone(),
            trajectory_digest: full_base.record.proof.trajectory_digest.clone(),
            trajectory_run_id: "run_r2".into(),
            task: full_base.record.task_binding.clone(),
            epoch: full_base.record.validation_epoch.clone(),
            workunit_subject: None,
            requirement_binding: None,
        };
        let err_msg = lookup_current_workunit(&repo, &store, &binding)
            .unwrap_err()
            .to_string();
        assert!(
            err_msg.contains("VALIDATION_HISTORY_REVOKED"),
            "revoked full-repo proof must not be masked by unrevoked target proof: {err_msg}"
        );

        // A.15: Explicit reference lookup (`lookup_current_workunit_record`, used by `current_workunit_proof`)
        // MUST reject sidecar-revoked records AND requirement_binding mismatches!
        let explicit_revoked = lookup_current_workunit_record(
            &repo,
            &store,
            &binding,
            &base_sha,
            full_base.record_id(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            explicit_revoked.contains("VALIDATION_HISTORY_REVOKED"),
            "explicit reference lookup must reject revoked sidecar proof: {explicit_revoked}"
        );

        // Also test unrevoked full proof with mismatched requirement_binding via explicit reference!
        let mut mat_req = rec_base.proof.material.clone();
        mat_req.head_revision = base_sha.clone();
        let unrevoked_full = test_fixture::persist_sidecar(
            &sidecar,
            &store.root,
            mat_req,
            rec_base.task_binding.clone(),
            rec_base.validation_epoch.clone(),
            None,
            2020,
        )
        .unwrap();
        let mut binding_with_req = binding.clone();
        binding_with_req.requirement_binding = Some(("rule-req-2868".into(), "v2".into()));
        let req_mismatch = lookup_current_workunit_record(
            &repo,
            &store,
            &binding_with_req,
            &base_sha,
            unrevoked_full.record_id(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            req_mismatch.contains("WORKUNIT_PROOF_STALE"),
            "explicit reference lookup must reject requirement_binding mismatch: {req_mismatch}"
        );
    }

    #[test]
    fn issue_2868_round3_regressions() {
        let run_git_at = |dir: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_DATE", "1700000000 +0000")
                .env("GIT_COMMITTER_DATE", "1700000000 +0000")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        let parent = tempfile::tempdir().unwrap();
        let slug = "repo-2868-r3";
        let repo = parent.path().join(slug);
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        run_git_at(&repo, &["init", "-b", "master"]);
        run_git_at(&repo, &["config", "user.name", "Test"]);
        run_git_at(&repo, &["config", "user.email", "test@example.invalid"]);
        run_git_at(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/example/{slug}.git"),
            ],
        );
        std::fs::write(
            repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        std::fs::write(repo.join("Cargo.toml"), "v = 1\n").unwrap();
        std::fs::write(repo.join("Cargo.lock"), "l = 1\n").unwrap();
        run_git_at(&repo, &["add", "."]);
        run_git_at(&repo, &["commit", "-m", "base"]);
        let base_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        // Release commit changes BOTH Cargo.toml and Cargo.lock.
        std::fs::write(repo.join("Cargo.toml"), "v = 2\n").unwrap();
        std::fs::write(repo.join("Cargo.lock"), "l = 2\n").unwrap();
        run_git_at(&repo, &["add", "."]);
        run_git_at(&repo, &["commit", "-m", "chore: release"]);
        let rel_sha = run_git_at(&repo, &["rev-parse", "HEAD"]);

        let sidecar_dir = parent.path().join(format!("{slug}.decapod"));
        let sidecar =
            super::super::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
                .unwrap()
                .local_only();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        let make_target_rec = |sha: &str, target: &str, event_id: &str| {
            let mut base = record();
            let mut plan = base.proof.expected_plan.clone();
            plan.checks.truncate(1);
            plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
            plan.checks[0].executor = evidence::Provider::Native;
            plan.checks[0].key = evidence::CheckKey {
                provider: evidence::Provider::Native,
                workflow: ".decapod/config.toml".into(),
                job: format!("check-{target}"),
                matrix: BTreeMap::new(),
                profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
            };
            let mut material = base.proof.material.clone();
            material.repository = format!("example/{slug}");
            material.head_revision = sha.to_string();
            let mut res = base.proof.suite.results[0].clone();
            res.key = plan.checks[0].key.clone();
            res.identity = material.clone();
            if let evidence::Observation::Executed {
                artifact_digest, ..
            } = &mut res.observation
            {
                *artifact_digest = None;
            }
            let suite = evidence::SuiteEvidence {
                expected_plan_digest: plan.digest().unwrap(),
                before: material.clone(),
                after: material.clone(),
                results: vec![res],
                ..base.proof.suite.clone()
            };
            let mut laya = base.proof.laya.clone();
            laya.binding.material = material.clone();
            laya.binding.proof_plan_digest = plan.digest().unwrap();
            laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
            laya.request_id = evidence::digest(&laya.binding).unwrap();
            let completed = CompletedReadinessEvidence::from_runtime(
                event_id,
                super::super::repository_profile::TARGET_READINESS_SCOPE,
                Some(TargetProofScope {
                    target: target.into(),
                    resolved_targets: vec![target.into()],
                }),
                &material,
                &base.proof.governance_digest,
                &base.proof.trajectory_digest,
                &plan,
                &suite,
                &laya,
                None,
            )
            .unwrap();
            base.event_id = event_id.into();
            base.candidate_sha = sha.to_string();
            base.proof = completed;
            base.record_digest = base.calculated_digest().unwrap();
            base.verify().unwrap();
            base
        };

        let rec_base = make_target_rec(&base_sha, "linux", "rec-r3-base");
        sidecar
            .append_validation_history_event(
                &rec_base.event_id,
                &rec_base.actor,
                &rec_base.candidate_sha,
                EVENT_TYPE,
                &rec_base.record_digest,
                &serde_json::to_string(&rec_base).unwrap(),
                2000,
            )
            .unwrap();

        // Item 7a: claim.changed_paths = {"Cargo.toml"} does NOT match actual git diff {"Cargo.toml", "Cargo.lock"} -> MUST NOT grant AuthorizedExemption!
        let policy = ReleaseExemptionPolicy {
            policy_revision: "pol-v1".into(),
            exemption_rule_id: "rule-rel".into(),
            allowed_exemption_paths: std::collections::BTreeSet::from([
                "Cargo.toml".into(),
                "Cargo.lock".into(),
            ]),
            require_authorized_release_actor: "release-bot".into(),
            allow_byte_identical_governance_carryover: true,
        };
        let partial_claim = ReleaseTransitionClaim {
            label: "chore: release".into(),
            actor: "release-bot".into(),
            changed_paths: std::collections::BTreeSet::from(["Cargo.toml".into()]),
            independently_verified_base_sha: Some(base_sha.clone()),
        };
        assert!(
            !matches!(
                evaluate_target_verification_status(
                    &repo,
                    &store,
                    &rel_sha,
                    "linux",
                    None,
                    Some(&policy),
                    Some(&partial_claim),
                ),
                TargetVerificationStatus::AuthorizedExemption { .. }
            ),
            "claim.changed_paths must match exact actual git diff path set"
        );

        // Item 7b: Later Revoked disposition must NOT be masked by an earlier Superseded disposition!
        supersede_sidecar_validation_proof(
            &sidecar,
            &SidecarProofDispositionInput {
                target_record_id: &rec_base.event_id,
                target_record_digest: &rec_base.record_digest,
                target_task_id: &rec_base.task_binding.task_id,
                candidate_sha: &base_sha,
                actor: "operator",
                reason: "superseded first",
                now_secs: 2010,
            },
            Some("rec-r3-replacement"),
        )
        .unwrap();
        revoke_sidecar_validation_proof(
            &sidecar,
            &SidecarProofDispositionInput {
                target_record_id: &rec_base.event_id,
                target_record_digest: &rec_base.record_digest,
                target_task_id: &rec_base.task_binding.task_id,
                candidate_sha: &base_sha,
                actor: "operator",
                reason: "revoked later for defect",
                now_secs: 2020,
            },
        )
        .unwrap();
        assert!(
            matches!(
                evaluate_target_verification_status(
                    &repo, &store, &base_sha, "linux", None, None, None
                ),
                TargetVerificationStatus::Revoked { .. }
            ),
            "later Revoked event must take priority over earlier Superseded event"
        );
    }

    #[test]
    fn evaluate_target_verification_status_normalizes_leading_dot_slash_in_claim_changed_paths_2898()
     {
        let parent = tempfile::tempdir().unwrap();
        let slug = "repo-2898-r4-dot-slash";
        let repo = parent.path().join(slug);
        std::fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run_git(&["init", "-b", "master"]);
        run_git(&["config", "user.name", "Test"]);
        run_git(&["config", "user.email", "test@example.invalid"]);
        run_git(&[
            "remote",
            "add",
            "origin",
            &format!("https://github.com/example/{slug}.git"),
        ]);
        std::fs::write(
            repo.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        std::fs::write(repo.join("Cargo.toml"), "version = \"0.1.0\"\n").unwrap();
        std::fs::write(repo.join("Cargo.lock"), "lock = 1\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "base"]);
        let base_sha = run_git(&["rev-parse", "HEAD"]);

        std::fs::write(repo.join("Cargo.toml"), "version = \"0.1.1\"\n").unwrap();
        std::fs::write(repo.join("Cargo.lock"), "lock = 2\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "chore: release"]);
        let rel_sha = run_git(&["rev-parse", "HEAD"]);

        let sidecar_dir = parent.path().join(format!("{slug}.decapod"));
        let sidecar =
            super::super::sidecar_state::SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
                .unwrap()
                .local_only();
        let store = Store {
            kind: super::super::store::StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        let mut rec_base = record();
        let mut plan = rec_base.proof.expected_plan.clone();
        plan.checks.truncate(1);
        plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
        plan.checks[0].executor = evidence::Provider::Native;
        plan.checks[0].key = evidence::CheckKey {
            provider: evidence::Provider::Native,
            workflow: ".decapod/config.toml".into(),
            job: "check-linux".into(),
            matrix: BTreeMap::new(),
            profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
        };
        let mut material = rec_base.proof.material.clone();
        material.repository = format!("example/{slug}");
        material.head_revision = base_sha.clone();
        let mut res = rec_base.proof.suite.results[0].clone();
        res.key = plan.checks[0].key.clone();
        res.identity = material.clone();
        if let evidence::Observation::Executed {
            artifact_digest, ..
        } = &mut res.observation
        {
            *artifact_digest = None;
        }
        let suite = evidence::SuiteEvidence {
            expected_plan_digest: plan.digest().unwrap(),
            before: material.clone(),
            after: material.clone(),
            results: vec![res],
            ..rec_base.proof.suite.clone()
        };
        let mut laya = rec_base.proof.laya.clone();
        laya.binding.material = material.clone();
        laya.binding.proof_plan_digest = plan.digest().unwrap();
        laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
        laya.request_id = evidence::digest(&laya.binding).unwrap();
        let completed = CompletedReadinessEvidence::from_runtime(
            "rec-r4-base",
            super::super::repository_profile::TARGET_READINESS_SCOPE,
            Some(TargetProofScope {
                target: "linux".into(),
                resolved_targets: vec!["linux".into()],
            }),
            &material,
            &rec_base.proof.governance_digest,
            &rec_base.proof.trajectory_digest,
            &plan,
            &suite,
            &laya,
            None,
        )
        .unwrap();
        rec_base.event_id = "rec-r4-base".into();
        rec_base.candidate_sha = base_sha.clone();
        rec_base.proof = completed;
        rec_base.record_digest = rec_base.calculated_digest().unwrap();
        rec_base.verify().unwrap();
        sidecar
            .append_validation_history_event(
                &rec_base.event_id,
                &rec_base.actor,
                &rec_base.candidate_sha,
                EVENT_TYPE,
                &rec_base.record_digest,
                &serde_json::to_string(&rec_base).unwrap(),
                2000,
            )
            .unwrap();

        let policy = ReleaseExemptionPolicy {
            policy_revision: "pol-v1".into(),
            exemption_rule_id: "rule-rel".into(),
            allowed_exemption_paths: std::collections::BTreeSet::from([
                "Cargo.toml".into(),
                "Cargo.lock".into(),
            ]),
            require_authorized_release_actor: "release-bot".into(),
            allow_byte_identical_governance_carryover: true,
        };

        // Leading `./` (and repeated `././`) in claim.changed_paths must normalize cleanly
        // when comparing against `git diff --name-only` ("Cargo.toml", "Cargo.lock").
        let dot_slash_claim = ReleaseTransitionClaim {
            label: "chore: release".into(),
            actor: "release-bot".into(),
            changed_paths: std::collections::BTreeSet::from([
                "./Cargo.toml".into(),
                "././Cargo.lock".into(),
            ]),
            independently_verified_base_sha: Some(base_sha.clone()),
        };
        assert!(
            matches!(
                evaluate_target_verification_status(
                    &repo,
                    &store,
                    &rel_sha,
                    "linux",
                    None,
                    Some(&policy),
                    Some(&dot_slash_claim),
                ),
                TargetVerificationStatus::AuthorizedExemption { .. }
            ),
            "leading './' in claim.changed_paths must normalize cleanly to match git diff --name-only"
        );

        // Adversarial negative control: bare `./` or parent traversal `../` must still fail closed.
        for bad_path in ["./", "../Cargo.toml"] {
            let bad_claim = ReleaseTransitionClaim {
                label: "chore: release".into(),
                actor: "release-bot".into(),
                changed_paths: std::collections::BTreeSet::from([
                    bad_path.into(),
                    "Cargo.lock".into(),
                ]),
                independently_verified_base_sha: Some(base_sha.clone()),
            };
            assert!(
                !matches!(
                    evaluate_target_verification_status(
                        &repo,
                        &store,
                        &rel_sha,
                        "linux",
                        None,
                        Some(&policy),
                        Some(&bad_claim),
                    ),
                    TargetVerificationStatus::AuthorizedExemption { .. }
                ),
                "malformed claim path '{bad_path}' must never grant AuthorizedExemption"
            );
        }
    }

    pub(super) fn record_for_sidecar_tests() -> CompletionRecord {
        record()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/core/validation_history_sidecar_tests.rs"]
mod sidecar_tests;

#[cfg(test)]
#[path = "../../../tests/unit/core/validation_history_integration_tests.rs"]
mod integration_tests;

#[cfg(test)]
#[path = "../../../tests/unit/core/validation_history_archive_tests.rs"]
mod archive_tests;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "../../../tests/unit/core/validation_history_workunit_tests.rs"]
pub(crate) mod workunit_observation_tests;
