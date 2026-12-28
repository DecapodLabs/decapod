//! Database connection and initialization utilities.
//!
//! This module provides low-level database connection primitives and
//! subsystem-specific initialization functions.

use crate::core::broker::DbBroker;
pub use crate::core::dactyl_db::{
    Connection, Error, FromSql, IntoParams, MappedRows, OpenFlags, OptionalExtension, Params,
    Result, Row, Rows, Statement, ToSql, Transaction, Type, params_from_iter, params_from_values,
    types,
};
use crate::core::error;
use crate::core::schemas; // Import the new schemas module
use crate::core::storage_lock::{StorageLock, StorageLockMode};
pub use crate::params;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const STORAGE_CONNECT_MAX_RETRIES: u32 = 5;
const STORAGE_CONNECT_BASE_DELAY_MS: u64 = 50;
const STORAGE_CONNECT_MAX_DELAY_MS: u64 = 1_000;
const STORAGE_CONNECT_JITTER_MS: u64 = 37;

const UNSUPPORTED_FS_TYPES: &[&str] = &["nfs", "nfs4", "cifs", "smbfs", "9p", "vboxsf"];

/// Establish the canonical local connection through Dactyl.
///
/// The path, access policy, and retry policy remain Decapod-owned. Physical
/// opening and execution are delegated to Dactyl; Decapod retains a bounded
/// shared lifecycle lock while a physical file is open, excluding replacement
/// by maintenance. SQLite owns transaction locking; idle handles hold no write lock.
pub fn db_connect(db_path: &str) -> Result<Connection, error::DecapodError> {
    let db_path = Path::new(db_path);
    if let Some(conn) = owner_connection(
        db_path,
        memoria_core::data_handler::AccessMode::ReadWrite,
        Duration::from_secs(5),
    )? {
        return Ok(conn);
    }
    db_connect_owner(db_path)
}

/// Physical owner entrypoint. Never discovers the owner socket recursively.
/// Only the foreground storage owner and the no-owner fallback call this.
pub(crate) fn db_connect_owner(db_path: &Path) -> Result<Connection, error::DecapodError> {
    ensure_db_parent_dir(db_path)?;
    storage_preflight_for_db(db_path, true)?;
    open_with_retry(
        db_path,
        || {
            let storage_lock = StorageLock::acquire(
                db_path,
                StorageLockMode::Shared,
                connection_lock_timeout(Duration::from_secs(5)),
            )?;
            Connection::open_with_options_and_storage_lock(
                db_path,
                memoria_core::data_handler::AccessMode::ReadWrite,
                connection_lock_timeout(Duration::from_secs(5)),
                Some(storage_lock),
            )
            .map_err(error::DecapodError::StorageError)
        },
        "open",
    )
}

/// Establish a read-only connection for validation probes.
pub fn db_connect_for_validate(db_path: &str) -> Result<Connection, error::DecapodError> {
    let db_path = Path::new(db_path);
    if let Some(conn) = owner_connection(
        db_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        Duration::from_secs(2),
    )? {
        return Ok(conn);
    }
    storage_preflight_for_db(db_path, false)?;
    let conn = open_with_retry(
        db_path,
        || {
            let storage_lock = StorageLock::acquire(
                db_path,
                StorageLockMode::Shared,
                connection_lock_timeout(Duration::from_secs(2)),
            )?;
            Connection::open_with_options_and_storage_lock(
                db_path,
                memoria_core::data_handler::AccessMode::ReadOnly,
                connection_lock_timeout(Duration::from_secs(2)),
                Some(storage_lock),
            )
            .map_err(error::DecapodError::StorageError)
        },
        "open_readonly_validate",
    )?;
    Ok(conn)
}

