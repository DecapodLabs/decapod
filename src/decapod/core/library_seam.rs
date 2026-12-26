//! Qualified native Rust library seam for agent-runtime integration (#2214).
//!
//! This module defines the additive, backward-compatible typed library contract
//! layered strictly over Decapod's existing single authoritative kernel owners.
//! It introduces no second policy engine, no background daemon, no global
//! mutable session cache, no `std::process::exit`, and no `set_current_dir`.

use crate::cli::{BackendType, DecapodProjectConfig};
use crate::core::error::DecapodError;
use crate::core::interop::{
    self, INTEROP_PROFILE_ID, INTEROP_PROFILE_VERSION, ImplementationStatus, NegotiationRequest,
    ProfileStatus, SUPPORTED_PROFILE_VERSIONS,
};
use crate::core::store::find_governance_root;
use crate::core::workspace;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Schema version for typed native Rust library seam reports and receipts.
pub const LIBRARY_SEAM_SCHEMA_VERSION: &str = "1.0.0";

/// Classification of a candidate project directory discovered strictly read-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryProjectState {
    /// No `.decapod` governance directory exists inside the repository boundary.
    Uninitialized,
    /// Managed `.decapod` project exists, is writable, trusted, and compatible with this kernel.
    ManagedCompatible,
    /// `.decapod` exists but config/version metadata is missing, stale, or incompatible.
    StaleOrIncompatible,
    /// Directory or `.decapod` metadata fails trust/integrity checks (e.g., symlink escape, corrupt config).
    Untrusted,
    /// Target directory or `.decapod` governance directory is read-only; no writes may be attempted.
    ReadOnly,
    /// Project is configured for Darkmatter and requires explicit Darkmatter authentication.
    CloudAuthRequired,
}

/// Strictly read-only discovery report returned by [`discover_project_library`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryProjectDiscovery {
    pub schema_version: String,
    pub state: LibraryProjectState,
    pub invocation_dir: PathBuf,
    pub project_root: Option<PathBuf>,
    pub governance_root: Option<PathBuf>,
    pub git_detected: bool,
    pub in_worktree: bool,
    pub decapod_dir_present: bool,
    pub config_present: bool,
    pub detected_version: Option<String>,
    pub kernel_version: String,
    pub backend: String,
    pub generated_entrypoints: Vec<String>,
    pub writable: bool,
    pub trust_reasons: Vec<String>,
    pub actionable_recovery: Vec<String>,
}

/// Explicit request for one-time or idempotent project initialization via
/// [`crate::initialize_project_library`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryInitRequest {
    pub cwd: PathBuf,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub opt_out: bool,
    #[serde(default)]
    pub force: bool,
    #[serde(default = "default_true")]
    pub specs: bool,
    #[serde(default)]
    pub ci: bool,
    #[serde(default)]
    pub container_workspaces: bool,
    #[serde(default = "default_true")]
    pub init_git: bool,
    #[serde(default)]
    pub product_name: Option<String>,
    #[serde(default)]
    pub product_summary: Option<String>,
    #[serde(default)]
    pub entrypoints: Vec<String>,
    /// Explicit Local-only default (`false`). Cloud enrollment is never implicit.
    #[serde(default)]
    pub allow_cloud_backend: bool,
}

fn default_true() -> bool {
    true
}

impl Default for LibraryInitRequest {
    fn default() -> Self {
        Self {
            cwd: PathBuf::new(),
            dry_run: false,
            opt_out: false,
            force: false,
            specs: true,
            ci: false,
            container_workspaces: false,
            init_git: true,
            product_name: None,
            product_summary: None,
            entrypoints: Vec::new(),
            allow_cloud_backend: false,
        }
    }
}

impl LibraryInitRequest {
    /// Construct an explicit Local-only initialization request for `cwd`.
    pub fn local(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            ..Self::default()
        }
    }
}

/// Result of [`crate::initialize_project_library`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryInitReport {
    pub schema_version: String,
    pub project_root: PathBuf,
    pub already_initialized: bool,
    pub dry_run: bool,
    pub backend: String,
    pub kernel_version: String,
    pub preserved_files: Vec<String>,
    pub created_or_updated_entrypoints: Vec<String>,
    pub reconciliation_status: String,
    /// Initialization never proves completion or publication readiness.
    pub proof_ready: bool,
    pub warnings: Vec<String>,
}

/// Caller-scoped Local session receipt returned by [`crate::acquire_session_library`].
///
/// The secret `session_password` is redacted in `Debug` output and is never stored
/// in process-global `SESSION_P_VAL` or environment variables.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySessionReceipt {
    pub schema_version: String,
    pub project_root: PathBuf,
    pub agent_id: String,
    pub backend: String,
    pub token: String,
    pub session_password: String,
    pub issued_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub reused: bool,
}

