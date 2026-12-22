//! Dactyl-backed storage connection pool with read/write separation and retry logic.
//!
//! Replaces the per-DB `Mutex<()>` serialization in `broker.rs` with a pool that:
//! - Maintains a **write mutex** per DB for serialized write access
//! - Creates fresh **read connections** per operation while sharing the per-DB
//!   operation mutex with writers
//! - Retains a Decapod sidecar coordination lock on each canonical local connection
//!
//! Connections are NOT pooled (opened fresh each time) to avoid database sidecar file handle
//! conflicts when the process spawns child subprocesses that access the same databases.
//!
//! # Future: operation-based cloud storage dispatch
//!
//! The current closure-based `with_conn(&Connection)` API cannot abstract over HTTP backends
//! (closures capture `&Connection` which is SQLite-specific). When Supabase support is needed,
//! introduce an operation-based dispatch trait:
//!
//! ```ignore
//! trait StorageBackend {
//!     fn execute(&self, op: StorageOp) -> Result<StorageResult, DecapodError>;
//! }
//! enum StorageOp { Query { sql: String, params: Vec<Value> }, Execute { sql: String, params: Vec<Value> } }
//! enum StorageResult { Rows(Vec<Row>), Changed(u64) }
//! ```
//!
//! This would require rewriting the 136 `with_conn` call sites to use `StorageOp` instead.
//! Until then, the pool fixes contention without touching any call sites.

use crate::core::db;
use crate::core::db::Connection;
use crate::core::error::DecapodError;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

/// Maximum retry attempts for busy/locked errors.
const MAX_RETRIES: u32 = 5;
/// Base delay for exponential backoff (milliseconds).
const BASE_DELAY_MS: u64 = 100;
/// Maximum delay cap (milliseconds).
const MAX_DELAY_MS: u64 = 5_000;

/// Write connection busy_timeout in seconds.
const WRITE_BUSY_TIMEOUT_SECS: u32 = 5;
/// Read connection busy_timeout in seconds.
const READ_BUSY_TIMEOUT_SECS: u32 = 5;
/// Bound time spent waiting for another operation in this process.
const OPERATION_LOCK_TIMEOUT_SECS: u64 = 5;

/// Per-database entry holding an RwLock for shared concurrent reads and serialized writes (#2648).
struct PoolEntry {
    operation_lock: RwLock<()>,
    db_path: PathBuf,
}

/// Storage pool providing read/write separation per local database.
///
/// - Write operations are serialized through a per-DB mutex with fresh connections.
/// - Read operations create fresh connections under the same per-DB operation
///   mutex as writers. This keeps Dactyl's short-lived connection lifecycle
///   bounded on filesystems where concurrent SQLite lock transitions surface as
///   I/O errors rather than retryable busy/locked results.
/// - Canonical local connections retain a bounded exclusive sidecar lock, so
///   host/container processes do not overlap access to the same file.
pub struct StoragePool {
    entries: Mutex<HashMap<PathBuf, &'static PoolEntry>>,
}

impl StoragePool {
    fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    #[inline]
    fn get_entry(&self, db_path: &Path) -> Result<&'static PoolEntry, DecapodError> {
        let canonical = db_path.to_path_buf();
        let mut entries = self.entries.lock().map_err(|_| {
            DecapodError::ValidationError("StoragePool entries lock poisoned".to_string())
        })?;
        if let Some(entry) = entries.get(&canonical) {
            return Ok(*entry);
        }
        let entry = Box::leak(Box::new(PoolEntry {
            operation_lock: RwLock::new(()),
            db_path: canonical.clone(),
        }));
        entries.insert(canonical, entry);
        Ok(entry)
    }

    #[cfg(test)]
    pub(crate) fn operation_lock_is_held_for_test(
        &self,
        db_path: &Path,
    ) -> Result<bool, DecapodError> {
        match self.get_entry(db_path)?.operation_lock.try_write() {
            Ok(_guard) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Poisoned(_)) => Err(DecapodError::ValidationError(
                "StoragePool operation lock poisoned during ordering test".to_string(),
            )),
        }
    }

    /// Execute a closure with a serialized write connection for the given DB path.
    /// Write access is serialized per-DB via exclusive write lock.
    #[inline]
    pub fn with_write<F, R>(&self, db_path: &Path, f: F) -> Result<R, DecapodError>
    where
        F: FnOnce(&Connection) -> Result<R, DecapodError>,
    {
        let entry = self.get_entry(db_path)?;
        let _guard = write_operation_guard(entry)?;

        let conn =
            db::db_connect_pooled(&entry.db_path.to_string_lossy(), WRITE_BUSY_TIMEOUT_SECS)?;

        f(&conn)
    }

    /// Execute a closure with a concurrent shared read connection (#2648).
    ///
    /// Readers share the per-database `RwLock` so concurrent reads do not block
    /// behind each other while writers remain strictly exclusive. Because the lock
    /// guards unit `()` coordination only (zero in-memory mutable state), read-only
    /// inspection recovers a poisoned read guard so post-crash `verify_replay` can
    /// inspect on-disk SQLite state honestly while subsequent writes still fail closed.
    #[inline]
    pub fn with_read<F, R>(&self, db_path: &Path, f: F) -> Result<R, DecapodError>
    where
        F: FnOnce(&Connection) -> Result<R, DecapodError>,
    {
        let entry = self.get_entry(db_path)?;
        let _guard = read_operation_guard(entry)?;
        let conn =
            db::db_connect_read_pooled(&entry.db_path.to_string_lossy(), READ_BUSY_TIMEOUT_SECS)?;

        f(&conn)
    }
}