/// Establish a read-write connection with a caller-specified Dactyl lock timeout.
pub fn db_connect_pooled(
    db_path: &str,
    busy_timeout_secs: u32,
) -> Result<Connection, error::DecapodError> {
    let db_path = Path::new(db_path);
    if let Some(conn) = owner_connection(
        db_path,
        memoria_core::data_handler::AccessMode::ReadWrite,
        Duration::from_secs(busy_timeout_secs as u64),
    )? {
        return Ok(conn);
    }
    ensure_db_parent_dir(db_path)?;
    storage_preflight_for_db(db_path, true)?;

    open_with_retry(
        db_path,
        || {
            let storage_lock = StorageLock::acquire(
                db_path,
                StorageLockMode::Shared,
                connection_lock_timeout(Duration::from_secs(busy_timeout_secs as u64)),
            )?;
            Connection::open_with_options_and_storage_lock(
                db_path,
                memoria_core::data_handler::AccessMode::ReadWrite,
                connection_lock_timeout(Duration::from_secs(busy_timeout_secs as u64)),
                Some(storage_lock),
            )
            .map_err(error::DecapodError::StorageError)
        },
        "open",
    )
}

/// Establish a read-only connection with a caller-specified Dactyl lock timeout.
pub fn db_connect_read_pooled(
    db_path: &str,
    busy_timeout_secs: u32,
) -> Result<Connection, error::DecapodError> {
    let db_path = Path::new(db_path);
    if let Some(conn) = owner_connection(
        db_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        Duration::from_secs(busy_timeout_secs as u64),
    )? {
        return Ok(conn);
    }
    storage_preflight_for_db(db_path, false)?;
    open_with_retry(
        db_path,
        || {
            let storage_lock = StorageLock::acquire(
                db_path,
                StorageLockMode::Shared,
                connection_lock_timeout(Duration::from_secs(busy_timeout_secs as u64)),
            )?;
            Connection::open_with_options_and_storage_lock(
                db_path,
                memoria_core::data_handler::AccessMode::ReadOnly,
                connection_lock_timeout(Duration::from_secs(busy_timeout_secs as u64)),
                Some(storage_lock),
            )
            .map_err(error::DecapodError::StorageError)
        },
        "open_readonly_pooled",
    )
}

/// Establish a strictly read-only, fail-fast bounded connection for observer
/// projections (#1734).
///
/// Unlike writer or pooled retry loops, this performs a single bounded open
/// attempt within `timeout` using `StorageLockMode::Shared` and
/// `AccessMode::ReadOnly` so projection readers never pile up behind or
/// disrupt governed writers; contention surfaces cleanly for degraded-mode
/// reporting.
pub fn db_connect_readonly_bounded(
    db_path: &str,
    timeout: Duration,
) -> Result<Connection, error::DecapodError> {
    let db_path = Path::new(db_path);
    let bounded = timeout.max(Duration::from_millis(1));
    if let Some(conn) = owner_connection(
        db_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        bounded,
    )? {
        return Ok(conn);
    }
    storage_preflight_for_db(db_path, false)?;
    let storage_lock = StorageLock::acquire(db_path, StorageLockMode::Shared, bounded)?;
    Connection::open_with_options_and_storage_lock(
        db_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        bounded,
        Some(storage_lock),
    )
    .map_err(error::DecapodError::StorageError)
}

/// A physically zero-write read-only SQLite connection backed by an ephemeral
/// copy in a private OS temp directory (#2247).
///
/// Opening a live WAL-mode SQLite database directly in read-only mode can still
/// write reader-mark bytes into `decapod.db-shm` (e.g. offset 104) or create
/// `decapod.db.lock`. Copying the database and any active `-wal`/`-journal`
/// sidecars into a private `TempDir` under an optional `O_RDONLY` shared lock
/// preserves live WAL visibility while leaving every repository file and SQLite
/// sidecar 100% byte-identical.
pub struct ReadonlySnapshotConnection {
    conn: Connection,
    _scratch: tempfile::TempDir,
}

impl std::ops::Deref for ReadonlySnapshotConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

fn make_snapshot_file_owner_rw(path: &Path) -> Result<(), error::DecapodError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(error::DecapodError::IoError)?;
    }
    #[cfg(not(unix))]
    {
        let mut perms = fs::metadata(path)
            .map_err(error::DecapodError::IoError)?
            .permissions();
        perms.set_readonly(false);
        fs::set_permissions(path, perms).map_err(error::DecapodError::IoError)?;
    }
    Ok(())
}