impl fmt::Debug for LibrarySessionReceipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibrarySessionReceipt")
            .field("schema_version", &self.schema_version)
            .field("project_root", &self.project_root)
            .field("agent_id", &self.agent_id)
            .field("backend", &self.backend)
            .field("token", &self.token)
            .field("session_password", &"<redacted>")
            .field("issued_at_epoch_secs", &self.issued_at_epoch_secs)
            .field("expires_at_epoch_secs", &self.expires_at_epoch_secs)
            .field("reused", &self.reused)
            .finish()
    }
}

/// Host compatibility declaration submitted to [`negotiate_library_compatibility`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryHostContract {
    pub host_id: String,
    pub host_version: String,
    /// Semver comparator expression (e.g., `"^0.174.0"`, `">=0.174.0, <0.175.0"`, `"0.174.3"`, `"*"`).
    pub expected_kernel_version_range: String,
    /// Requested Decapod interop profile version (e.g., `"v1"`).
    pub interop_profile_version: String,
    #[serde(default)]
    pub required_ops: Vec<String>,
    #[serde(default)]
    pub optional_ops: Vec<String>,
    #[serde(default)]
    pub required_profiles: Vec<String>,
}

/// Operation-level qualification entry inside [`LibraryCompatibilityVerdict`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOperationSupport {
    pub op: String,
    pub supported: bool,
    pub read_only: Option<bool>,
    pub session_required: Option<bool>,
    pub qualified_for_library: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Profile-level qualification entry inside [`LibraryCompatibilityVerdict`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryProfileSupport {
    pub profile_id: String,
    pub status: String,
    pub missing_ops: Vec<String>,
}

/// Deterministic, read-only compatibility verdict returned by [`negotiate_library_compatibility`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryCompatibilityVerdict {
    pub schema_version: String,
    pub compatible: bool,
    pub kernel_version: String,
    pub interop_profile_id: String,
    pub interop_profile_version: String,
    pub supported_profile_versions: Vec<String>,
    pub kernel_version_compatible: bool,
    pub interop_profile_compatible: bool,
    pub operation_matrix: Vec<LibraryOperationSupport>,
    pub profile_matrix: Vec<LibraryProfileSupport>,
    pub unsupported_required_ops: Vec<String>,
    pub unqualified_required_ops: Vec<String>,
    pub omitted_optional_ops: Vec<String>,
    pub refusal_reasons: Vec<String>,
    pub migration_guidance: Vec<String>,
    pub rollback_guidance: Vec<String>,
    pub authority_note: String,
}

/// Contain any panic at the public Rust library boundary so untrusted or malformed
/// caller inputs never unwind across embedded host boundaries.
pub(crate) fn run_library_boundary<T, F>(op: &str, f: F) -> Result<T, DecapodError>
where
    F: FnOnce() -> Result<T, DecapodError>,
{
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => {
            let detail = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            Err(DecapodError::ValidationError(format!(
                "LIBRARY_BOUNDARY_PANIC: contained panic in '{op}': {detail}"
            )))
        }
    }
}

/// Cooperative cancellation check before any mutating or I/O side effect.
pub(crate) fn check_cancelled_pre_effect(
    cancelled: Option<&AtomicBool>,
) -> Result<(), DecapodError> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(DecapodError::ValidationError(
            "CANCELLED_PRE_EFFECT: library operation cancelled by caller before mutating state"
                .to_string(),
        ));
    }
    Ok(())
}

/// Cooperative cancellation check after a potentially mutating boundary.
///
/// For mutating operations, distinguishes post-effect cancellation as uncertain
/// so callers reconcile authoritative repository state before retrying.
pub(crate) fn check_cancelled_post_effect(
    cancelled: Option<&AtomicBool>,
    mutating: bool,
) -> Result<(), DecapodError> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        if mutating {
            return Err(DecapodError::ValidationError(
                "CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED: cancellation observed after mutating boundary; inspect authoritative repository state before retrying"
                    .to_string(),
            ));
        }
        return Err(DecapodError::ValidationError(
            "CANCELLED_PRE_EFFECT: read-only library operation cancelled by caller".to_string(),
        ));
    }
    Ok(())
}

/// Return true if `op` is classified as mutating in the authoritative interop manifest.
pub(crate) fn is_op_mutating(op: &str) -> bool {
    let manifest = interop::builtin_manifest();
    let target_id = format!("rpc:{op}");
    manifest
        .capabilities
        .iter()
        .find(|c| c.id == target_id)
        .and_then(|c| c.implementation.as_ref())
        .is_some_and(|m| !m.read_only)
}

