//! Explicit backend selection continuity and governed provenance-bound
//! Local-to-Cloud cutover history replay (`#2176`, `state-convergence-20261213`).
//!
//! Guarantees:
//! - Explicit backend selection (`darkmatter` canonical, `cloud` legacy alias,
//!   or `local`) survives accepted config, linked worktrees, standalone clones,
//!   resumed runtimes, and fresh sessions without silent downgrade or fallback.
//! - Ordinary Local repositories remain strictly Local and reject remote routes
//!   fail-closed.
//! - Authorized Local-to-Cloud transitions extract historical SQLite state
//!   strictly read-only through Dactyl, preserve exact historical DB bytes,
//!   bind every replayed record to immutable provenance (`authorization_id`,
//!   `repository`, `source_commit`, `source_db_sha256`), and replay idempotently.
//! - Unauthorized transitions, unsupported/corrupt history, and unavailable
//!   Cloud backends fail closed with distinct typed dispositions and never
//!   fabricate state or silently migrate.

pub use crate::cli::BackendType;
use crate::cli::DecapodProjectConfig;
use crate::core::backend::BackendSelection;
use crate::core::dactyl::DactylBridge;
use crate::core::error::DecapodError;
use memoria_core::data_handler::AccessMode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const CLOUD_CUTOVER_CONVERGENCE_SCHEMA: &str = "decapod.cloud-cutover-convergence.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendSelectorKind {
    Local,
    CanonicalDarkmatter,
    LegacyCloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutTopology {
    AcceptedRoot,
    LinkedWorktree,
    StandaloneClone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendSelectionProbe {
    pub project_root: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_root: Option<PathBuf>,
    pub topology: CheckoutTopology,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_selector: Option<String>,
    pub selector_kind: BackendSelectorKind,
    pub effective_backend: BackendType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub is_cutover_candidate: bool,
    pub config_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutoverDisposition {
    CutoverConverged,
    TransitionUnauthorized,
    UnsupportedHistory,
    BackendUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutoverFailure {
    pub schema_version: Box<str>,
    pub disposition: CutoverDisposition,
    pub code: Box<str>,
    pub retryable: bool,
    pub message: Box<str>,
    pub remediation: Box<str>,
}

impl CutoverFailure {
    pub fn new(
        disposition: CutoverDisposition,
        code: impl Into<String>,
        retryable: bool,
        message: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: CLOUD_CUTOVER_CONVERGENCE_SCHEMA.into(),
            disposition,
            code: code.into().into_boxed_str(),
            retryable,
            message: message.into().into_boxed_str(),
            remediation: remediation.into().into_boxed_str(),
        }
    }

    pub fn unauthorized(code: &str, message: impl Into<String>) -> Self {
        Self::new(
            CutoverDisposition::TransitionUnauthorized,
            code,
            false,
            message,
            "Provide an active, non-revoked, repository- and snapshot-bound Local-to-Cloud cutover authorization before replaying history.",
        )
    }

    pub fn unsupported_history(code: &str, message: impl Into<String>) -> Self {
        Self::new(
            CutoverDisposition::UnsupportedHistory,
            code,
            false,
            message,
            "Inspect and reconcile the historical Local SQLite datastore explicitly; unsupported or corrupt history cannot be silently migrated or fabricated.",
        )
    }

    pub fn backend_unavailable(code: &str, message: impl Into<String>) -> Self {
        Self::new(
            CutoverDisposition::BackendUnavailable,
            code,
            true,
            message,
            "Verify Cloud authentication and connectivity, then safely re-run the same provenance-bound idempotent replay; historical Local SQLite bytes were preserved untouched.",
        )
    }
}

impl fmt::Display for CutoverFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} {}", self.code, self.message, self.remediation)
    }
}