fn copy_optional_sqlite_sidecar(
    db_path: &Path,
    suffix: &str,
    dst_path: &Path,
) -> Result<bool, error::DecapodError> {
    let sidecar = PathBuf::from(format!("{}{suffix}", db_path.to_string_lossy()));
    match fs::copy(&sidecar, dst_path) {
        Ok(_) => {
            make_snapshot_file_owner_rw(dst_path)?;
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(error::DecapodError::IoError(err)),
    }
}

/// Open a physically zero-write read-only snapshot of `db_path` within `timeout`
/// (#2247).
///
/// Never creates `*.lock`, never modifies `decapod.db`, `decapod.db-wal`, or
/// `decapod.db-shm`, and still observes newly committed uncheckpointed WAL
/// frames by replaying the copied sidecar inside a private temporary directory
/// before opening the snapshot via Dactyl's `AccessMode::ReadOnly`.
pub fn db_connect_readonly_snapshot_bounded(
    db_path: &Path,
    timeout: Duration,
) -> Result<ReadonlySnapshotConnection, error::DecapodError> {
    let bounded = timeout.max(Duration::from_millis(1));
    storage_preflight_for_db(db_path, false)?;
    let existing_lock = StorageLock::acquire_existing_shared_readonly(db_path, bounded)?;

    let scratch = tempfile::Builder::new()
        .prefix("decapod-ro-snapshot-")
        .tempdir()
        .map_err(error::DecapodError::IoError)?;
    let tmp_db = scratch.path().join("snapshot.db");
    let tmp_wal = scratch.path().join("snapshot.db-wal");
    let tmp_journal = scratch.path().join("snapshot.db-journal");

    fs::copy(db_path, &tmp_db).map_err(error::DecapodError::IoError)?;
    make_snapshot_file_owner_rw(&tmp_db)?;
    let had_wal = copy_optional_sqlite_sidecar(db_path, "-wal", &tmp_wal)?;
    let had_journal = copy_optional_sqlite_sidecar(db_path, "-journal", &tmp_journal)?;
    drop(existing_lock);

    if had_wal || had_journal {
        // Recover the private temporary copy only so newly committed WAL or hot
        // journal frames are visible without touching any repository file.
        let rw_conn = Connection::open_with_options_and_storage_lock(
            &tmp_db,
            memoria_core::data_handler::AccessMode::ReadWrite,
            bounded,
            None,
        )
        .map_err(error::DecapodError::StorageError)?;
        if had_wal {
            let _ = rw_conn.execute("PRAGMA wal_checkpoint(PASSIVE)", []);
        } else {
            let _ = rw_conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0));
        }
        drop(rw_conn);
    }

    let conn = Connection::open_with_options_and_storage_lock(
        &tmp_db,
        memoria_core::data_handler::AccessMode::ReadOnly,
        bounded,
        None,
    )
    .map_err(error::DecapodError::StorageError)?;
    Ok(ReadonlySnapshotConnection {
        conn,
        _scratch: scratch,
    })
}

/// Canonical typed contention marker emitted when a bounded Local read-only
/// probe cannot complete within its deadline due to concurrent SQLite locking.
pub const LOCAL_READ_CONTENTION_CODE: &str = "LOCAL_STORE_READ_CONTENTION";

/// Default wall-clock budget for bounded read-only Local datastore queries
/// (aligned with `authoring::check_authoring`).
pub const DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT: Duration = Duration::from_secs(2);

/// Returns `true` when an error represents Local SQLite read/lock contention.
pub fn is_local_store_read_contention(err: &error::DecapodError) -> bool {
    err.storage_failure_kind().is_contention()
        || err.to_string().contains(LOCAL_READ_CONTENTION_CODE)
}