/// Determine whether a registered RPC op is qualified for direct in-process
/// execution via [`crate::execute_library_rpc`].
///
/// Operations that are CLI-only (governed database maintenance subcommands and
/// hosted Cloud admin RPCs requiring external auth carriers) are reported
/// honestly as unqualified rather than silently failing or overclaiming.
pub(crate) fn library_op_qualification(op: &str) -> Result<(), &'static str> {
    if !interop::RPC_OPS.contains(&op) {
        return Err("operation is not registered in Decapod RPC_OPS");
    }
    if op.starts_with("data.database.") || op == "data.compact" {
        return Err(
            "governed database maintenance operations are CLI-dispatched and not qualified for direct in-process library RPC",
        );
    }
    if op.starts_with("cloud.") {
        return Err(
            "hosted Cloud administration operations require explicit CLI/Darkmatter auth transport and are not qualified for Local in-process library RPC",
        );
    }
    Ok(())
}

/// Validate an explicit caller `agent_id` for native library operations.
pub(crate) fn is_valid_library_agent_id(agent_id: &str) -> bool {
    let trimmed = agent_id.trim();
    !trimmed.is_empty()
        && trimmed == agent_id
        && trimmed != "unknown"
        && trimmed.len() <= 128
        && !trimmed.starts_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:/".contains(&b))
        && crate::core::trace::redact_string(trimmed) == trimmed
}

/// Check writability of `path` strictly read-only (metadata/permission inspection
/// without creating, touching, or deleting any file).
pub(crate) fn path_is_writable_readonly_check(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.permissions().readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if (mode & 0o222) == 0 {
            return false;
        }
    }
    true
}

/// Acquire an advisory exclusive lock in the OS temp directory keyed by the
/// canonicalized target path so concurrent first-use `initialize_project_library`
/// callers serialize cleanly without leaving lockfiles inside the repository.
pub(crate) fn acquire_init_lock(target_dir: &Path) -> Result<File, DecapodError> {
    let canonical = fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    let lock_dir = std::env::temp_dir().join("decapod-library-init-locks");
    fs::create_dir_all(&lock_dir).map_err(DecapodError::IoError)?;
    let lock_path = lock_dir.join(format!("{digest}.lock"));
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(DecapodError::IoError)?;
    file.lock_exclusive().map_err(DecapodError::IoError)?;
    Ok(file)
}

fn find_repo_bounded_decapod_root(start_dir: &Path) -> (Option<PathBuf>, bool) {
    let mut cursor = start_dir.to_path_buf();
    let mut saw_git = false;
    loop {
        if cursor.join(".git").exists() {
            saw_git = true;
        }
        if cursor.join(".decapod").exists() {
            return (Some(cursor), saw_git);
        }
        // Stop at the nearest Git repository boundary so an uninitialized nested
        // repository does not silently inherit a parent directory's `.decapod`.
        if saw_git {
            return (None, true);
        }
        if !cursor.pop() {
            return (None, false);
        }
    }
}

fn detect_entrypoints_readonly(project_root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for name in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let p = project_root.join(name);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
            found.push(name.to_string());
        }
    }
    found
}