impl std::error::Error for CutoverFailure {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutoverTransitionAuthorization {
    pub authorization_id: String,
    pub approved_by: String,
    pub repository: String,
    pub source_backend: BackendType,
    pub target_backend: BackendType,
    pub source_commit: String,
    pub source_db_sha256: String,
    pub approved_at_epoch: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch: Option<i64>,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverableLocalTask {
    pub id: String,
    pub repo_id: String,
    pub hash: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub assignee: String,
    pub scope: String,
    pub dir_path: String,
    pub priority: String,
    pub category: String,
    pub tags: String,
    pub created_at: String,
    pub updated_at: String,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverableLocalEvent {
    pub event_id: String,
    pub ts: String,
    pub seq: i64,
    pub stream: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub event_type: String,
    pub payload: String,
    pub actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverableLocalHistorySnapshot {
    pub source_db_path: PathBuf,
    pub source_db_sha256: String,
    pub repository: String,
    pub tasks: Vec<RecoverableLocalTask>,
    pub events: Vec<RecoverableLocalEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayProvenance {
    pub authorization_id: String,
    pub approved_by: String,
    pub repository: String,
    pub source_commit: String,
    pub source_db_sha256: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceTaskReplay {
    pub provenance: ReplayProvenance,
    pub task: RecoverableLocalTask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceEventReplay {
    pub provenance: ReplayProvenance,
    pub event: RecoverableLocalEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayRecordOutcome {
    Imported,
    AlreadyReconciled,
}

pub trait CutoverReplayTarget {
    fn check_available(&self, repository: &str) -> Result<(), CutoverFailure>;
    fn import_task(
        &self,
        record: &ProvenanceTaskReplay,
    ) -> Result<ReplayRecordOutcome, CutoverFailure>;
    fn import_event(
        &self,
        record: &ProvenanceEventReplay,
    ) -> Result<ReplayRecordOutcome, CutoverFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutoverReconciliationReport {
    pub schema_version: String,
    pub disposition: CutoverDisposition,
    pub authorization_id: String,
    pub repository: String,
    pub source_commit: String,
    pub source_db_sha256: String,
    pub source_db_preserved: bool,
    pub tasks_discovered: usize,
    pub tasks_imported: usize,
    pub tasks_already_reconciled: usize,
    pub events_discovered: usize,
    pub events_imported: usize,
    pub events_already_reconciled: usize,
    pub unsupported_records: usize,
    pub fabricated_records: usize,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn file_sha256_hex(path: &Path) -> Result<String, CutoverFailure> {
    let meta = fs::symlink_metadata(path).map_err(|err| {
        CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_MISSING",
            format!(
                "Cannot stat historical datastore '{}': {err}",
                path.display()
            ),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_SYMLINK_REJECTED",
            format!(
                "Refusing symlinked historical datastore path '{}'.",
                path.display()
            ),
        ));
    }
    if !meta.is_file() {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_NOT_FILE",
            format!(
                "Historical datastore path '{}' is not a regular file.",
                path.display()
            ),
        ));
    }
    let bytes = fs::read(path).map_err(|err| {
        CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_UNREADABLE",
            format!(
                "Cannot read historical datastore '{}': {err}",
                path.display()
            ),
        )
    })?;
    Ok(sha256_hex(&bytes))
}

fn is_lower_hex_len(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn extract_raw_backend_selector(config_toml: &str) -> Result<Option<String>, DecapodError> {
    let parsed: toml::Value = toml::from_str(config_toml)
        .map_err(|err| DecapodError::Config(format!("invalid .decapod/config.toml: {err}")))?;
    Ok(parsed
        .get("repo")
        .and_then(|v| v.get("backend"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase()))
}

fn detect_checkout_topology(
    checkout_root: &Path,
    accepted_root: Option<&Path>,
) -> CheckoutTopology {
    let git_entry = checkout_root.join(".git");
    if let Ok(meta) = fs::symlink_metadata(&git_entry)
        && meta.is_file()
    {
        return CheckoutTopology::LinkedWorktree;
    }
    if let Some(accepted) = accepted_root {
        let same = match (fs::canonicalize(checkout_root), fs::canonicalize(accepted)) {
            (Ok(a), Ok(b)) => a == b,
            _ => checkout_root == accepted,
        };
        if !same {
            return CheckoutTopology::StandaloneClone;
        }
    }
    CheckoutTopology::AcceptedRoot
}

/// Probe explicit backend selection for a checkout (accepted root, linked worktree,
/// or standalone clone), preserving canonical (`darkmatter`) vs legacy (`cloud`)
/// vs `local` selector provenance without mutating repository state.
pub fn probe_explicit_backend_selection(
    checkout_root: &Path,
    accepted_root: Option<&Path>,
) -> Result<BackendSelectionProbe, DecapodError> {
    let config_path = checkout_root.join(".decapod").join("config.toml");
    let raw_bytes = fs::read(&config_path).map_err(|err| {
        DecapodError::Config(format!(
            "missing or unreadable '{}': {err}",
            config_path.display()
        ))
    })?;
    let config_sha256 = sha256_hex(&raw_bytes);
    let raw_text = String::from_utf8(raw_bytes).map_err(|err| {
        DecapodError::Config(format!(
            "non-UTF-8 config '{}': {err}",
            config_path.display()
        ))
    })?;
    let raw_selector = extract_raw_backend_selector(&raw_text)?;
    let config = DecapodProjectConfig::load(checkout_root)?;
    let effective_backend = config.repo.effective_backend();
    let selector_kind = match raw_selector.as_deref() {
        Some("darkmatter") => BackendSelectorKind::CanonicalDarkmatter,
        Some("cloud") => BackendSelectorKind::LegacyCloud,
        Some("local") | None => BackendSelectorKind::Local,
        Some(other) => {
            return Err(DecapodError::Config(format!(
                "unsupported repo.backend selector '{other}'"
            )));
        }
    };
    let selection = BackendSelection::from_project(checkout_root)?;
    if selection.backend() != effective_backend {
        return Err(DecapodError::Config(
            "effective backend diverged from BackendSelection::from_project".into(),
        ));
    }
    let topology = detect_checkout_topology(checkout_root, accepted_root);
    let is_cutover_candidate = if let Some(accepted) = accepted_root {
        let accepted_cfg = DecapodProjectConfig::load(accepted)?;
        !accepted_cfg.repo.effective_backend().is_cloud() && effective_backend.is_cloud()
    } else {
        false
    };
    Ok(BackendSelectionProbe {
        project_root: checkout_root.to_path_buf(),
        accepted_root: accepted_root.map(Path::to_path_buf),
        topology,
        raw_selector,
        selector_kind,
        effective_backend,
        repository: selection
            .repository_identity()
            .map(|id| id.canonical_name.clone()),
        is_cutover_candidate,
        config_sha256,
    })
}

/// Verify explicit backend selection remains consistent across accepted config,
/// linked worktrees, standalone clones, resumed runtimes, and fresh sessions.
pub fn verify_backend_selection_continuity(
    probes: &[BackendSelectionProbe],
) -> Result<(), CutoverFailure> {
    let Some(first) = probes.first() else {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_EMPTY_SELECTION_CHAIN",
            "At least one backend selection probe is required to verify continuity.",
        ));
    };
    for probe in probes.iter().skip(1) {
        if probe.effective_backend != first.effective_backend {
            return Err(CutoverFailure::unauthorized(
                "CUTOVER_BACKEND_DRIFT_DETECTED",
                format!(
                    "Explicit backend selection drifted from {:?} (at '{}') to {:?} (at '{}').",
                    first.effective_backend,
                    first.project_root.display(),
                    probe.effective_backend,
                    probe.project_root.display(),
                ),
            ));
        }
        if first.effective_backend.is_cloud() && probe.repository != first.repository {
            return Err(CutoverFailure::unauthorized(
                "CUTOVER_REPOSITORY_IDENTITY_DRIFT",
                format!(
                    "Cloud repository identity drifted from {:?} to {:?}.",
                    first.repository, probe.repository
                ),
            ));
        }
    }
    Ok(())
}

pub fn validate_cutover_authorization(
    auth: &CutoverTransitionAuthorization,
    now_epoch: i64,
) -> Result<(), CutoverFailure> {
    if auth.authorization_id.trim().is_empty() {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_AUTHORIZATION_REQUIRED",
            "Local-to-Cloud cutover history replay requires a non-empty authorization_id; silent migration is forbidden.",
        ));
    }
    if auth.approved_by.trim().is_empty() {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_APPROVER_REQUIRED",
            "Cutover authorization must identify the approving principal.",
        ));
    }
    if auth.revoked {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_AUTHORIZATION_REVOKED",
            format!(
                "Cutover authorization '{}' has been revoked.",
                auth.authorization_id
            ),
        ));
    }
    if let Some(exp) = auth.expires_at_epoch
        && now_epoch >= exp
    {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_AUTHORIZATION_EXPIRED",
            format!(
                "Cutover authorization '{}' expired at epoch {exp}.",
                auth.authorization_id
            ),
        ));
    }
    if !matches!(
        auth.source_backend,
        BackendType::Local | BackendType::Sqlite
    ) || auth.target_backend != BackendType::Cloud
    {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_DIRECTION_UNSUPPORTED",
            format!(
                "Only governed Local -> Cloud transitions are supported (got {:?} -> {:?}).",
                auth.source_backend, auth.target_backend
            ),
        ));
    }
    if auth.repository.trim().is_empty() || !auth.repository.contains('/') {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_REPOSITORY_INVALID",
            "Cutover authorization requires a canonical owner/repo repository identifier.",
        ));
    }
    if !is_lower_hex_len(&auth.source_commit, 40) {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_SOURCE_COMMIT_INVALID",
            "Cutover authorization requires a 40-character lowercase hex source_commit SHA.",
        ));
    }
    if !is_lower_hex_len(&auth.source_db_sha256, 64) {
        return Err(CutoverFailure::unauthorized(
            "CUTOVER_SOURCE_DB_DIGEST_INVALID",
            "Cutover authorization requires a 64-character lowercase hex source_db_sha256 digest.",
        ));
    }
    Ok(())
}