/// Execute a read-only Local SQLite query under a bounded wall-clock budget
/// without acquiring writer locks or running DDL migrations.
///
/// Concurrent non-exclusive writers (`BEGIN IMMEDIATE`) allow this reader to
/// succeed immediately within the deadline. Exclusive reader-blocking locks
/// (`BEGIN EXCLUSIVE`) fail closed with a typed `LOCAL_STORE_READ_CONTENTION`
/// error containing actionable readback/retry guidance instead of raw SQLite
/// `Busy` or `BROKER_UNKNOWN`.
pub fn with_local_readonly_bounded<T, F>(
    db_path: &Path,
    timeout: Duration,
    operation: &str,
    retry_guidance: &str,
    mut f: F,
) -> Result<T, error::DecapodError>
where
    F: FnMut(&Connection) -> Result<T, error::DecapodError>,
{
    let path_str = db_path.to_str().ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "LOCAL_STORE_PATH_INVALID: operation '{operation}' received non-UTF-8 datastore path"
        ))
    })?;
    let bounded_total = timeout.max(Duration::from_millis(1));
    let started = std::time::Instant::now();
    loop {
        let remaining = bounded_total.saturating_sub(started.elapsed());
        let attempt_timeout = remaining
            .min(Duration::from_millis(250))
            .max(Duration::from_millis(1));
        let result = db_connect_readonly_bounded(path_str, attempt_timeout).and_then(|conn| {
            crate::core::storage_compaction::check_read_compatibility(&conn)?;
            f(&conn)
        });
        match result {
            Err(err) if err.storage_failure_kind().is_contention() => {
                let remaining = bounded_total.saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    return Err(error::DecapodError::ValidationError(format!(
                        "{LOCAL_READ_CONTENTION_CODE}: operation '{operation}' could not read Local datastore within {}ms due to concurrent SQLite lock contention. No governed write was admitted. {retry_guidance}",
                        bounded_total.as_millis()
                    )));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(25)));
            }
            other => return other,
        }
    }
}

/// Discover live foreground ownership before taking any physical datastore lock.
/// Transport errors never fall through to another local execution attempt.
fn owner_connection(
    path: &Path,
    access_mode: memoria_core::data_handler::AccessMode,
    timeout: Duration,
) -> Result<Option<Connection>, error::DecapodError> {
    #[cfg(unix)]
    {
        // A missing parent cannot contain a live owner endpoint. Leave first-open
        // directory creation to the ordinary factory, which applies the storage
        // permission policy before creating the database. Do not mask other errors.
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            match std::fs::symlink_metadata(parent) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error::DecapodError::IoError(error)),
                Ok(_) => {}
            }
        }
        crate::core::fs_permissions::check_storage(path).map_err(error::DecapodError::IoError)?;
        crate::core::storage_owner::Proxy::try_connect(
            path,
            access_mode,
            connection_lock_timeout(timeout),
        )
        .and_then(|proxy| {
            if proxy.is_none()
                && std::env::var_os("DECAPOD_STORAGE_OWNER_READY").is_some_and(|expected| {
                    path.canonicalize().is_ok_and(|p| p.as_os_str() == expected)
                })
            {
                return Err(Error::StorageOwner(
                    "STORAGE_OWNER_LOST_OUTCOME_UNKNOWN".into(),
                ));
            }
            Ok(proxy.map(Connection::from_owner))
        })
        .map_err(error::DecapodError::StorageError)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, access_mode, timeout);
        Ok(None)
    }
}

/// Validation runs in a killable child process. Keep its SQLite busy wait
/// below the parent deadline so a lock contention is reported as a typed
/// storage failure instead of looking like an opaque validation timeout.
fn connection_lock_timeout(default: Duration) -> Duration {
    if std::env::var_os("DECAPOD_VALIDATE_WORKER").is_some() {
        Duration::from_millis(250)
    } else {
        default
    }
}