fn detect_repo_decapod_version_readonly(project_root: &Path) -> Option<String> {
    // 1. Check AGENTS.md release header comment (`<!-- decapod-release: X.Y.Z -->`).
    if let Ok(raw) = fs::read_to_string(project_root.join("AGENTS.md")) {
        for line in raw.lines().take(5) {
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
    // 2. Check `.decapod/managed/Dockerfile.decapod` (`ARG DECAPOD_VERSION=X.Y.Z`).
    if let Ok(raw) = fs::read_to_string(project_root.join(".decapod/managed/Dockerfile.decapod")) {
        for line in raw.lines() {
            if let Some(ver) = line.trim().strip_prefix("ARG DECAPOD_VERSION=") {
                let v = ver.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    // 3. Check `.decapod/managed/version_counter.json` if present.
    if let Ok(raw) = fs::read_to_string(project_root.join(".decapod/managed/version_counter.json"))
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(v) = val
            .get("decapod_version")
            .or_else(|| val.get("version"))
            .and_then(|v| v.as_str())
        && !v.trim().is_empty()
    {
        return Some(v.trim().to_string());
    }
    None
}

fn parse_semver_triple(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw.trim().trim_start_matches('v');
    let base = cleaned.split(['-', '+']).next()?;
    let mut parts = base.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn semver_satisfies_clause(version: (u64, u64, u64), clause: &str) -> Result<bool, String> {
    let clause = clause.trim();
    if clause.is_empty() || clause == "*" {
        return Ok(true);
    }
    if let Some(rest) = clause.strip_prefix(">=") {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version >= target);
    }
    if let Some(rest) = clause.strip_prefix("<=") {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version <= target);
    }
    if let Some(rest) = clause.strip_prefix('>') {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version > target);
    }
    if let Some(rest) = clause.strip_prefix('<') {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version < target);
    }
    if let Some(rest) = clause.strip_prefix('=') {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version == target);
    }
    if let Some(rest) = clause.strip_prefix('^') {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        if version < target {
            return Ok(false);
        }
        let upper = if target.0 > 0 {
            (target.0 + 1, 0, 0)
        } else if target.1 > 0 {
            (0, target.1 + 1, 0)
        } else {
            (0, 0, target.2 + 1)
        };
        return Ok(version < upper);
    }
    if let Some(rest) = clause.strip_prefix('~') {
        let target = parse_semver_triple(rest)
            .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
        return Ok(version >= target && version < (target.0, target.1 + 1, 0));
    }
    let target = parse_semver_triple(clause)
        .ok_or_else(|| format!("invalid semver comparator '{clause}'"))?;
    Ok(version == target)
}

/// Evaluate whether `kernel_version` satisfies `range_expr` (comma-separated clauses).
pub(crate) fn semver_matches_range(kernel_version: &str, range_expr: &str) -> Result<bool, String> {
    let trimmed = range_expr.trim();
    if trimmed.is_empty() {
        return Err("expected_kernel_version_range cannot be empty".to_string());
    }
    let version = parse_semver_triple(kernel_version)
        .ok_or_else(|| format!("unparseable kernel version '{kernel_version}'"))?;
    for clause in trimmed.split(',') {
        if !semver_satisfies_clause(version, clause)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn check_decapod_trust_readonly(project_root: &Path) -> Vec<String> {
    let mut reasons = Vec::new();
    let decapod_dir = project_root.join(".decapod");
    match fs::symlink_metadata(&decapod_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                reasons.push("'.decapod' is a symlink and cannot be trusted".to_string());
            } else if !meta.is_dir() {
                reasons.push("'.decapod' exists but is not a directory".to_string());
            }
        }
        Err(err) => {
            reasons.push(format!("cannot inspect '.decapod': {err}"));
        }
    }
    let config_path = decapod_dir.join("config.toml");
    if let Ok(meta) = fs::symlink_metadata(&config_path) {
        if meta.file_type().is_symlink() {
            reasons.push("'.decapod/config.toml' is a symlink and cannot be trusted".to_string());
        } else if !meta.is_file() {
            reasons.push("'.decapod/config.toml' is not a regular file".to_string());
        }
    }
    let override_path = decapod_dir.join("OVERRIDE.md");
    if let Ok(meta) = fs::symlink_metadata(&override_path)
        && meta.file_type().is_symlink()
    {
        reasons.push("'.decapod/OVERRIDE.md' is a symlink and cannot be trusted".to_string());
    }
    reasons
}

/// Discover Decapod project status strictly read-only.
///
/// Guarantees:
/// - Writes zero bytes to disk (never creates `.decapod`, databases, sessions, or temp files).
/// - Never executes untrusted repository code or hooks.
/// - Never mutates process `cwd`, `SESSION_P_VAL`, or environment variables.
/// - Never unwinds panics across the library boundary.
pub fn discover_project_library(cwd: &Path) -> Result<LibraryProjectDiscovery, DecapodError> {
    run_library_boundary("discover_project_library", || {
        discover_project_library_inner(cwd)
    })
}

fn discover_project_library_inner(cwd: &Path) -> Result<LibraryProjectDiscovery, DecapodError> {
    let kernel_version = crate::library_version().to_string();
    let cwd_meta = fs::symlink_metadata(cwd).map_err(|err| {
        DecapodError::NotFound(format!(
            "PROJECT_PATH_NOT_FOUND: cannot inspect '{}': {err}",
            cwd.display()
        ))
    })?;
    let invocation_dir = fs::canonicalize(cwd).map_err(DecapodError::IoError)?;
    if !invocation_dir.is_dir() {
        return Err(DecapodError::ValidationError(format!(
            "PROJECT_PATH_NOT_DIRECTORY: '{}' is not a directory",
            invocation_dir.display()
        )));
    }
    let _ = cwd_meta;

    let (maybe_root, git_detected) = find_repo_bounded_decapod_root(&invocation_dir);
    let in_worktree = workspace::get_workspace_status(&invocation_dir)
        .map(|s| s.git.in_worktree)
        .unwrap_or(false);

    let Some(project_root) = maybe_root else {
        let writable = path_is_writable_readonly_check(&invocation_dir);
        let (state, recovery) = if !writable {
            (
                LibraryProjectState::ReadOnly,
                vec![
                    "Target directory is read-only; grant write permissions or open a writable copy before initializing Decapod.".to_string(),
                ],
            )
        } else {
            (
                LibraryProjectState::Uninitialized,
                vec![
                    "Repository is not initialized for Decapod; call `initialize_project_library` (explicit Local default) or `decapod init` when authorized.".to_string(),
                ],
            )
        };
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state,
            invocation_dir,
            project_root: None,
            governance_root: None,
            git_detected,
            in_worktree,
            decapod_dir_present: false,
            config_present: false,
            detected_version: None,
            kernel_version,
            backend: "none".to_string(),
            generated_entrypoints: Vec::new(),
            writable,
            trust_reasons: Vec::new(),
            actionable_recovery: recovery,
        });
    };

    let governance_root = find_governance_root(&project_root);
    let has_git = git_detected
        || project_root.join(".git").exists()
        || workspace::get_main_repo_root(&invocation_dir).is_ok();
    let decapod_dir = project_root.join(".decapod");
    let config_path = decapod_dir.join("config.toml");
    let generated_entrypoints = detect_entrypoints_readonly(&project_root);
    let detected_version = detect_repo_decapod_version_readonly(&project_root);
    let mut trust_reasons = check_decapod_trust_readonly(&project_root);

    if !trust_reasons.is_empty() {
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state: LibraryProjectState::Untrusted,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: config_path.exists(),
            detected_version,
            kernel_version,
            backend: "unknown".to_string(),
            generated_entrypoints,
            writable: false,
            trust_reasons,
            actionable_recovery: vec![
                "Inspect and remove untrusted symlink or malformed `.decapod` paths before invoking governed operations.".to_string(),
            ],
        });
    }

    let writable = path_is_writable_readonly_check(&project_root)
        && path_is_writable_readonly_check(&decapod_dir);

    let config_present = config_path.is_file();
    if !config_present {
        let state = if !writable {
            LibraryProjectState::ReadOnly
        } else {
            LibraryProjectState::StaleOrIncompatible
        };
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: false,
            detected_version,
            kernel_version,
            backend: "unknown".to_string(),
            generated_entrypoints,
            writable,
            trust_reasons,
            actionable_recovery: vec![
                "`.decapod/config.toml` is missing; run `initialize_project_library` or `decapod init` to reconcile project configuration.".to_string(),
            ],
        });
    }

    let raw_config = match fs::read_to_string(&config_path) {
        Ok(raw) => raw,
        Err(err) => {
            trust_reasons.push(format!("cannot read '.decapod/config.toml': {err}"));
            return Ok(LibraryProjectDiscovery {
                schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
                state: LibraryProjectState::Untrusted,
                invocation_dir,
                project_root: Some(project_root),
                governance_root: Some(governance_root),
                git_detected: has_git,
                in_worktree,
                decapod_dir_present: true,
                config_present: true,
                detected_version,
                kernel_version,
                backend: "unknown".to_string(),
                generated_entrypoints,
                writable,
                trust_reasons,
                actionable_recovery: vec![
                    "Repair permissions or corruption on `.decapod/config.toml` before proceeding."
                        .to_string(),
                ],
            });
        }
    };

    let parsed_config = match DecapodProjectConfig::parse(&raw_config) {
        Ok(cfg) => cfg,
        Err(err) => {
            trust_reasons.push(format!("malformed '.decapod/config.toml': {err}"));
            return Ok(LibraryProjectDiscovery {
                schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
                state: LibraryProjectState::Untrusted,
                invocation_dir,
                project_root: Some(project_root),
                governance_root: Some(governance_root),
                git_detected: has_git,
                in_worktree,
                decapod_dir_present: true,
                config_present: true,
                detected_version,
                kernel_version,
                backend: "unknown".to_string(),
                generated_entrypoints,
                writable,
                trust_reasons,
                actionable_recovery: vec![
                    "Fix syntax or schema violations in `.decapod/config.toml` before running Decapod."
                        .to_string(),
                ],
            });
        }
    };

    let backend_type = parsed_config.repo.effective_backend();
    let backend = match backend_type {
        BackendType::Local => "local".to_string(),
        BackendType::Cloud => "cloud".to_string(),
        BackendType::Sqlite => "sqlite".to_string(),
    };

    if !writable {
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state: LibraryProjectState::ReadOnly,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: true,
            detected_version,
            kernel_version,
            backend,
            generated_entrypoints,
            writable: false,
            trust_reasons,
            actionable_recovery: vec![
                "Project directory or `.decapod/` is read-only; only read-only inspection is safe until write access is restored.".to_string(),
            ],
        });
    }

    if backend_type.is_cloud() {
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state: LibraryProjectState::CloudAuthRequired,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: true,
            detected_version,
            kernel_version,
            backend,
            generated_entrypoints,
            writable,
            trust_reasons,
            actionable_recovery: vec![
                "Project uses Darkmatter backend; authenticate explicitly via `decapod cloud login` before running Cloud-backed operations.".to_string(),
            ],
        });
    }

    // Check schema version and release compatibility without mutating anything.
    if parsed_config.schema_version != "1.0.0" {
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state: LibraryProjectState::StaleOrIncompatible,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: true,
            detected_version,
            kernel_version,
            backend,
            generated_entrypoints,
            writable,
            trust_reasons,
            actionable_recovery: vec![format!(
                "Unsupported `.decapod/config.toml` schema_version '{}'; upgrade or reconcile the repository before continuing.",
                parsed_config.schema_version
            )],
        });
    }

    if let (Some(detected), Some(kernel)) = (
        detected_version.as_deref().and_then(parse_semver_triple),
        parse_semver_triple(&kernel_version),
    ) && (detected.0 != kernel.0 || detected > kernel)
    {
        return Ok(LibraryProjectDiscovery {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            state: LibraryProjectState::StaleOrIncompatible,
            invocation_dir,
            project_root: Some(project_root),
            governance_root: Some(governance_root),
            git_detected: has_git,
            in_worktree,
            decapod_dir_present: true,
            config_present: true,
            detected_version,
            kernel_version,
            backend,
            generated_entrypoints,
            writable,
            trust_reasons,
            actionable_recovery: vec![
                "Repository metadata targets a newer or major-incompatible Decapod kernel; upgrade the embedded Decapod library crate or reconcile the repository.".to_string(),
            ],
        });
    }

    Ok(LibraryProjectDiscovery {
        schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
        state: LibraryProjectState::ManagedCompatible,
        invocation_dir,
        project_root: Some(project_root),
        governance_root: Some(governance_root),
        git_detected: has_git,
        in_worktree,
        decapod_dir_present: true,
        config_present: true,
        detected_version,
        kernel_version,
        backend,
        generated_entrypoints,
        writable,
        trust_reasons,
        actionable_recovery: Vec::new(),
    })
}