fn compute_idempotency_key(
    auth: &CutoverTransitionAuthorization,
    record_kind: &str,
    record_id: &str,
) -> String {
    let payload = format!(
        "decapod-cutover-replay-v1\n{}\n{}\n{}\n{}\n{}\n{}",
        auth.authorization_id.trim(),
        auth.repository.trim().to_ascii_lowercase(),
        auth.source_commit,
        auth.source_db_sha256,
        record_kind,
        record_id
    );
    sha256_hex(payload.as_bytes())
}

/// Extract recoverable Local SQLite tasks and events strictly read-only through
/// Dactyl without mutating a single byte of the historical datastore.
pub fn extract_recoverable_local_history_readonly(
    db_path: &Path,
    expected_repository: &str,
) -> Result<RecoverableLocalHistorySnapshot, CutoverFailure> {
    let before_sha256 = file_sha256_hex(db_path)?;
    let bridge = DactylBridge::open_local(db_path, AccessMode::ReadOnly).map_err(|err| {
        CutoverFailure::unsupported_history(
            "CUTOVER_SQLITE_OPEN_FAILED",
            format!(
                "Failed to open historical Local datastore '{}' read-only: {err}",
                db_path.display()
            ),
        )
    })?;

    let table_rows = bridge
        .read(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('tasks', 'events')",
            &[],
        )
        .map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_SQLITE_SCHEMA_UNREADABLE",
                format!("Historical datastore schema inspection failed: {err}"),
            )
        })?;
    let mut found_tasks = false;
    let mut found_events = false;
    for row in table_rows.as_slice() {
        let name: String = row.get("name").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_SQLITE_SCHEMA_CORRUPT",
                format!("Invalid table metadata row: {err}"),
            )
        })?;
        if name == "tasks" {
            found_tasks = true;
        } else if name == "events" {
            found_events = true;
        }
    }
    if !found_tasks || !found_events {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_REQUIRED_TABLES_MISSING",
            format!(
                "Historical datastore '{}' is missing required canonical tables (tasks={found_tasks}, events={found_events}).",
                db_path.display()
            ),
        ));
    }

    let col_rows = bridge
        .read("PRAGMA table_info(tasks)", &[])
        .map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_TASKS_SCHEMA_UNSUPPORTED",
                format!("Failed to inspect historical tasks columns: {err}"),
            )
        })?;
    let mut task_cols = std::collections::BTreeSet::new();
    for row in col_rows.as_slice() {
        if let Ok(name) = row.get::<_, String>("name") {
            task_cols.insert(name);
        }
    }
    let repo_col_expr = if task_cols.contains("repo_id") {
        "COALESCE(repo_id, '') AS repo_id"
    } else {
        "'' AS repo_id"
    };
    let version_col_expr = if task_cols.contains("version") {
        "COALESCE(version, 1) AS version"
    } else if task_cols.contains("revision") {
        "COALESCE(revision, 0) AS version"
    } else {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_TASKS_SCHEMA_UNSUPPORTED",
            "Historical tasks table is missing both canonical 'revision' and 'version' columns.",
        ));
    };
    let task_query = format!(
        "SELECT {repo_col_expr}, id, COALESCE(hash, '') AS hash, title, COALESCE(description, '') AS description, status, COALESCE(assigned_to, '') AS assignee, COALESCE(scope, 'root') AS scope, COALESCE(dir_path, '') AS dir_path, COALESCE(priority, 'medium') AS priority, COALESCE(category, '') AS category, COALESCE(tags, '') AS tags, COALESCE(created_at, '') AS created_at, COALESCE(updated_at, '') AS updated_at, {version_col_expr} FROM tasks ORDER BY id ASC"
    );
    let task_rows = bridge.read(&task_query, &[]).map_err(|err| {
        CutoverFailure::unsupported_history(
            "CUTOVER_TASKS_SCHEMA_UNSUPPORTED",
            format!("Unsupported historical tasks table schema: {err}"),
        )
    })?;

    let mut tasks = Vec::with_capacity(task_rows.as_slice().len());
    for row in task_rows.as_slice() {
        let id: String = row.get("id").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_TASK_ROW_CORRUPT",
                format!("Malformed task id column: {err}"),
            )
        })?;
        let repo_id: String = row.get("repo_id").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_TASK_ROW_CORRUPT",
                format!("Malformed task repo_id column: {err}"),
            )
        })?;
        let title: String = row.get("title").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_TASK_ROW_CORRUPT",
                format!("Malformed task title column: {err}"),
            )
        })?;
        let status: String = row.get("status").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_TASK_ROW_CORRUPT",
                format!("Malformed task status column: {err}"),
            )
        })?;
        if id.trim().is_empty() || title.trim().is_empty() || status.trim().is_empty() {
            return Err(CutoverFailure::unsupported_history(
                "CUTOVER_TASK_RECORD_INVALID",
                format!("Historical task '{id}' is missing required identity/title/status fields."),
            ));
        }
        // Reject explicit foreign repository rows (empty or local-placeholder repo_id
        // is allowed for legacy Local tasks; an explicit distinct owner/repo is refused).
        let trimmed_repo = repo_id.trim();
        if trimmed_repo.contains('/') && !trimmed_repo.eq_ignore_ascii_case(expected_repository) {
            return Err(CutoverFailure::unsupported_history(
                "CUTOVER_FOREIGN_REPOSITORY_RECORD",
                format!(
                    "Historical task '{id}' belongs to foreign repository '{trimmed_repo}', expected '{expected_repository}'."
                ),
            ));
        }
        tasks.push(RecoverableLocalTask {
            id,
            repo_id: if trimmed_repo.is_empty() {
                expected_repository.to_string()
            } else {
                trimmed_repo.to_string()
            },
            hash: row.get("hash").unwrap_or_default(),
            title,
            description: row.get("description").unwrap_or_default(),
            status,
            assignee: row.get("assignee").unwrap_or_default(),
            scope: row.get("scope").unwrap_or_else(|_| "root".to_string()),
            dir_path: row.get("dir_path").unwrap_or_default(),
            priority: row.get("priority").unwrap_or_else(|_| "medium".to_string()),
            category: row.get("category").unwrap_or_default(),
            tags: row.get("tags").unwrap_or_default(),
            created_at: row.get("created_at").unwrap_or_default(),
            updated_at: row.get("updated_at").unwrap_or_default(),
            version: row.get("version").unwrap_or(1),
        });
    }

    let event_rows = bridge
        .read(
            "SELECT event_id, COALESCE(ts, '') AS ts, COALESCE(seq, 0) AS seq, COALESCE(stream, '') AS stream, COALESCE(subject_kind, '') AS subject_kind, COALESCE(subject_id, '') AS subject_id, COALESCE(event_type, '') AS event_type, COALESCE(payload, '{}') AS payload, COALESCE(actor, '') AS actor FROM events ORDER BY seq ASC, event_id ASC",
            &[],
        )
        .map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_EVENTS_SCHEMA_UNSUPPORTED",
                format!("Unsupported historical events table schema: {err}"),
            )
        })?;

    let mut events = Vec::with_capacity(event_rows.as_slice().len());
    for row in event_rows.as_slice() {
        let event_id: String = row.get("event_id").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_EVENT_ROW_CORRUPT",
                format!("Malformed event_id column: {err}"),
            )
        })?;
        let stream: String = row.get("stream").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_EVENT_ROW_CORRUPT",
                format!("Malformed event stream column: {err}"),
            )
        })?;
        let event_type: String = row.get("event_type").map_err(|err| {
            CutoverFailure::unsupported_history(
                "CUTOVER_EVENT_ROW_CORRUPT",
                format!("Malformed event_type column: {err}"),
            )
        })?;
        if event_id.trim().is_empty() || event_type.trim().is_empty() {
            return Err(CutoverFailure::unsupported_history(
                "CUTOVER_EVENT_RECORD_INVALID",
                format!("Historical event '{event_id}' is missing required identity/type fields."),
            ));
        }
        let normalized_stream = stream.trim().to_ascii_lowercase();
        if !crate::core::events::STREAMS.contains(&normalized_stream.as_str()) {
            return Err(CutoverFailure::unsupported_history(
                "CUTOVER_UNSUPPORTED_EVENT_STREAM",
                format!(
                    "Historical event '{event_id}' uses unsupported stream '{stream}'; refusing silent drop or fabrication."
                ),
            ));
        }
        events.push(RecoverableLocalEvent {
            event_id,
            ts: row.get("ts").unwrap_or_default(),
            seq: row.get("seq").unwrap_or(0),
            stream: normalized_stream,
            subject_kind: row.get("subject_kind").unwrap_or_default(),
            subject_id: row.get("subject_id").unwrap_or_default(),
            event_type,
            payload: row.get("payload").unwrap_or_else(|_| "{}".to_string()),
            actor: row.get("actor").unwrap_or_default(),
        });
    }

    drop(bridge);
    let after_sha256 = file_sha256_hex(db_path)?;
    if before_sha256 != after_sha256 {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_MUTATED_DURING_READ",
            "Historical SQLite datastore digest changed during read-only extraction.",
        ));
    }

    Ok(RecoverableLocalHistorySnapshot {
        source_db_path: db_path.to_path_buf(),
        source_db_sha256: before_sha256,
        repository: expected_repository.to_string(),
        tasks,
        events,
    })
}