fn ensure_db_parent_dir(db_path: &Path) -> Result<(), error::DecapodError> {
    if let Some(parent) = db_path.parent() {
        crate::core::fs_permissions::ensure_storage_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    Ok(())
}

fn open_with_retry<F>(
    db_path: &Path,
    mut open_fn: F,
    stage: &str,
) -> Result<Connection, error::DecapodError>
where
    F: FnMut() -> Result<Connection, error::DecapodError>,
{
    let mut attempt = 0u32;
    loop {
        if let Some(injected) = injected_fault(stage, db_path) {
            return Err(injected);
        }
        match open_fn() {
            Ok(conn) => return Ok(conn),
            Err(err) => {
                if is_retryable_storage_open_error(&err) && attempt < STORAGE_CONNECT_MAX_RETRIES {
                    let delay_ms = ((STORAGE_CONNECT_BASE_DELAY_MS * 2u64.pow(attempt))
                        .min(STORAGE_CONNECT_MAX_DELAY_MS))
                        + retry_jitter_ms(attempt);
                    attempt += 1;
                    thread::sleep(Duration::from_millis(delay_ms));
                    continue;
                }
                if matches!(err, error::DecapodError::ValidationError(_)) {
                    return Err(err);
                }
                return Err(db_open_error_with_diagnostics(db_path, stage, &err));
            }
        }
    }
}

fn is_retryable_storage_open_error(err: &error::DecapodError) -> bool {
    if !matches!(
        err,
        error::DecapodError::StorageError(_) | error::DecapodError::DactylError(_)
    ) {
        return false;
    }
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("locked")
        || lower.contains("busy")
        || lower.contains("contention")
        || lower.contains("disk i/o")
}

fn db_open_error_with_diagnostics(
    db_path: &Path,
    stage: &str,
    err: &error::DecapodError,
) -> error::DecapodError {
    error::DecapodError::ValidationError(format_db_open_diagnostics(db_path, stage, err))
}

fn format_db_open_diagnostics(db_path: &Path, stage: &str, err: &error::DecapodError) -> String {
    let resolved = db_path
        .canonicalize()
        .unwrap_or_else(|_| db_path.to_path_buf())
        .display()
        .to_string();
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let parent_exists = parent.exists();
    let parent_writable = if parent_exists {
        !parent
            .metadata()
            .map(|m| m.permissions().readonly())
            .unwrap_or(true)
    } else {
        false
    };

    let db_exists = db_path.exists();
    let db_writable = if db_exists {
        !db_path
            .metadata()
            .map(|m| m.permissions().readonly())
            .unwrap_or(true)
    } else {
        false
    };

    let tmp_env = std::env::var("TMPDIR").unwrap_or_else(|_| "<unset>".to_string());
    let tmp_resolved = std::env::temp_dir();
    let tmp_writable = !tmp_resolved
        .metadata()
        .map(|m| m.permissions().readonly())
        .unwrap_or(true);

    let mut hints = Vec::new();
    if !parent_exists {
        hints.push(format!(
            "create parent directory: mkdir -p {}",
            parent.display()
        ));
    }
    if parent_exists && !parent_writable {
        hints.push(format!(
            "parent directory is not writable: {}",
            parent.display()
        ));
    }
    if db_exists && !db_writable {
        hints.push(format!("database file is read-only: {}", db_path.display()));
    }
    if !tmp_writable {
        hints.push(format!(
            "TMPDIR is not writable (TMPDIR={} resolved={}): set TMPDIR to a writable directory like /tmp",
            tmp_env,
            tmp_resolved.display()
        ));
    }
    if hints.is_empty() {
        hints.push("check filesystem mount options, free space, and path permissions".to_string());
    }

    format!(
        "storage open failed at stage='{}' path='{}' parent='{}' parent_exists={} parent_writable={} db_exists={} db_writable={} TMPDIR={} temp_dir={} temp_dir_writable={} storage_error={}; remediation: {}",
        stage,
        resolved,
        parent.display(),
        parent_exists,
        parent_writable,
        db_exists,
        db_writable,
        tmp_env,
        tmp_resolved.display(),
        tmp_writable,
        err,
        hints.join("; ")
    )
}

fn retry_jitter_ms(attempt: u32) -> u64 {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    (now_ms + (attempt as u64 * 13)) % STORAGE_CONNECT_JITTER_MS
}

fn injected_fault(stage: &str, db_path: &Path) -> Option<error::DecapodError> {
    let injected = std::env::var("DECAPOD_STORAGE_FAULT_STAGE").ok()?;
    if injected != "*" && injected != stage {
        return None;
    }
    Some(error::DecapodError::ValidationError(format!(
        "STORAGE_FAULT_INJECTED: stage='{}' path='{}'",
        stage,
        db_path.display()
    )))
}

pub fn storage_health_preflight(store_root: &Path) -> Result<(), error::DecapodError> {
    if let Some(injected) = injected_fault("storage_preflight", store_root) {
        return Err(injected);
    }
    if !store_root.exists() {
        crate::core::fs_permissions::ensure_storage_dir(store_root)
            .map_err(error::DecapodError::IoError)?;
    }
    if !store_root.is_dir() {
        return Err(error::DecapodError::ValidationError(format!(
            "STORAGE_PREFLIGHT_FAILED: store root '{}' is not a directory.",
            store_root.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(store_root).map_err(error::DecapodError::IoError)?;
        if meta.permissions().mode() & 0o222 == 0 {
            return Err(error::DecapodError::ValidationError(format!(
                "STORAGE_PREFLIGHT_FAILED: store root '{}' has read-only mode ({:04o}); refuse write probe under privileged UID.",
                store_root.display(),
                meta.permissions().mode() & 0o7777
            )));
        }
    }
    if let Some(fs_type) = detect_fs_type(store_root) {
        let fs_type_l = fs_type.to_ascii_lowercase();
        if UNSUPPORTED_FS_TYPES.iter().any(|t| *t == fs_type_l) {
            return Err(error::DecapodError::ValidationError(format!(
                "STORAGE_PREFLIGHT_UNSUPPORTED_FS: path='{}' fs_type='{}' is not supported for Decapod local state. Use a local filesystem (ext4/xfs/apfs) and re-run.",
                store_root.display(),
                fs_type
            )));
        }
    }
    write_probe(store_root)?;
    Ok(())
}

fn storage_preflight_for_db(
    db_path: &Path,
    require_write: bool,
) -> Result<(), error::DecapodError> {
    crate::core::fs_permissions::check_storage(db_path).map_err(error::DecapodError::IoError)?;
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    if require_write {
        storage_health_preflight(parent)?;
    } else {
        if let Some(fs_type) = detect_fs_type(parent) {
            let fs_type_l = fs_type.to_ascii_lowercase();
            if UNSUPPORTED_FS_TYPES.iter().any(|t| *t == fs_type_l) {
                return Err(error::DecapodError::ValidationError(format!(
                    "STORAGE_PREFLIGHT_UNSUPPORTED_FS: path='{}' fs_type='{}' is not supported for Decapod local state. Use a local filesystem and retry.",
                    parent.display(),
                    fs_type
                )));
            }
        }
        if !parent.exists() {
            return Err(error::DecapodError::ValidationError(format!(
                "STORAGE_PREFLIGHT_FAILED: parent directory '{}' does not exist.",
                parent.display()
            )));
        }
    }
    Ok(())
}

fn write_probe(dir: &Path) -> Result<(), error::DecapodError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let probe = dir.join(format!(
        ".decapod-write-probe-{}-{}.tmp",
        std::process::id(),
        nanos
    ));
    crate::core::fs_permissions::open_storage_file(&probe, fs::OpenOptions::new().create_new(true).write(true)).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "STORAGE_PREFLIGHT_FAILED: write probe failed at '{}': {}. Check directory permissions, mount mode, and available disk/inodes.",
            probe.display(),
            e
        ))
    })?;
    fs::remove_file(&probe).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "STORAGE_PREFLIGHT_FAILED: cleanup probe failed at '{}': {}. Check filesystem health.",
            probe.display(),
            e
        ))
    })?;
    Ok(())
}