/// Negotiate compatibility between an embedding host's contract and this
/// compiled Decapod Rust library kernel.
///
/// Strictly read-only, deterministic, panic-free, and descriptive only.
/// Compatibility negotiation never grants authority, custody, or proof.
pub fn negotiate_library_compatibility(
    host_contract: &LibraryHostContract,
) -> LibraryCompatibilityVerdict {
    let kernel_version = crate::library_version().to_string();
    let manifest = interop::builtin_manifest();
    let mut refusal_reasons = Vec::new();
    let mut migration_guidance = Vec::new();
    let mut rollback_guidance = Vec::new();

    if host_contract.host_id.trim().is_empty() {
        refusal_reasons.push("host_id must be non-empty".to_string());
    }
    if host_contract.host_version.trim().is_empty() {
        refusal_reasons.push("host_version must be non-empty".to_string());
    }

    let kernel_version_compatible = match semver_matches_range(
        &kernel_version,
        &host_contract.expected_kernel_version_range,
    ) {
        Ok(true) => true,
        Ok(false) => {
            refusal_reasons.push(format!(
                "compiled kernel version '{}' does not satisfy host expected range '{}'",
                kernel_version, host_contract.expected_kernel_version_range
            ));
            migration_guidance.push(format!(
                    "Pin the `decapod` crate dependency in your host Cargo.toml to match '{}' or update expected_kernel_version_range to include '{kernel_version}'.",
                    host_contract.expected_kernel_version_range
                ));
            rollback_guidance.push(
                    "To roll back safely, restore the previous host Cargo.lock pin and re-run `discover_project_library` before resuming governed operations.".to_string(),
                );
            false
        }
        Err(err) => {
            refusal_reasons.push(format!("invalid expected_kernel_version_range: {err}"));
            false
        }
    };

    let interop_profile_compatible =
        SUPPORTED_PROFILE_VERSIONS.contains(&host_contract.interop_profile_version.as_str());
    if !interop_profile_compatible {
        refusal_reasons.push(format!(
            "unsupported interop_profile_version '{}'; supported: [{}]",
            host_contract.interop_profile_version,
            SUPPORTED_PROFILE_VERSIONS.join(", ")
        ));
        migration_guidance.push(format!(
            "Negotiate against a supported interop profile version ({}) or upgrade the embedded Decapod kernel.",
            SUPPORTED_PROFILE_VERSIONS.join(", ")
        ));
        rollback_guidance.push(
            "Disable the native library adapter or fall back to a matching pinned `decapod` CLI release until profile versions align.".to_string(),
        );
    }

    // Delegate op/profile semantics to the authoritative interop negotiator.
    let mut seen_ops = BTreeSet::new();
    let mut all_ops = Vec::new();
    for op in host_contract
        .required_ops
        .iter()
        .chain(host_contract.optional_ops.iter())
    {
        if seen_ops.insert(op.clone()) {
            all_ops.push(op.clone());
        }
    }
    all_ops.sort();

    let mut operation_matrix = Vec::with_capacity(all_ops.len());
    let mut unsupported_required_ops = Vec::new();
    let mut unqualified_required_ops = Vec::new();
    let mut omitted_optional_ops = Vec::new();

    for op in &all_ops {
        let cap_id = format!("rpc:{op}");
        let cap = manifest.capabilities.iter().find(|c| c.id == cap_id);
        let supported = cap
            .is_some_and(|c| c.implementation_status == ImplementationStatus::Implemented)
            && interop::RPC_OPS.contains(&op.as_str());
        let mapping = cap.and_then(|c| c.implementation.as_ref());
        let (qualified_for_library, reason) = if !supported {
            (
                false,
                Some("operation is not implemented in RPC_OPS".to_string()),
            )
        } else {
            match library_op_qualification(op) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why.to_string())),
            }
        };

        let is_required = host_contract.required_ops.contains(op);
        if is_required {
            if !supported {
                unsupported_required_ops.push(op.clone());
                refusal_reasons.push(format!("required RPC op '{op}' is not supported"));
            } else if !qualified_for_library {
                unqualified_required_ops.push(op.clone());
                refusal_reasons.push(format!(
                    "required RPC op '{op}' is not qualified for direct in-process library execution: {}",
                    reason.as_deref().unwrap_or("unqualified")
                ));
            }
        } else if !supported || !qualified_for_library {
            omitted_optional_ops.push(op.clone());
        }

        operation_matrix.push(LibraryOperationSupport {
            op: op.clone(),
            supported,
            read_only: mapping.map(|m| m.read_only),
            session_required: mapping.map(|m| m.session_required),
            qualified_for_library,
            reason,
        });
    }

    let known_profiles = interop::profiles();
    let mut profile_matrix = Vec::new();
    for profile_id in &host_contract.required_profiles {
        if let Some(profile) = known_profiles.iter().find(|p| &p.id == profile_id) {
            let (status, missing) = interop::profile_status(&manifest, profile);
            let status_str = match status {
                ProfileStatus::Implemented => "implemented",
                ProfileStatus::Partial => "partial",
                ProfileStatus::Unsupported => "unsupported",
            };
            if status != ProfileStatus::Implemented {
                refusal_reasons.push(format!(
                    "required profile '{profile_id}' is {status_str} (missing: [{}])",
                    missing.join(", ")
                ));
            }
            profile_matrix.push(LibraryProfileSupport {
                profile_id: profile_id.clone(),
                status: status_str.to_string(),
                missing_ops: missing,
            });
        } else {
            refusal_reasons.push(format!("unknown required profile '{profile_id}'"));
            profile_matrix.push(LibraryProfileSupport {
                profile_id: profile_id.clone(),
                status: "unknown".to_string(),
                missing_ops: Vec::new(),
            });
        }
    }

    // Also run the canonical interop::negotiate validation for duplicate/contradictory inputs.
    if interop_profile_compatible {
        let interop_req = NegotiationRequest {
            required_ops: host_contract
                .required_ops
                .iter()
                .filter(|op| !unsupported_required_ops.contains(*op))
                .cloned()
                .collect(),
            optional_ops: host_contract.optional_ops.clone(),
            required_extensions: Vec::new(),
            optional_extensions: Vec::new(),
            requested_profile: None,
            profile_version: Some(host_contract.interop_profile_version.clone()),
        };
        if let Err(refusal) = interop::negotiate(&manifest, &interop_req) {
            refusal_reasons.push(format!("interop negotiation refused: {refusal:?}"));
        }
    }

    if !unqualified_required_ops.is_empty() {
        migration_guidance.push(
            "Route CLI-only maintenance or Cloud-admin operations through the standalone `decapod` executable rather than `execute_library_rpc`.".to_string(),
        );
    }
    if !refusal_reasons.is_empty() && rollback_guidance.is_empty() {
        rollback_guidance.push(
            "Refuse activation fail-closed and retain existing standalone `decapod` CLI workflows until the host contract and kernel version match.".to_string(),
        );
    }

    let compatible = kernel_version_compatible
        && interop_profile_compatible
        && unsupported_required_ops.is_empty()
        && unqualified_required_ops.is_empty()
        && refusal_reasons.is_empty();

    LibraryCompatibilityVerdict {
        schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
        compatible,
        kernel_version,
        interop_profile_id: INTEROP_PROFILE_ID.to_string(),
        interop_profile_version: INTEROP_PROFILE_VERSION.to_string(),
        supported_profile_versions: SUPPORTED_PROFILE_VERSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        kernel_version_compatible,
        interop_profile_compatible,
        operation_matrix,
        profile_matrix,
        unsupported_required_ops,
        unqualified_required_ops,
        omitted_optional_ops,
        refusal_reasons,
        migration_guidance,
        rollback_guidance,
        authority_note: "Compatibility negotiation is descriptive only; it grants no authority, creates no custody, and waives no validation gates.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_range_comparators_evaluate_deterministically() {
        assert!(semver_matches_range("0.174.3", "*").unwrap());
        assert!(semver_matches_range("0.174.3", "0.174.3").unwrap());
        assert!(!semver_matches_range("0.174.3", "0.174.2").unwrap());
        assert!(semver_matches_range("0.174.3", "^0.174.0").unwrap());
        assert!(!semver_matches_range("0.175.0", "^0.174.0").unwrap());
        assert!(semver_matches_range("0.174.3", ">=0.174.0, <0.175.0").unwrap());
        assert!(!semver_matches_range("0.174.3", ">=0.175.0").unwrap());
        assert!(semver_matches_range("0.174.3", "~0.174.1").unwrap());
        assert!(semver_matches_range("0.174.3", "").is_err());
    }

    #[test]
    fn panic_boundary_contains_panic_without_unwinding() {
        let err = run_library_boundary::<(), _>("panic_test", || {
            panic!("simulated untrusted input panic");
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("LIBRARY_BOUNDARY_PANIC"), "got: {msg}");
        assert!(msg.contains("panic_test"), "got: {msg}");
    }

    #[test]
    fn negotiate_compatibility_distinguishes_qualified_and_unqualified_ops() {
        let verdict = negotiate_library_compatibility(&LibraryHostContract {
            host_id: "test-host".to_string(),
            host_version: "0.1.0".to_string(),
            expected_kernel_version_range: "*".to_string(),
            interop_profile_version: "v1".to_string(),
            required_ops: vec![
                "agent.init".to_string(),
                "todo.add".to_string(),
                "todo.claim".to_string(),
                "todo.done".to_string(),
                "todo.list".to_string(),
                "workspace.status".to_string(),
                "workspace.ensure".to_string(),
                "context.resolve".to_string(),
                "validate.run".to_string(),
                "interop.manifest".to_string(),
                "interop.negotiate".to_string(),
                "observe.specs".to_string(),
                "observe.workspace".to_string(),
                "observe.timeline".to_string(),
            ],
            optional_ops: vec!["cloud.orgs".to_string(), "nonexistent.op".to_string()],
            required_profiles: vec![
                "read-only-orientation".to_string(),
                "governed-task-execution".to_string(),
            ],
        });
        assert!(
            verdict.compatible,
            "expected compatible verdict, got refusals: {:?}",
            verdict.refusal_reasons
        );
        assert!(
            verdict
                .omitted_optional_ops
                .contains(&"cloud.orgs".to_string())
        );
        assert!(
            verdict
                .omitted_optional_ops
                .contains(&"nonexistent.op".to_string())
        );

        let rejected = negotiate_library_compatibility(&LibraryHostContract {
            host_id: "test-host".to_string(),
            host_version: "0.1.0".to_string(),
            expected_kernel_version_range: ">=99.0.0".to_string(),
            interop_profile_version: "v99".to_string(),
            required_ops: vec!["cloud.orgs".to_string()],
            optional_ops: Vec::new(),
            required_profiles: Vec::new(),
        });
        assert!(!rejected.compatible);
        assert!(!rejected.kernel_version_compatible);
        assert!(!rejected.interop_profile_compatible);
        assert!(
            rejected
                .unqualified_required_ops
                .contains(&"cloud.orgs".to_string())
        );
        assert!(!rejected.migration_guidance.is_empty());
        assert!(!rejected.rollback_guidance.is_empty());
    }
}