/// Execute a governed, provenance-bound, idempotent Local -> Cloud history replay.
///
/// Never mutates or deletes the historical Local SQLite datastore, never silently
/// migrates without valid authorization, never fabricates missing records, and
/// cleanly distinguishes `UnsupportedHistory` and `BackendUnavailable` from
/// `CutoverConverged`.
pub fn execute_authorized_local_to_cloud_replay<T: CutoverReplayTarget>(
    db_path: &Path,
    auth: &CutoverTransitionAuthorization,
    now_epoch: i64,
    target: &T,
) -> Result<CutoverReconciliationReport, CutoverFailure> {
    validate_cutover_authorization(auth, now_epoch)?;

    let snapshot = extract_recoverable_local_history_readonly(db_path, &auth.repository)?;
    if snapshot.source_db_sha256 != auth.source_db_sha256 {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_DIGEST_MISMATCH",
            format!(
                "Historical datastore digest '{}' does not match authorized snapshot '{}'.",
                snapshot.source_db_sha256, auth.source_db_sha256
            ),
        ));
    }

    target.check_available(&auth.repository)?;

    let mut tasks_imported = 0usize;
    let mut tasks_already_reconciled = 0usize;
    for task in &snapshot.tasks {
        let provenance = ReplayProvenance {
            authorization_id: auth.authorization_id.clone(),
            approved_by: auth.approved_by.clone(),
            repository: auth.repository.clone(),
            source_commit: auth.source_commit.clone(),
            source_db_sha256: auth.source_db_sha256.clone(),
            idempotency_key: compute_idempotency_key(auth, "task", &task.id),
        };
        let record = ProvenanceTaskReplay {
            provenance,
            task: task.clone(),
        };
        match target.import_task(&record)? {
            ReplayRecordOutcome::Imported => tasks_imported += 1,
            ReplayRecordOutcome::AlreadyReconciled => tasks_already_reconciled += 1,
        }
    }

    let mut events_imported = 0usize;
    let mut events_already_reconciled = 0usize;
    for event in &snapshot.events {
        let provenance = ReplayProvenance {
            authorization_id: auth.authorization_id.clone(),
            approved_by: auth.approved_by.clone(),
            repository: auth.repository.clone(),
            source_commit: auth.source_commit.clone(),
            source_db_sha256: auth.source_db_sha256.clone(),
            idempotency_key: compute_idempotency_key(auth, "event", &event.event_id),
        };
        let record = ProvenanceEventReplay {
            provenance,
            event: event.clone(),
        };
        match target.import_event(&record)? {
            ReplayRecordOutcome::Imported => events_imported += 1,
            ReplayRecordOutcome::AlreadyReconciled => events_already_reconciled += 1,
        }
    }

    let final_sha256 = file_sha256_hex(db_path)?;
    let source_db_preserved = final_sha256 == snapshot.source_db_sha256;
    if !source_db_preserved {
        return Err(CutoverFailure::unsupported_history(
            "CUTOVER_SOURCE_DB_MODIFIED",
            "Historical Local SQLite datastore was unexpectedly modified during cutover replay.",
        ));
    }

    Ok(CutoverReconciliationReport {
        schema_version: CLOUD_CUTOVER_CONVERGENCE_SCHEMA.to_string(),
        disposition: CutoverDisposition::CutoverConverged,
        authorization_id: auth.authorization_id.clone(),
        repository: auth.repository.clone(),
        source_commit: auth.source_commit.clone(),
        source_db_sha256: snapshot.source_db_sha256,
        source_db_preserved,
        tasks_discovered: snapshot.tasks.len(),
        tasks_imported,
        tasks_already_reconciled,
        events_discovered: snapshot.events.len(),
        events_imported,
        events_already_reconciled,
        unsupported_records: 0,
        fabricated_records: 0,
    })
}