fn detect_fs_type(path: &Path) -> Option<String> {
    let canon = path.canonicalize().ok()?;
    let text = fs::read_to_string("/proc/self/mountinfo").ok()?;
    fs_type_from_mountinfo(&canon, &text)
}

fn fs_type_from_mountinfo(path: &Path, text: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in text.lines() {
        let mut parts = line.split(" - ");
        let Some(left) = parts.next() else {
            continue;
        };
        let Some(right) = parts.next() else {
            continue;
        };
        let left_parts: Vec<&str> = left.split_whitespace().collect();
        if left_parts.len() < 5 {
            continue;
        }
        // Decode backslash last so a literal \040 encoded as \134040
        // remains literal rather than being decoded twice.
        let mount_point = left_parts[4]
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        let mount_point_path = Path::new(&mount_point);
        if !path.starts_with(mount_point_path) {
            continue;
        }
        let right_parts: Vec<&str> = right.split_whitespace().collect();
        if right_parts.is_empty() {
            continue;
        }
        let fs_type = right_parts[0].to_string();
        let mlen = mount_point_path.as_os_str().len();
        match &best {
            Some((best_len, _)) if *best_len >= mlen => {}
            _ => best = Some((mlen, fs_type)),
        }
    }
    best.map(|(_, fs)| fs)
}