fn write_operation_guard(
    entry: &'static PoolEntry,
) -> Result<RwLockWriteGuard<'static, ()>, DecapodError> {
    let timeout = Duration::from_secs(OPERATION_LOCK_TIMEOUT_SECS);
    let started = Instant::now();
    loop {
        match entry.operation_lock.try_write() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => {
                return Err(DecapodError::ValidationError(
                    "STORAGE_POOL_LOCK_POISONED: local datastore write operation lock is poisoned; restart the Decapod process before retrying."
                        .to_string(),
                ));
            }
            Err(TryLockError::WouldBlock) if started.elapsed() >= timeout => {
                return Err(DecapodError::ValidationError(format!(
                    "STORAGE_POOL_LOCK_TIMEOUT: could not acquire the local datastore write operation lock within {}ms. Another Decapod operation in this process is still running; retry after it exits.",
                    timeout.as_millis()
                )));
            }
            Err(TryLockError::WouldBlock) => {
                let remaining = timeout.saturating_sub(started.elapsed());
                thread::sleep(Duration::from_millis(25).min(remaining));
            }
        }
    }
}

fn read_operation_guard(
    entry: &'static PoolEntry,
) -> Result<RwLockReadGuard<'static, ()>, DecapodError> {
    let timeout = Duration::from_secs(OPERATION_LOCK_TIMEOUT_SECS);
    let started = Instant::now();
    loop {
        match entry.operation_lock.try_read() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if started.elapsed() >= timeout => {
                return Err(DecapodError::ValidationError(format!(
                    "STORAGE_POOL_LOCK_TIMEOUT: could not acquire the local datastore read operation lock within {}ms. Another Decapod operation in this process is still running; retry after it exits.",
                    timeout.as_millis()
                )));
            }
            Err(TryLockError::WouldBlock) => {
                let remaining = timeout.saturating_sub(started.elapsed());
                thread::sleep(Duration::from_millis(25).min(remaining));
            }
        }
    }
}

/// Retry a closure on normalized storage contention with exponential backoff.
///
/// Note: only usable with `FnMut` closures (not the `FnOnce` closures from `with_conn`).
/// Available for internal pool operations and future `StorageBackend` retry logic.
#[allow(dead_code)]
fn retry_on_busy<F, R>(mut f: F) -> Result<R, DecapodError>
where
    F: FnMut() -> Result<R, DecapodError>,
{
    let mut attempt = 0u32;
    loop {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) if is_busy_error(&e) && attempt < MAX_RETRIES => {
                attempt += 1;
                let delay_ms = (BASE_DELAY_MS * 2u64.pow(attempt - 1)).min(MAX_DELAY_MS);
                thread::sleep(Duration::from_millis(delay_ms));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Check if the normalized storage error is a retryable contention result.
fn is_busy_error(err: &DecapodError) -> bool {
    err.storage_failure_kind().is_contention()
}

/// Global pool instance (same lifetime as the process).
pub fn global_pool() -> &'static StoragePool {
    static POOL: OnceLock<StoragePool> = OnceLock::new();
    POOL.get_or_init(StoragePool::new)
}

#[cfg(test)]
#[path = "../../../tests/unit/core/pool_tests.rs"]
mod tests;