pub fn knowledge_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

pub fn initialize_knowledge_db(root: &Path) -> Result<(), error::DecapodError> {
    if crate::core::state_runtime::is_state_store_root(root) {
        return Ok(());
    }
    let db_path = knowledge_db_path(root);
    let parent_dir = db_path.parent().unwrap();
    fs::create_dir_all(parent_dir).map_err(error::DecapodError::IoError)?;

    // The canonical datastore also owns the todo policy tables used by the
    // broker before it opens any subsystem connection.
    crate::core::todo::initialize_todo_db(root)?;

    let broker = DbBroker::new(root);
    broker.with_conn(&db_path, "decapod", None, "knowledge.init", |conn| {
        conn.execute(schemas::KNOWLEDGE_DB_SCHEMA, [])?;
        ensure_knowledge_columns(conn)?;
        conn.execute(schemas::KNOWLEDGE_DB_INDEX_STATUS, [])?;
        conn.execute(schemas::KNOWLEDGE_DB_INDEX_CREATED, [])?;
        conn.execute(schemas::KNOWLEDGE_DB_INDEX_MERGE_KEY, [])?;
        conn.execute(schemas::KNOWLEDGE_DB_INDEX_ACTIVE_MERGE_SCOPE, [])?;
        Ok(())
    })?;

    Ok(())
}

/// Migrate existing knowledge tables to add new columns if missing.
fn ensure_knowledge_columns(
    conn: &crate::core::db::Connection,
) -> Result<(), crate::core::db::Error> {
    let cols = conn
        .columns("knowledge")?
        .into_iter()
        .collect::<std::collections::HashSet<_>>();

    let add_col =
        |name: &str, sql_type: &str, default_expr: &str| -> Result<(), crate::core::db::Error> {
            if !cols.contains(name) {
                conn.execute(
                    &format!(
                        "ALTER TABLE knowledge ADD COLUMN {name} {sql_type} DEFAULT {default_expr}"
                    ),
                    [],
                )?;
            }
            Ok(())
        };

    add_col("status", "TEXT NOT NULL", "'active'")?;
    add_col("merge_key", "TEXT", "''")?;
    add_col("supersedes_id", "TEXT", "NULL")?;
    add_col("ttl_policy", "TEXT NOT NULL", "'persistent'")?;
    add_col("expires_ts", "TEXT", "NULL")?;
    Ok(())
}

pub fn decide_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

pub fn initialize_decide_db(root: &Path) -> Result<(), error::DecapodError> {
    let db_path = decide_db_path(root);
    let parent_dir = db_path.parent().unwrap();
    fs::create_dir_all(parent_dir).map_err(error::DecapodError::IoError)?;

    let broker = DbBroker::new(root);
    broker.with_conn(&db_path, "decapod", None, "decide.init", |conn| {
        conn.execute_batch(schemas::MEMORY_DB_SCHEMA_META)?;
        conn.execute_batch(schemas::DECIDE_DB_SCHEMA_SESSIONS)?;
        conn.execute_batch(schemas::DECIDE_DB_SCHEMA_DECISIONS)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_DECISIONS_SESSION)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_DECISIONS_TREE)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_SESSIONS_TREE)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_SESSIONS_STATUS)?;
        Ok(())
    })?;

    Ok(())
}

// Subsystems own their schemas and initialization. Avoid generic "plugin DB" APIs until
// a real extension mechanism exists.

#[cfg(test)]
mod storage_filesystem_tests {
    use super::{UNSUPPORTED_FS_TYPES, fs_type_from_mountinfo};
    use std::path::Path;

    #[test]
    fn owner_discovery_preserves_first_open_with_missing_parent() {
        for filename in [crate::core::schemas::LOCAL_DB_NAME, "shared.db"] {
            let root = tempfile::tempdir().unwrap();
            let database = root.path().join("new/data").join(filename);
            assert!(
                super::owner_connection(
                    &database,
                    memoria_core::data_handler::AccessMode::ReadWrite,
                    std::time::Duration::from_secs(1),
                )
                .unwrap()
                .is_none()
            );
            assert!(!database.parent().unwrap().exists());
            let connection = super::db_connect(database.to_str().unwrap()).unwrap();
            connection
                .execute("CREATE TABLE first_open (id INTEGER)", [])
                .unwrap();
            assert!(database.exists());
        }
    }

    #[test]
    fn intentional_shared_filesystems_remain_outside_the_existing_denylist() {
        for fs_type in ["virtiofs", "fuse", "fuseblk", "fuse.sshfs"] {
            assert!(!UNSUPPORTED_FS_TYPES.contains(&fs_type));
        }
    }

    #[test]
    fn mountinfo_uses_deepest_component_boundary_and_decodes_escapes() {
        let mounts = concat!(
            "20 1 0:1 / / rw - ext4 /dev/root rw\n",
            "21 20 0:2 / /repo rw - virtiofs shared rw\n",
            "22 21 0:3 / /repo/.decapod/data rw - tmpfs tmpfs rw\n",
            "23 20 0:4 / /space\\040tab\\011line\\012slash\\134040 rw - fuse.sshfs shared rw\n",
        );
        for (path, expected) in [
            ("/repo/.decapod/data", "tmpfs"),
            ("/repo/.decapod/data/decapod.db", "tmpfs"),
            ("/repo/.decapod/data-other", "virtiofs"),
            ("/repository", "ext4"),
            ("/space tab\tline\nslash\\040/db", "fuse.sshfs"),
        ] {
            assert_eq!(
                fs_type_from_mountinfo(Path::new(path), mounts).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn malformed_mountinfo_does_not_hide_valid_entries() {
        let mounts = "bad line\n1 0 0:1 / / rw - ext4 /dev/root rw\n2 1 0:2 / /repo rw - \n";
        assert_eq!(
            fs_type_from_mountinfo(Path::new("/repo"), mounts).as_deref(),
            Some("ext4")
        );
    }

    #[cfg(unix)]
    #[test]
    fn storage_health_preflight_rejects_read_only_directory_even_under_root_uid() {
        use std::os::unix::fs::PermissionsExt;

        struct ModeGuard {
            path: std::path::PathBuf,
            mode: u32,
        }
        impl Drop for ModeGuard {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(
                    &self.path,
                    std::fs::Permissions::from_mode(self.mode),
                );
            }
        }

        let dir = tempfile::tempdir().expect("create tempdir");
        let guard = ModeGuard {
            path: dir.path().to_path_buf(),
            mode: 0o755,
        };
        std::fs::set_permissions(&guard.path, std::fs::Permissions::from_mode(0o555))
            .expect("chmod 0555");
        let err = super::storage_health_preflight(&guard.path)
            .expect_err("read-only 0555 store root must fail storage_health_preflight");
        assert!(
            err.to_string().contains("STORAGE_PREFLIGHT_FAILED")
                && err.to_string().contains("0555"),
            "unexpected preflight error: {err}"
        );
    }
}
