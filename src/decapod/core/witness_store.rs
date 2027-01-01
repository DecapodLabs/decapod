//! Plane 4 host-local security `WitnessStore` (`DecapodLabs/decapod#2648`, `#2652`).
//!
//! Isolates security-critical action-admission nonces, persisted decisions/denials,
//! confined execution claims, causal execution witnesses, post-action reconciliation
//! receipts, and durable provenance flow taints away from ephemeral `group_broker`
//! IPC `request_dedupe` rows in `decapod.db` and away from synced `<repo>.decapod`
//! Git state.
//!
//! Invariants:
//! 1. Pruning or deleting `decapod.db::request_dedupe` can NEVER invalidate active
//!    nonces, causal witnesses, or flow taints stored in `HostWitnessStore`.
//! 2. `put_if_absent` is atomic under `BEGIN IMMEDIATE` + `PRIMARY KEY(kind, key)`,
//!    guaranteeing single-use nonce consumption, single-execution claim, and
//!    single-winner reconciliation across concurrent daemonless processes.
//! 3. Reads fall back cleanly to legacy `decapod.db::request_dedupe` (`action_*`)
//!    when a record predates `witnesses.db`, preserving 100% `0.x` compatibility.
//! 4. Plane 4 witnesses are strictly host-local and are NEVER committed into
//!    `<repo>.decapod` Git refs.

#![forbid(unsafe_code)]

use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error::DecapodError;
use crate::core::schemas;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// Dedicated host-local SQLite filename under `<decapod_data_root>/witnesses.db`.
pub const WITNESS_DB_NAME: &str = "witnesses.db";

/// Advisory flock sidecar coordinating cross-process / host-container access to `witnesses.db`
/// without SQLite WAL `-shm` shared-memory mmap (#2885).
pub const WITNESS_DB_LOCK_NAME: &str = "witnesses.db.lock";

/// Schema identifier for forensic quarantine receipts written by `recover_witness_db` (#2885).
pub const WITNESS_QUARANTINE_RECEIPT_SCHEMA: &str = "decapod.witness-quarantine-receipt.v1";

/// Schema identifier for `recover_witness_db` CLI/API reports (#2885).
pub const WITNESS_RECOVERY_REPORT_SCHEMA: &str = "decapod.witness-recovery-report.v1";

/// Schema identifier for `repair_witness_db` (`decapod state repair-witnesses`) reports (#2904).
pub const WITNESS_REPAIR_REPORT_SCHEMA: &str = "decapod.witness-repair-report.v1";

const WITNESS_LOCK_TIMEOUT: Duration = Duration::from_secs(10);
const SQLITE_MAGIC_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// Health classification returned by non-mutating `inspect_witness_db` (#2885).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WitnessDbHealthStatus {
    Missing,
    Healthy,
    Corrupt,
    Unreadable,
}

impl WitnessDbHealthStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Healthy => "healthy",
            Self::Corrupt => "corrupt",
            Self::Unreadable => "unreadable",
        }
    }
}

/// Non-mutating SQLite header + `PRAGMA quick_check` forensic integrity report for Plane 4
/// `witnesses.db` (#2885).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessDbIntegrityReport {
    pub path: String,
    pub status: WitnessDbHealthStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub page0_all_zero: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_mode: Option<String>,
    pub wal_present: bool,
    pub shm_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub witness_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_custody_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_kv_meta_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quick_check_errors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_command: Option<String>,
}

/// Preserved forensic sidecar entry archived alongside a corrupted `witnesses.db` (#2885).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarantinedSidecar {
    pub name: String,
    pub original_path: String,
    pub quarantined_path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Structured outcome emitted by governed Plane 4 forensic quarantine & reinitialization (#2885).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessDbRecoveryReport {
    pub schema: String,
    pub status: String,
    pub witness_db_path: String,
    pub pre_recovery_health: WitnessDbHealthStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_recovery_reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantine_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantined_db_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantine_receipt_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidecars_quarantined: Vec<QuarantinedSidecar>,
    pub reinitialized_journal_mode: String,
    pub post_recovery_health: WitnessDbHealthStatus,
}

/// Structured outcome emitted by `decapod state repair-witnesses` (#2904).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessRepairReport {
    pub schema: String,
    pub status: String,
    pub dry_run: bool,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_quarantine_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantine_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined_sidecars: Vec<QuarantinedSidecar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reinitialized_journal_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_repair_status: Option<String>,
}

struct WitnessFileLock(File);

impl Drop for WitnessFileLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

/// SQLite connection guarded by an advisory cross-process `flock` sidecar.
/// Field order ensures `conn` closes and removes any rollback journal BEFORE
/// `_lock` unlocks, preventing cross-VM `virtiofs` page-cache races (#2885).
struct LockedWitnessConnection {
    conn: Connection,
    _lock: WitnessFileLock,
}

impl Deref for LockedWitnessConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

fn witness_lock_path(witness_db_path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.lock", witness_db_path.display()))
}

fn sidecar_path(witness_db_path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", witness_db_path.display()))
}

fn is_wal_header_or_sidecars_present(witness_db_path: &Path) -> bool {
    if sidecar_path(witness_db_path, "-wal").exists()
        || sidecar_path(witness_db_path, "-shm").exists()
    {
        return true;
    }
    if let Ok(mut file) = File::open(witness_db_path) {
        use std::io::Read;
        let mut hdr = [0u8; 20];
        if file.read_exact(&mut hdr).is_ok()
            && &hdr[..16] == SQLITE_MAGIC_HEADER
            && (hdr[18] == 2 || hdr[19] == 2)
        {
            return true;
        }
    }
    false
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn acquire_witness_lock(
    witness_db_path: &Path,
    exclusive: bool,
    timeout: Duration,
) -> Result<WitnessFileLock, DecapodError> {
    if let Some(parent) = witness_db_path.parent() {
        fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    let lock_path = witness_lock_path(witness_db_path);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(DecapodError::IoError)?;
    let started = Instant::now();
    loop {
        let attempt = if exclusive {
            FileExt::try_lock_exclusive(&file)
        } else {
            FileExt::try_lock_shared(&file)
        };
        match attempt {
            Ok(()) => return Ok(WitnessFileLock(file)),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= timeout {
                    return Err(DecapodError::ValidationError(format!(
                        "WITNESS_STORE_LOCK_TIMEOUT: could not acquire {} advisory lock '{}' within {}ms",
                        if exclusive { "exclusive" } else { "shared" },
                        lock_path.display(),
                        timeout.as_millis()
                    )));
                }
                let remaining = timeout.saturating_sub(started.elapsed());
                thread::sleep(Duration::from_millis(15).min(remaining));
            }
            Err(err) => return Err(DecapodError::IoError(err)),
        }
    }
}

fn query_table_count_if_exists(conn: &Connection, table: &str) -> Result<usize, DecapodError> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .map_err(DecapodError::StorageError)?;
    if !exists {
        return Ok(0);
    }
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let count: i64 = conn
        .query_row(&sql, [], |r| r.get(0))
        .map_err(DecapodError::StorageError)?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// Inspect Plane 4 `witnesses.db` strictly read-only without creating files, lock sidecars,
/// or mutating any database bytes. Verifies raw SQLite header (catching zeroed page 0 and
/// truncated/non-SQLite files) and runs `PRAGMA quick_check` (#2885).
pub fn inspect_witness_db(witness_db_path: &Path) -> WitnessDbIntegrityReport {
    let path_str = witness_db_path.display().to_string();
    let wal_present = sidecar_path(witness_db_path, "-wal").exists();
    let shm_present = sidecar_path(witness_db_path, "-shm").exists();
    let recovery_hint = "decapod state witness recover".to_string();

    let meta = match fs::symlink_metadata(witness_db_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return WitnessDbIntegrityReport {
                path: path_str,
                status: WitnessDbHealthStatus::Missing,
                reason_code: None,
                detail: "Plane 4 host witness store has not been created yet".to_string(),
                file_bytes: None,
                sha256: None,
                page0_all_zero: false,
                journal_mode: None,
                wal_present,
                shm_present,
                witness_count: Some(0),
                workspace_custody_count: Some(0),
                host_kv_meta_count: Some(0),
                quick_check_errors: Vec::new(),
                recovery_command: None,
            };
        }
        Err(err) => {
            return WitnessDbIntegrityReport {
                path: path_str,
                status: WitnessDbHealthStatus::Unreadable,
                reason_code: Some("WITNESS_DB_UNREADABLE".to_string()),
                detail: format!("cannot stat Plane 4 witness store: {err}"),
                file_bytes: None,
                sha256: None,
                page0_all_zero: false,
                journal_mode: None,
                wal_present,
                shm_present,
                witness_count: None,
                workspace_custody_count: None,
                host_kv_meta_count: None,
                quick_check_errors: Vec::new(),
                recovery_command: Some(recovery_hint),
            };
        }
    };

    if !meta.file_type().is_file() {
        return WitnessDbIntegrityReport {
            path: path_str,
            status: WitnessDbHealthStatus::Corrupt,
            reason_code: Some("WITNESS_DB_NOT_REGULAR_FILE".to_string()),
            detail: "Plane 4 witness store path is not a regular file".to_string(),
            file_bytes: Some(meta.len()),
            sha256: None,
            page0_all_zero: false,
            journal_mode: None,
            wal_present,
            shm_present,
            witness_count: None,
            workspace_custody_count: None,
            host_kv_meta_count: None,
            quick_check_errors: Vec::new(),
            recovery_command: Some(recovery_hint),
        };
    }

    let bytes = match fs::read(witness_db_path) {
        Ok(b) => b,
        Err(err) => {
            return WitnessDbIntegrityReport {
                path: path_str,
                status: WitnessDbHealthStatus::Unreadable,
                reason_code: Some("WITNESS_DB_UNREADABLE".to_string()),
                detail: format!("cannot read Plane 4 witness store bytes: {err}"),
                file_bytes: Some(meta.len()),
                sha256: None,
                page0_all_zero: false,
                journal_mode: None,
                wal_present,
                shm_present,
                witness_count: None,
                workspace_custody_count: None,
                host_kv_meta_count: None,
                quick_check_errors: Vec::new(),
                recovery_command: Some(recovery_hint),
            };
        }
    };

    let file_bytes = bytes.len() as u64;
    let sha256 = sha256_prefixed(&bytes);
    let page0_len = bytes.len().min(4096);
    let page0_all_zero = page0_len >= 16 && bytes[..page0_len].iter().all(|&b| b == 0);

    if page0_all_zero {
        return WitnessDbIntegrityReport {
            path: path_str,
            status: WitnessDbHealthStatus::Corrupt,
            reason_code: Some("WITNESS_DB_PAGE0_ZEROED".to_string()),
            detail: format!(
                "SQLite page 0 (bytes 0..{page0_len}) is completely zeroed ({file_bytes} bytes total; missing \"SQLite format 3\\0\" header)"
            ),
            file_bytes: Some(file_bytes),
            sha256: Some(sha256),
            page0_all_zero: true,
            journal_mode: None,
            wal_present,
            shm_present,
            witness_count: None,
            workspace_custody_count: None,
            host_kv_meta_count: None,
            quick_check_errors: Vec::new(),
            recovery_command: Some(recovery_hint),
        };
    }

    if bytes.len() < 100 {
        return WitnessDbIntegrityReport {
            path: path_str,
            status: WitnessDbHealthStatus::Corrupt,
            reason_code: Some("WITNESS_DB_TRUNCATED_HEADER".to_string()),
            detail: format!(
                "SQLite header truncated ({file_bytes} bytes; valid SQLite databases require at least 100 header bytes)"
            ),
            file_bytes: Some(file_bytes),
            sha256: Some(sha256),
            page0_all_zero: false,
            journal_mode: None,
            wal_present,
            shm_present,
            witness_count: None,
            workspace_custody_count: None,
            host_kv_meta_count: None,
            quick_check_errors: Vec::new(),
            recovery_command: Some(recovery_hint),
        };
    }

    if !bytes.starts_with(SQLITE_MAGIC_HEADER) {
        return WitnessDbIntegrityReport {
            path: path_str,
            status: WitnessDbHealthStatus::Corrupt,
            reason_code: Some("WITNESS_DB_INVALID_HEADER".to_string()),
            detail:
                "existing local file does not start with valid \"SQLite format 3\\0\" magic header"
                    .to_string(),
            file_bytes: Some(file_bytes),
            sha256: Some(sha256),
            page0_all_zero: false,
            journal_mode: None,
            wal_present,
            shm_present,
            witness_count: None,
            workspace_custody_count: None,
            host_kv_meta_count: None,
            quick_check_errors: Vec::new(),
            recovery_command: Some(recovery_hint),
        };
    }

    let conn = match Connection::open_with_options(
        witness_db_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        Duration::from_secs(5),
    ) {
        Ok(c) => c,
        Err(err) => {
            let msg = err.to_string();
            let is_corrupt = msg.to_ascii_lowercase().contains("corrupt")
                || msg.to_ascii_lowercase().contains("not a database")
                || msg.to_ascii_lowercase().contains("malformed");
            return WitnessDbIntegrityReport {
                path: path_str,
                status: if is_corrupt {
                    WitnessDbHealthStatus::Corrupt
                } else {
                    WitnessDbHealthStatus::Unreadable
                },
                reason_code: Some(if is_corrupt {
                    "WITNESS_DB_CORRUPT".to_string()
                } else {
                    "WITNESS_DB_UNREADABLE".to_string()
                }),
                detail: format!("failed to open Plane 4 witness store read-only: {msg}"),
                file_bytes: Some(file_bytes),
                sha256: Some(sha256),
                page0_all_zero: false,
                journal_mode: None,
                wal_present,
                shm_present,
                witness_count: None,
                workspace_custody_count: None,
                host_kv_meta_count: None,
                quick_check_errors: Vec::new(),
                recovery_command: Some(recovery_hint),
            };
        }
    };

    let quick_check_rows: Result<Vec<String>, DecapodError> = (|| {
        let mut stmt = conn
            .prepare("SELECT quick_check FROM pragma_quick_check")
            .map_err(DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(DecapodError::StorageError)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(DecapodError::StorageError)?);
        }
        Ok(out)
    })();

    let quick_check_rows = match quick_check_rows {
        Ok(rows) => rows,
        Err(err) => {
            return WitnessDbIntegrityReport {
                path: path_str,
                status: WitnessDbHealthStatus::Corrupt,
                reason_code: Some("WITNESS_DB_QUICK_CHECK_FAILED".to_string()),
                detail: format!("PRAGMA quick_check failed: {err}"),
                file_bytes: Some(file_bytes),
                sha256: Some(sha256),
                page0_all_zero: false,
                journal_mode: None,
                wal_present,
                shm_present,
                witness_count: None,
                workspace_custody_count: None,
                host_kv_meta_count: None,
                quick_check_errors: vec![err.to_string()],
                recovery_command: Some(recovery_hint),
            };
        }
    };

    if quick_check_rows.len() != 1 || !quick_check_rows[0].eq_ignore_ascii_case("ok") {
        return WitnessDbIntegrityReport {
            path: path_str,
            status: WitnessDbHealthStatus::Corrupt,
            reason_code: Some("WITNESS_DB_QUICK_CHECK_FAILED".to_string()),
            detail: format!(
                "PRAGMA quick_check reported integrity violation(s): {}",
                quick_check_rows.join("; ")
            ),
            file_bytes: Some(file_bytes),
            sha256: Some(sha256),
            page0_all_zero: false,
            journal_mode: None,
            wal_present,
            shm_present,
            witness_count: None,
            workspace_custody_count: None,
            host_kv_meta_count: None,
            quick_check_errors: quick_check_rows,
            recovery_command: Some(recovery_hint),
        };
    }

    let journal_mode = conn
        .query_row("SELECT journal_mode FROM pragma_journal_mode", [], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .map(|m| m.to_ascii_lowercase());
    let witness_count = query_table_count_if_exists(&conn, "action_witnesses").ok();
    let workspace_custody_count = query_table_count_if_exists(&conn, "workspace_custody").ok();
    let host_kv_meta_count = query_table_count_if_exists(&conn, "host_kv_meta").ok();

    WitnessDbIntegrityReport {
        path: path_str,
        status: WitnessDbHealthStatus::Healthy,
        reason_code: None,
        detail: format!(
            "SQLite header and PRAGMA quick_check passed (journal_mode={}, witnesses={})",
            journal_mode.as_deref().unwrap_or("unknown"),
            witness_count.unwrap_or(0)
        ),
        file_bytes: Some(file_bytes),
        sha256: Some(sha256),
        page0_all_zero: false,
        journal_mode,
        wal_present,
        shm_present,
        witness_count,
        workspace_custody_count,
        host_kv_meta_count,
        quick_check_errors: Vec::new(),
        recovery_command: None,
    }
}

/// Governed forensic quarantine and clean rollback-journal (`DELETE`) reinitialization of
/// Plane 4 `witnesses.db` (#2885, `INV-STORE-BOUNDARY`).
///
/// Preserves the exact original corrupt `witnesses.db` bytes plus any `-wal`/`-shm`/`-journal`
/// sidecars alongside an immutable SHA-256 `quarantine-receipt.json` before reinitializing.
/// Refuses to overwrite a healthy witness database unless `force_if_healthy` is explicitly set.
pub fn recover_witness_db(
    witness_db_path: &Path,
    quarantine_dir: Option<&Path>,
    force_if_healthy: bool,
) -> Result<WitnessDbRecoveryReport, DecapodError> {
    let _lock = acquire_witness_lock(witness_db_path, true, WITNESS_LOCK_TIMEOUT)?;
    let pre = inspect_witness_db(witness_db_path);

    if pre.status == WitnessDbHealthStatus::Healthy && !force_if_healthy {
        return Err(DecapodError::ValidationError(format!(
            "WITNESS_DB_ALREADY_HEALTHY: Plane 4 witness store at '{}' passed SQLite header and PRAGMA quick_check ({}); refusing destructive reinitialization without --force",
            witness_db_path.display(),
            pre.detail
        )));
    }

    if pre.status == WitnessDbHealthStatus::Missing {
        let conn = Connection::open(witness_db_path).map_err(DecapodError::StorageError)?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 10000; PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;",
        )
        .map_err(DecapodError::StorageError)?;
        conn.execute_batch(ACTION_WITNESSES_SCHEMA)
            .map_err(DecapodError::StorageError)?;
        drop(conn);
        let post = inspect_witness_db(witness_db_path);
        return Ok(WitnessDbRecoveryReport {
            schema: WITNESS_RECOVERY_REPORT_SCHEMA.to_string(),
            status: "initialized_from_missing".to_string(),
            witness_db_path: witness_db_path.display().to_string(),
            pre_recovery_health: pre.status,
            pre_recovery_reason_code: pre.reason_code,
            original_bytes: None,
            original_sha256: None,
            quarantine_dir: None,
            quarantined_db_path: None,
            quarantine_receipt_path: None,
            sidecars_quarantined: Vec::new(),
            reinitialized_journal_mode: post.journal_mode.unwrap_or_else(|| "delete".to_string()),
            post_recovery_health: post.status,
        });
    }

    let parent = witness_db_path.parent().unwrap_or(Path::new("."));
    let qdir = match quarantine_dir {
        Some(custom) => custom.to_path_buf(),
        None => parent.join("quarantine").join(format!(
            "witnesses-corrupt-{}-{}",
            crate::core::time::now_epoch_z(),
            crate::core::ulid::new_ulid()
        )),
    };
    let qdb = qdir.join(WITNESS_DB_NAME);
    if qdb.exists() {
        return Err(DecapodError::ValidationError(format!(
            "WITNESS_QUARANTINE_CONFLICT: quarantine destination '{}' already exists; choose a fresh directory so prior forensic evidence is never overwritten",
            qdb.display()
        )));
    }
    fs::create_dir_all(&qdir).map_err(DecapodError::IoError)?;

    // Copy original corrupt witnesses.db and verify byte-for-byte SHA-256 parity.
    let original_bytes_vec = fs::read(witness_db_path).map_err(DecapodError::IoError)?;
    let original_bytes = original_bytes_vec.len() as u64;
    let original_sha256 = sha256_prefixed(&original_bytes_vec);
    fs::write(&qdb, &original_bytes_vec).map_err(DecapodError::IoError)?;
    let archived_check = fs::read(&qdb).map_err(DecapodError::IoError)?;
    if sha256_prefixed(&archived_check) != original_sha256 {
        return Err(DecapodError::ValidationError(
            "WITNESS_QUARANTINE_HASH_MISMATCH: archived forensic copy failed SHA-256 verification"
                .to_string(),
        ));
    }

    // Archive any SQLite sidecars (-wal, -shm, -journal) with SHA-256 verification.
    let mut sidecars_quarantined = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = sidecar_path(witness_db_path, suffix);
        if src.is_file() {
            let sbytes = fs::read(&src).map_err(DecapodError::IoError)?;
            let ssha = sha256_prefixed(&sbytes);
            let name = format!("{WITNESS_DB_NAME}{suffix}");
            let dst = qdir.join(&name);
            fs::write(&dst, &sbytes).map_err(DecapodError::IoError)?;
            sidecars_quarantined.push(QuarantinedSidecar {
                name,
                original_path: src.display().to_string(),
                quarantined_path: dst.display().to_string(),
                bytes: sbytes.len() as u64,
                sha256: ssha,
            });
        }
    }

    // Persist immutable forensic quarantine receipt before removing corrupt live files.
    let receipt_path = qdir.join("quarantine-receipt.json");
    let receipt_payload = serde_json::json!({
        "schema": WITNESS_QUARANTINE_RECEIPT_SCHEMA,
        "quarantined_at": crate::core::time::now_epoch_z(),
        "source_path": witness_db_path.display().to_string(),
        "quarantine_dir": qdir.display().to_string(),
        "quarantined_db_path": qdb.display().to_string(),
        "original_bytes": original_bytes,
        "original_sha256": original_sha256,
        "page0_all_zero": pre.page0_all_zero,
        "pre_recovery_report": &pre,
        "sidecars_quarantined": &sidecars_quarantined,
    });
    let receipt_bytes = serde_json::to_vec_pretty(&receipt_payload)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    fs::write(&receipt_path, &receipt_bytes).map_err(DecapodError::IoError)?;

    // Remove corrupt live DB + stale WAL/SHM/journal sidecars, then initialize fresh DELETE-mode DB.
    fs::remove_file(witness_db_path).map_err(DecapodError::IoError)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = sidecar_path(witness_db_path, suffix);
        if src.exists() {
            let _ = fs::remove_file(&src);
        }
    }

    let conn = Connection::open(witness_db_path).map_err(DecapodError::StorageError)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 10000; PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;",
    )
    .map_err(DecapodError::StorageError)?;
    conn.execute_batch(ACTION_WITNESSES_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    drop(conn);

    let post = inspect_witness_db(witness_db_path);
    if post.status != WitnessDbHealthStatus::Healthy {
        return Err(DecapodError::ValidationError(format!(
            "WITNESS_RECOVERY_POSTCHECK_FAILED: reinitialized witness store failed post-recovery check: {}",
            post.detail
        )));
    }

    Ok(WitnessDbRecoveryReport {
        schema: WITNESS_RECOVERY_REPORT_SCHEMA.to_string(),
        status: "recovered".to_string(),
        witness_db_path: witness_db_path.display().to_string(),
        pre_recovery_health: pre.status,
        pre_recovery_reason_code: pre.reason_code,
        original_bytes: Some(original_bytes),
        original_sha256: Some(original_sha256),
        quarantine_dir: Some(qdir.display().to_string()),
        quarantined_db_path: Some(qdb.display().to_string()),
        quarantine_receipt_path: Some(receipt_path.display().to_string()),
        sidecars_quarantined,
        reinitialized_journal_mode: post.journal_mode.unwrap_or_else(|| "delete".to_string()),
        post_recovery_health: post.status,
    })
}

fn initialize_witness_db_locked(witness_db_path: &Path) -> Result<(), DecapodError> {
    if let Some(parent) = witness_db_path.parent() {
        fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    let conn = Connection::open(witness_db_path).map_err(DecapodError::StorageError)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 10000; PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;",
    )
    .map_err(DecapodError::StorageError)?;
    conn.execute_batch(ACTION_WITNESSES_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    Ok(())
}

fn unique_corrupt_quarantine_tag(witness_db_path: &Path) -> (String, PathBuf) {
    let ts = crate::core::time::now_epoch_z();
    let candidate = PathBuf::from(format!("{}.corrupt.{ts}", witness_db_path.display()));
    if !candidate.exists() {
        return (ts, candidate);
    }
    let tag = format!("{ts}.{}", crate::core::ulid::new_ulid());
    let unique = PathBuf::from(format!("{}.corrupt.{tag}", witness_db_path.display()));
    (tag, unique)
}

/// Inspect Plane 4 `witnesses.db` and, when corrupted, atomically quarantine it (plus any
/// `-wal`/`-shm`/`-journal` sidecars) to a timestamped sibling `.corrupt.<utc-ts>` path and
/// reinitialize a fresh valid Plane 4 SQLite schema (#2904, `INV-STORE-BOUNDARY`).
///
/// - When healthy or absent, performs zero disk mutations (`status: "healthy"` or `"absent"`).
/// - When corrupted and `dry_run` is `true`, performs zero disk mutations and returns
///   `status: "corrupt_dry_run"` with exact path, size, and planned quarantine path.
/// - When corrupted and `dry_run` is `false`, acquires an exclusive advisory lock, re-checks
///   integrity, atomically moves corrupt files to `.local/witnesses.db.corrupt.<utc-ts>`,
///   reinitializes the fresh Plane 4 schema, and verifies post-repair health (`status: "repaired"`).
pub fn repair_witness_db(
    witness_db_path: &Path,
    dry_run: bool,
) -> Result<WitnessRepairReport, DecapodError> {
    let pre = inspect_witness_db(witness_db_path);
    match pre.status {
        WitnessDbHealthStatus::Missing => {
            return Ok(WitnessRepairReport {
                schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
                status: "absent".to_string(),
                dry_run,
                path: pre.path,
                size_bytes: None,
                original_sha256: None,
                reason_code: None,
                detail: pre.detail,
                planned_quarantine_path: None,
                quarantine_path: None,
                quarantined_sidecars: Vec::new(),
                reinitialized_journal_mode: None,
                post_repair_status: None,
            });
        }
        WitnessDbHealthStatus::Healthy => {
            return Ok(WitnessRepairReport {
                schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
                status: "healthy".to_string(),
                dry_run,
                path: pre.path,
                size_bytes: pre.file_bytes,
                original_sha256: pre.sha256,
                reason_code: None,
                detail: pre.detail,
                planned_quarantine_path: None,
                quarantine_path: None,
                quarantined_sidecars: Vec::new(),
                reinitialized_journal_mode: pre.journal_mode,
                post_repair_status: Some("healthy".to_string()),
            });
        }
        WitnessDbHealthStatus::Corrupt | WitnessDbHealthStatus::Unreadable => {
            if dry_run {
                let (_tag, planned) = unique_corrupt_quarantine_tag(witness_db_path);
                return Ok(WitnessRepairReport {
                    schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
                    status: "corrupt_dry_run".to_string(),
                    dry_run: true,
                    path: pre.path,
                    size_bytes: pre.file_bytes,
                    original_sha256: pre.sha256,
                    reason_code: pre.reason_code,
                    detail: pre.detail,
                    planned_quarantine_path: Some(planned.display().to_string()),
                    quarantine_path: None,
                    quarantined_sidecars: Vec::new(),
                    reinitialized_journal_mode: None,
                    post_repair_status: None,
                });
            }
        }
    }

    let _lock = acquire_witness_lock(witness_db_path, true, WITNESS_LOCK_TIMEOUT)?;
    let locked_pre = inspect_witness_db(witness_db_path);
    match locked_pre.status {
        WitnessDbHealthStatus::Missing => {
            return Ok(WitnessRepairReport {
                schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
                status: "absent".to_string(),
                dry_run: false,
                path: locked_pre.path,
                size_bytes: None,
                original_sha256: None,
                reason_code: None,
                detail: locked_pre.detail,
                planned_quarantine_path: None,
                quarantine_path: None,
                quarantined_sidecars: Vec::new(),
                reinitialized_journal_mode: None,
                post_repair_status: None,
            });
        }
        WitnessDbHealthStatus::Healthy => {
            return Ok(WitnessRepairReport {
                schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
                status: "healthy".to_string(),
                dry_run: false,
                path: locked_pre.path,
                size_bytes: locked_pre.file_bytes,
                original_sha256: locked_pre.sha256,
                reason_code: None,
                detail: locked_pre.detail,
                planned_quarantine_path: None,
                quarantine_path: None,
                quarantined_sidecars: Vec::new(),
                reinitialized_journal_mode: locked_pre.journal_mode,
                post_repair_status: Some("healthy".to_string()),
            });
        }
        WitnessDbHealthStatus::Corrupt | WitnessDbHealthStatus::Unreadable => {}
    }

    let (tag, quarantine_path) = unique_corrupt_quarantine_tag(witness_db_path);
    let original_bytes = locked_pre
        .file_bytes
        .or_else(|| fs::metadata(witness_db_path).ok().map(|m| m.len()));
    let original_sha256 = locked_pre.sha256.clone();

    fs::rename(witness_db_path, &quarantine_path).map_err(DecapodError::IoError)?;

    let mut quarantined_sidecars = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = sidecar_path(witness_db_path, suffix);
        if src.is_file() {
            let sbytes = fs::read(&src).map_err(DecapodError::IoError)?;
            let ssha = sha256_prefixed(&sbytes);
            let dst = PathBuf::from(format!(
                "{}{suffix}.corrupt.{tag}",
                witness_db_path.display()
            ));
            fs::rename(&src, &dst).map_err(DecapodError::IoError)?;
            quarantined_sidecars.push(QuarantinedSidecar {
                name: format!("{WITNESS_DB_NAME}{suffix}"),
                original_path: src.display().to_string(),
                quarantined_path: dst.display().to_string(),
                bytes: sbytes.len() as u64,
                sha256: ssha,
            });
        }
    }

    initialize_witness_db_locked(witness_db_path)?;

    let post = inspect_witness_db(witness_db_path);
    if post.status != WitnessDbHealthStatus::Healthy {
        return Err(DecapodError::ValidationError(format!(
            "WITNESS_REPAIR_POSTCHECK_FAILED: reinitialized witness store failed post-repair check: {}",
            post.detail
        )));
    }

    Ok(WitnessRepairReport {
        schema: WITNESS_REPAIR_REPORT_SCHEMA.to_string(),
        status: "repaired".to_string(),
        dry_run: false,
        path: witness_db_path.display().to_string(),
        size_bytes: original_bytes,
        original_sha256,
        reason_code: locked_pre.reason_code,
        detail: format!(
            "Quarantined corrupt Plane 4 witness store to '{}' and reinitialized clean rollback-journal schema",
            quarantine_path.display()
        ),
        planned_quarantine_path: None,
        quarantine_path: Some(quarantine_path.display().to_string()),
        quarantined_sidecars,
        reinitialized_journal_mode: Some(post.journal_mode.unwrap_or_else(|| "delete".to_string())),
        post_repair_status: Some(post.status.as_str().to_string()),
    })
}

pub const ACTION_WITNESSES_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS action_witnesses (
        kind TEXT NOT NULL,
        key TEXT NOT NULL,
        payload_hash TEXT NOT NULL,
        status TEXT NOT NULL,
        commit_marker TEXT NOT NULL,
        envelope_json TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY(kind, key)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_action_witnesses_kind ON action_witnesses(kind);
    CREATE TABLE IF NOT EXISTS workspace_custody (
        custody_kind TEXT NOT NULL,
        custody_key TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY(custody_kind, custody_key)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_workspace_custody_kind ON workspace_custody(custody_kind);
    CREATE TABLE IF NOT EXISTS host_kv_meta (
        namespace TEXT NOT NULL,
        meta_key TEXT NOT NULL,
        value_json TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY(namespace, meta_key)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_host_kv_meta_ns ON host_kv_meta(namespace);
";

/// Live host-local workspace custody record (reservations, leases, ledger entries),
/// pruned on release/reclaim so idle rows scale O(concurrent work).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCustodyRecord {
    pub custody_kind: String,
    pub custody_key: String,
    pub payload_json: String,
    pub updated_at: String,
}

/// Discriminant for all security-critical Plane 4 witness artifacts previously
/// multiplexed into `decapod.db::request_dedupe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WitnessKind {
    AdmissionNonce,
    AdmissionDecision,
    AdmissionDenial,
    ExecutionClaim,
    ExecutionWitness,
    ReconcileReceipt,
    WorktreeFlowTaint,
    TaskFlowTaint,
    AuthoringBinding,
}

impl WitnessKind {
    pub const ALL: [Self; 9] = [
        Self::AdmissionNonce,
        Self::AdmissionDecision,
        Self::AdmissionDenial,
        Self::ExecutionClaim,
        Self::ExecutionWitness,
        Self::ReconcileReceipt,
        Self::WorktreeFlowTaint,
        Self::TaskFlowTaint,
        Self::AuthoringBinding,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdmissionNonce => "admission_nonce",
            Self::AdmissionDecision => "admission_decision",
            Self::AdmissionDenial => "admission_denial",
            Self::ExecutionClaim => "execution_claim",
            Self::ExecutionWitness => "execution_witness",
            Self::ReconcileReceipt => "reconcile_receipt",
            Self::WorktreeFlowTaint => "worktree_flow_taint",
            Self::TaskFlowTaint => "task_flow_taint",
            Self::AuthoringBinding => "authoring_binding",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "admission_nonce" => Some(Self::AdmissionNonce),
            "admission_decision" => Some(Self::AdmissionDecision),
            "admission_denial" => Some(Self::AdmissionDenial),
            "execution_claim" => Some(Self::ExecutionClaim),
            "execution_witness" => Some(Self::ExecutionWitness),
            "reconcile_receipt" => Some(Self::ReconcileReceipt),
            "worktree_flow_taint" => Some(Self::WorktreeFlowTaint),
            "task_flow_taint" => Some(Self::TaskFlowTaint),
            "authoring_binding" => Some(Self::AuthoringBinding),
            _ => None,
        }
    }

    pub const fn legacy_prefix(self) -> &'static str {
        match self {
            Self::AdmissionNonce => "action_admission_nonce:",
            Self::AdmissionDecision => "action_admission_decision:",
            Self::AdmissionDenial => "action_admission_denial:",
            Self::ExecutionClaim => "action_execution_claim:",
            Self::ExecutionWitness => "action_execution_witness:",
            Self::ReconcileReceipt => "action_reconcile_receipt:",
            Self::WorktreeFlowTaint => "action_flow_taint:",
            Self::TaskFlowTaint => "action_task_flow_taint:",
            Self::AuthoringBinding => "action_authoring_binding:",
        }
    }

    pub fn legacy_request_id(self, key: &str) -> String {
        format!("{}{key}", self.legacy_prefix())
    }

    pub fn from_legacy_request_id(request_id: &str) -> Option<(Self, &str)> {
        for kind in Self::ALL {
            if let Some(rest) = request_id.strip_prefix(kind.legacy_prefix()) {
                return Some((kind, rest));
            }
        }
        None
    }
}

/// Canonical durable Plane 4 witness entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessRecord {
    pub kind: WitnessKind,
    pub key: String,
    pub payload_hash: String,
    pub status: String,
    pub commit_marker: String,
    pub envelope_json: String,
    pub created_at: String,
}

/// Summary produced when lifting legacy `action_*` rows from `decapod.db::request_dedupe`
/// into Plane 4 `HostWitnessStore`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessMigrationReport {
    pub legacy_rows_scanned: usize,
    pub migrated_new: usize,
    pub already_present: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
}

/// Backend-neutral contract for Plane 4 host-local action custody & witness persistence.
pub trait WitnessStore: Send + Sync {
    /// Retrieve a witness entry by `(kind, key)`.
    fn get(&self, kind: WitnessKind, key: &str) -> Result<Option<WitnessRecord>, DecapodError>;

    /// Atomically insert `record` iff `(record.kind, record.key)` does not exist.
    /// Returns `Ok(true)` when newly inserted, `Ok(false)` on replay/duplicate.
    fn put_if_absent(&self, record: &WitnessRecord) -> Result<bool, DecapodError>;

    /// Insert or replace `record` atomically (used for monotonic flow-taint merges
    /// and denial baselines).
    fn upsert(&self, record: &WitnessRecord) -> Result<(), DecapodError>;

    /// List all records matching `kind` (or all kinds when `None`).
    fn list(&self, kind: Option<WitnessKind>) -> Result<Vec<WitnessRecord>, DecapodError>;

    /// Return total persisted witness count.
    fn count(&self) -> Result<usize, DecapodError> {
        Ok(self.list(None)?.len())
    }
}

/// Dedicated Plane 4 host-local SQLite witness store at `<store_root>/witnesses.db`,
/// with optional read-only legacy fallback to `<store_root>/decapod.db::request_dedupe`.
#[derive(Debug, Clone)]
pub struct HostWitnessStore {
    witness_db_path: PathBuf,
    legacy_db_path: Option<PathBuf>,
}

impl HostWitnessStore {
    /// Open or create a dedicated host-local witness store under `store_root`,
    /// enabling read-only compatibility fallback to `<store_root>/decapod.db::request_dedupe`.
    pub fn open(store_root: &Path) -> Result<Self, DecapodError> {
        let store = Self {
            witness_db_path: store_root.join(WITNESS_DB_NAME),
            legacy_db_path: Some(store_root.join(schemas::LOCAL_DB_NAME)),
        };
        store.ensure_initialized()?;
        Ok(store)
    }

    /// Open a strictly isolated witness store with NO legacy `decapod.db` fallback
    /// (used in sidecar-only mode and isolation regression tests).
    pub fn open_isolated(witness_db_path: &Path) -> Result<Self, DecapodError> {
        let store = Self {
            witness_db_path: witness_db_path.to_path_buf(),
            legacy_db_path: None,
        };
        store.ensure_initialized()?;
        Ok(store)
    }

    /// Open a strictly isolated witness store ONLY when `witness_db_path` already
    /// exists on disk (never creating parent directories or empty SQLite files on reads).
    pub fn open_isolated_if_exists(witness_db_path: &Path) -> Result<Option<Self>, DecapodError> {
        if !witness_db_path.is_file() {
            return Ok(None);
        }
        let store = Self {
            witness_db_path: witness_db_path.to_path_buf(),
            legacy_db_path: None,
        };
        store.ensure_initialized()?;
        Ok(Some(store))
    }

    /// Open the Plane 4 host-local witness store for `store_root`, enforcing strict
    /// isolation (never opening `decapod.db`) when `[repo] backend = "state"`.
    pub fn open_for_store(store_root: &Path) -> Result<Self, DecapodError> {
        crate::core::state_runtime::open_witness_store_for_store(store_root)
    }

    /// Read a bounded host-local metadata entry from `host_kv_meta`.
    pub fn read_host_meta(
        &self,
        namespace: &str,
        key: &str,
    ) -> Result<Option<String>, DecapodError> {
        let conn = self.connect_read()?;
        conn.query_row(
            "SELECT value_json FROM host_kv_meta WHERE namespace = ?1 AND meta_key = ?2 LIMIT 1",
            params![namespace, key],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(DecapodError::StorageError)
    }

    /// Atomically upsert a bounded host-local metadata entry in `host_kv_meta`.
    pub fn write_host_meta(
        &self,
        namespace: &str,
        key: &str,
        value_json: &str,
    ) -> Result<(), DecapodError> {
        let conn = self.connect_write()?;
        let now = crate::core::time::now_epoch_z();
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "INSERT OR REPLACE INTO host_kv_meta (namespace, meta_key, value_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![namespace, key, value_json, now],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(_) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(())
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Atomically remove a host-local metadata entry from `host_kv_meta`.
    pub fn delete_host_meta(&self, namespace: &str, key: &str) -> Result<bool, DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "DELETE FROM host_kv_meta WHERE namespace = ?1 AND meta_key = ?2",
                params![namespace, key],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(changed) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(changed > 0)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Atomically upsert a live host-local workspace custody entry (`#2648`).
    pub fn upsert_workspace_custody(
        &self,
        custody_kind: &str,
        custody_key: &str,
        payload_json: &str,
    ) -> Result<(), DecapodError> {
        let conn = self.connect_write()?;
        let now = crate::core::time::now_epoch_z();
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "INSERT OR REPLACE INTO workspace_custody (custody_kind, custody_key, payload_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![custody_kind, custody_key, payload_json, now],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(_) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(())
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Retrieve a single live host-local workspace custody entry.
    pub fn get_workspace_custody(
        &self,
        custody_kind: &str,
        custody_key: &str,
    ) -> Result<Option<WorkspaceCustodyRecord>, DecapodError> {
        let conn = self.connect_read()?;
        conn.query_row(
            "SELECT custody_kind, custody_key, payload_json, updated_at
             FROM workspace_custody
             WHERE custody_kind = ?1 AND custody_key = ?2
             LIMIT 1",
            params![custody_kind, custody_key],
            |r| {
                Ok(WorkspaceCustodyRecord {
                    custody_kind: r.get(0)?,
                    custody_key: r.get(1)?,
                    payload_json: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            },
        )
        .optional()
        .map_err(DecapodError::StorageError)
    }

    /// Prune a workspace custody entry on release/reclaim so idle rows scale O(concurrent work).
    pub fn remove_workspace_custody(
        &self,
        custody_kind: &str,
        custody_key: &str,
    ) -> Result<bool, DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "DELETE FROM workspace_custody WHERE custody_kind = ?1 AND custody_key = ?2",
                params![custody_kind, custody_key],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(changed) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(changed > 0)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// List all live workspace custody records across all custody kinds.
    pub fn list_workspace_custody(&self) -> Result<Vec<WorkspaceCustodyRecord>, DecapodError> {
        let conn = self.connect_read()?;
        let mut stmt = conn
            .prepare(
                "SELECT custody_kind, custody_key, payload_json, updated_at
                 FROM workspace_custody
                 ORDER BY custody_kind ASC, custody_key ASC",
            )
            .map_err(DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WorkspaceCustodyRecord {
                    custody_kind: r.get(0)?,
                    custody_key: r.get(1)?,
                    payload_json: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .map_err(DecapodError::StorageError)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(DecapodError::StorageError)?);
        }
        Ok(out)
    }

    /// List all live workspace custody records for a specific `custody_kind`.
    pub fn list_workspace_custody_by_kind(
        &self,
        custody_kind: &str,
    ) -> Result<Vec<WorkspaceCustodyRecord>, DecapodError> {
        let conn = self.connect_read()?;
        let mut stmt = conn
            .prepare(
                "SELECT custody_kind, custody_key, payload_json, updated_at
                 FROM workspace_custody
                 WHERE custody_kind = ?1
                 ORDER BY custody_key ASC",
            )
            .map_err(DecapodError::StorageError)?;
        let rows = stmt
            .query_map([custody_kind], |r| {
                Ok(WorkspaceCustodyRecord {
                    custody_kind: r.get(0)?,
                    custody_key: r.get(1)?,
                    payload_json: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .map_err(DecapodError::StorageError)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(DecapodError::StorageError)?);
        }
        Ok(out)
    }

    /// Atomically remove a Plane 4 host-local witness entry (used for retiring
    /// host-local worktree custody bindings on release/detach/handoff/done).
    pub fn delete(&self, kind: WitnessKind, key: &str) -> Result<bool, DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "DELETE FROM action_witnesses WHERE kind = ?1 AND key = ?2",
                params![kind.as_str(), key],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(changed) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(changed > 0)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.witness_db_path
    }

    fn map_witness_storage_error(&self, err: crate::core::db::Error) -> DecapodError {
        if let crate::core::db::Error::Dactyl(memoria_core::data_handler::DactylError::Adapter {
            kind: memoria_core::data_handler::AdapterErrorKind::Corrupt,
            code,
            message,
        }) = err
        {
            return DecapodError::StorageError(crate::core::db::Error::Dactyl(
                memoria_core::data_handler::DactylError::Adapter {
                    kind: memoria_core::data_handler::AdapterErrorKind::Corrupt,
                    code,
                    message: format!(
                        "{message} — Plane 4 witness store '{}' appears corrupted; run `decapod state repair-witnesses --dry-run` to inspect safely or `decapod state repair-witnesses` to quarantine and reinitialize",
                        self.witness_db_path.display()
                    ),
                },
            ));
        }
        DecapodError::StorageError(err)
    }

    fn ensure_initialized(&self) -> Result<(), DecapodError> {
        if let Some(parent) = self.witness_db_path.parent() {
            fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let conn = self.connect_write()?;
        conn.execute_batch(ACTION_WITNESSES_SCHEMA)
            .map_err(|e| self.map_witness_storage_error(e))?;
        Ok(())
    }

    fn connect_write(&self) -> Result<LockedWitnessConnection, DecapodError> {
        let lock = acquire_witness_lock(&self.witness_db_path, true, WITNESS_LOCK_TIMEOUT)?;
        if is_wal_header_or_sidecars_present(&self.witness_db_path) {
            // Cleanly checkpoint and transition any pre-existing legacy WAL-mode witnesses.db
            // into rollback-journal DELETE mode while holding the exclusive flock, then close
            // the connection and remove any residual -wal/-shm sidecars (#2885).
            let transition_conn = Connection::open(&self.witness_db_path)
                .map_err(|e| self.map_witness_storage_error(e))?;
            transition_conn
                .execute_batch(
                    "PRAGMA busy_timeout = 10000; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;",
                )
                .map_err(|e| self.map_witness_storage_error(e))?;
            let observed_mode: String = transition_conn
                .query_row("SELECT journal_mode FROM pragma_journal_mode", [], |r| {
                    r.get(0)
                })
                .map_err(|e| self.map_witness_storage_error(e))?;
            drop(transition_conn);
            if observed_mode.eq_ignore_ascii_case("delete") {
                for suffix in ["-wal", "-shm"] {
                    let sidecar = sidecar_path(&self.witness_db_path, suffix);
                    if sidecar.exists() {
                        let _ = fs::remove_file(&sidecar);
                    }
                }
            }
        }
        let conn = Connection::open(&self.witness_db_path)
            .map_err(|e| self.map_witness_storage_error(e))?;
        // Never use SQLite WAL mode / -shm mmap across host <-> container virtiofs bind mounts (#2885).
        // Rollback journal (DELETE) + FULL sync + advisory flock prevents page-0 corruption and
        // ensures no -wal/-shm shared-memory files are created.
        conn.execute_batch(
            "PRAGMA busy_timeout = 10000; PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;",
        )
        .map_err(|e| self.map_witness_storage_error(e))?;
        Ok(LockedWitnessConnection { conn, _lock: lock })
    }

    fn connect_read(&self) -> Result<LockedWitnessConnection, DecapodError> {
        let lock = acquire_witness_lock(&self.witness_db_path, false, WITNESS_LOCK_TIMEOUT)?;
        let conn = Connection::open_with_options(
            &self.witness_db_path,
            memoria_core::data_handler::AccessMode::ReadOnly,
            WITNESS_LOCK_TIMEOUT,
        )
        .map_err(|e| self.map_witness_storage_error(e))?;
        Ok(LockedWitnessConnection { conn, _lock: lock })
    }

    fn read_legacy_fallback(
        &self,
        kind: WitnessKind,
        key: &str,
    ) -> Result<Option<WitnessRecord>, DecapodError> {
        let Some(ref legacy_path) = self.legacy_db_path else {
            return Ok(None);
        };
        if !legacy_path.exists() {
            return Ok(None);
        }
        let conn = crate::core::db::db_connect_readonly_bounded(
            &legacy_path.to_string_lossy(),
            std::time::Duration::from_secs(5),
        )?;
        let has_table: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'request_dedupe')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if !has_table {
            return Ok(None);
        }
        let req_id = kind.legacy_request_id(key);
        let row = conn
            .query_row(
                "SELECT payload_hash, status, COALESCE(commit_marker, ''), COALESCE(result_envelope, ''), created_at
                 FROM request_dedupe WHERE request_id = ?1 LIMIT 1",
                [&req_id],
                |r| {
                    Ok(WitnessRecord {
                        kind,
                        key: key.to_string(),
                        payload_hash: r.get(0)?,
                        status: r.get(1)?,
                        commit_marker: r.get(2)?,
                        envelope_json: r.get(3)?,
                        created_at: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(DecapodError::StorageError)?;
        Ok(row)
    }

    fn list_legacy_fallback(
        &self,
        kind_filter: Option<WitnessKind>,
    ) -> Result<Vec<WitnessRecord>, DecapodError> {
        let Some(ref legacy_path) = self.legacy_db_path else {
            return Ok(Vec::new());
        };
        if !legacy_path.exists() {
            return Ok(Vec::new());
        }
        let conn = crate::core::db::db_connect_readonly_bounded(
            &legacy_path.to_string_lossy(),
            std::time::Duration::from_secs(5),
        )?;
        let has_table: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'request_dedupe')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if !has_table {
            return Ok(Vec::new());
        }
        let mut stmt = conn
            .prepare(
                "SELECT request_id, payload_hash, status, COALESCE(commit_marker, ''), COALESCE(result_envelope, ''), created_at
                 FROM request_dedupe WHERE request_id LIKE 'action_%'",
            )
            .map_err(DecapodError::StorageError)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(DecapodError::StorageError)?;

        let mut out = Vec::new();
        for item in rows {
            let (req_id, payload_hash, status, commit_marker, envelope_json, created_at) =
                item.map_err(DecapodError::StorageError)?;
            if let Some((kind, key)) = WitnessKind::from_legacy_request_id(&req_id)
                && kind_filter.is_none_or(|f| f == kind)
            {
                out.push(WitnessRecord {
                    kind,
                    key: key.to_string(),
                    payload_hash,
                    status,
                    commit_marker,
                    envelope_json,
                    created_at,
                });
            }
        }
        Ok(out)
    }

    /// Idempotently lift all security-critical `action_*` rows from a legacy
    /// `decapod.db::request_dedupe` table AND all live `authoring_bindings` rows
    /// into this host-local `witnesses.db` without modifying or deleting the
    /// source SQLite database (`#2770`).
    pub fn migrate_from_legacy_db(
        &self,
        legacy_db_path: &Path,
    ) -> Result<WitnessMigrationReport, DecapodError> {
        let mut report = WitnessMigrationReport::default();
        if !legacy_db_path.exists() {
            return Ok(report);
        }
        let legacy_conn = crate::core::db::db_connect_readonly_bounded(
            &legacy_db_path.to_string_lossy(),
            std::time::Duration::from_secs(30),
        )?;
        const PAGE_SIZE: i64 = 512;
        let dest_conn = self.connect_write()?;

        let has_dedupe_table: bool = legacy_conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'request_dedupe')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);

        if has_dedupe_table {
            // `request_dedupe` is `WITHOUT ROWID` with `PRIMARY KEY (request_id)`;
            // keyset-paginate on `request_id` directly so it runs in O(N) over the
            // primary B-tree index without exceeding Dactyl's `max_rows` query budget.
            let mut last_request_id = String::new();
            loop {
                let mut stmt = legacy_conn
                    .prepare(
                        "SELECT request_id, payload_hash, status, COALESCE(commit_marker, ''), COALESCE(result_envelope, ''), created_at
                         FROM request_dedupe
                         WHERE request_id LIKE 'action_%' AND request_id > ?1
                         ORDER BY request_id ASC
                         LIMIT ?2",
                    )
                    .map_err(DecapodError::StorageError)?;
                let rows = stmt
                    .query_map(params![&last_request_id, PAGE_SIZE], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                        ))
                    })
                    .map_err(DecapodError::StorageError)?;

                let mut page = Vec::new();
                for item in rows {
                    page.push(item.map_err(DecapodError::StorageError)?);
                }
                if page.is_empty() {
                    break;
                }
                let page_len = page.len() as i64;
                if let Some(last) = page.last() {
                    last_request_id = last.0.clone();
                }

                dest_conn
                    .execute_batch("BEGIN IMMEDIATE")
                    .map_err(DecapodError::StorageError)?;
                let tx_res = (|| -> Result<(), DecapodError> {
                    for (req_id, payload_hash, status, commit_marker, envelope_json, created_at) in
                        page
                    {
                        report.legacy_rows_scanned += 1;
                        let Some((kind, key)) = WitnessKind::from_legacy_request_id(&req_id) else {
                            continue;
                        };
                        *report
                            .counts_by_kind
                            .entry(kind.as_str().to_string())
                            .or_insert(0) += 1;
                        let exists_direct: bool = dest_conn
                            .query_row(
                                "SELECT 1 FROM action_witnesses WHERE kind = ?1 AND key = ?2 LIMIT 1",
                                params![kind.as_str(), key],
                                |_| Ok(()),
                            )
                            .optional()
                            .map_err(DecapodError::StorageError)?
                            .is_some();
                        if exists_direct {
                            report.already_present += 1;
                        } else {
                            dest_conn
                                .execute(
                                    "INSERT INTO action_witnesses(kind, key, payload_hash, status, commit_marker, envelope_json, created_at)
                                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                                    params![
                                        kind.as_str(),
                                        key,
                                        payload_hash,
                                        status,
                                        commit_marker,
                                        envelope_json,
                                        created_at
                                    ],
                                )
                                .map_err(DecapodError::StorageError)?;
                            report.migrated_new += 1;
                        }
                    }
                    Ok(())
                })();
                match tx_res {
                    Ok(()) => {
                        dest_conn
                            .execute_batch("COMMIT")
                            .map_err(DecapodError::StorageError)?;
                    }
                    Err(e) => {
                        let _ = dest_conn.execute_batch("ROLLBACK");
                        return Err(e);
                    }
                }
                if page_len < PAGE_SIZE {
                    break;
                }
            }
        }

        // Lift legacy SQLite `authoring_bindings` into `WitnessKind::AuthoringBinding` (#2770).
        let has_authoring_bindings: bool = legacy_conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'authoring_bindings')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);

        if has_authoring_bindings {
            use sha2::{Digest, Sha256};
            let cols = legacy_conn
                .columns("authoring_bindings")
                .unwrap_or_default();
            let has_ownership_kind = cols.iter().any(|c| c == "ownership_kind");
            let has_external_ref = cols.iter().any(|c| c == "external_ref");
            let ownership_expr = if has_ownership_kind {
                "COALESCE(ownership_kind, 'decapod_managed')"
            } else {
                "'decapod_managed'"
            };
            let external_ref_expr = if has_external_ref {
                "external_ref"
            } else {
                "NULL"
            };
            let sql = format!(
                "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id,
                        {ownership_expr}, {external_ref_expr}
                 FROM authoring_bindings
                 WHERE worktree_id > ?1
                 ORDER BY worktree_id ASC
                 LIMIT ?2"
            );
            let mut last_wt_id = String::new();
            let now = crate::core::time::now_epoch_z();
            loop {
                let mut stmt = legacy_conn
                    .prepare(&sql)
                    .map_err(DecapodError::StorageError)?;
                let rows = stmt
                    .query_map(params![&last_wt_id, PAGE_SIZE], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, Option<String>>(7)?,
                        ))
                    })
                    .map_err(DecapodError::StorageError)?;

                let mut page = Vec::new();
                for item in rows {
                    page.push(item.map_err(DecapodError::StorageError)?);
                }
                if page.is_empty() {
                    break;
                }
                let page_len = page.len() as i64;
                if let Some(last) = page.last() {
                    last_wt_id = last.0.clone();
                }

                dest_conn
                    .execute_batch("BEGIN IMMEDIATE")
                    .map_err(DecapodError::StorageError)?;
                let tx_res = (|| -> Result<(), DecapodError> {
                    for (
                        worktree_id,
                        task_id,
                        agent_id,
                        lease_generation,
                        branch,
                        repository_id,
                        ownership_kind,
                        external_ref,
                    ) in page
                    {
                        report.legacy_rows_scanned += 1;
                        *report
                            .counts_by_kind
                            .entry(WitnessKind::AuthoringBinding.as_str().to_string())
                            .or_insert(0) += 1;
                        let exists_direct: bool = dest_conn
                            .query_row(
                                "SELECT 1 FROM action_witnesses WHERE kind = ?1 AND key = ?2 LIMIT 1",
                                params![WitnessKind::AuthoringBinding.as_str(), &worktree_id],
                                |_| Ok(()),
                            )
                            .optional()
                            .map_err(DecapodError::StorageError)?
                            .is_some();
                        if exists_direct {
                            report.already_present += 1;
                        } else {
                            let mut obj = serde_json::json!({
                                "worktree_id": worktree_id,
                                "task_id": task_id,
                                "agent_id": agent_id,
                                "lease_generation": lease_generation,
                                "branch": branch,
                                "repository_id": repository_id,
                                "ownership_kind": ownership_kind,
                            });
                            if let Some(ext) = external_ref {
                                obj["external_ref"] = serde_json::Value::String(ext);
                            }
                            let envelope_json = serde_json::to_string(&obj)
                                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                            let payload_hash =
                                format!("sha256:{:x}", Sha256::digest(envelope_json.as_bytes()));
                            let commit_marker = format!("gen:{lease_generation}");
                            dest_conn
                                .execute(
                                    "INSERT INTO action_witnesses(kind, key, payload_hash, status, commit_marker, envelope_json, created_at)
                                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                                    params![
                                        WitnessKind::AuthoringBinding.as_str(),
                                        worktree_id,
                                        payload_hash,
                                        "active",
                                        commit_marker,
                                        envelope_json,
                                        &now
                                    ],
                                )
                                .map_err(DecapodError::StorageError)?;
                            report.migrated_new += 1;
                        }
                    }
                    Ok(())
                })();
                match tx_res {
                    Ok(()) => {
                        dest_conn
                            .execute_batch("COMMIT")
                            .map_err(DecapodError::StorageError)?;
                    }
                    Err(e) => {
                        let _ = dest_conn.execute_batch("ROLLBACK");
                        return Err(e);
                    }
                }
                if page_len < PAGE_SIZE {
                    break;
                }
            }
        }
        Ok(report)
    }
    /// Atomically insert `record` directly into `action_witnesses` checking ONLY
    /// `action_witnesses` (used when lifting legacy rows out of `request_dedupe` so
    /// the legacy read fallback does not falsely treat an unmigrated row as already lifted).
    #[allow(dead_code)]
    fn put_if_absent_direct(&self, record: &WitnessRecord) -> Result<bool, DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = (|| -> Result<bool, DecapodError> {
            let exists_direct: bool = conn
                .query_row(
                    "SELECT 1 FROM action_witnesses WHERE kind = ?1 AND key = ?2 LIMIT 1",
                    params![record.kind.as_str(), &record.key],
                    |_| Ok(()),
                )
                .optional()
                .map_err(DecapodError::StorageError)?
                .is_some();
            if exists_direct {
                return Ok(false);
            }
            let changed = conn
                .execute(
                    "INSERT OR IGNORE INTO action_witnesses
                     (kind, key, payload_hash, status, commit_marker, envelope_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        record.kind.as_str(),
                        &record.key,
                        &record.payload_hash,
                        &record.status,
                        &record.commit_marker,
                        &record.envelope_json,
                        &record.created_at
                    ],
                )
                .map_err(DecapodError::StorageError)?;
            Ok(changed > 0)
        })();
        match res {
            Ok(inserted) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(inserted)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }
}

impl WitnessStore for HostWitnessStore {
    fn get(&self, kind: WitnessKind, key: &str) -> Result<Option<WitnessRecord>, DecapodError> {
        let conn = self.connect_read()?;
        let direct = conn
            .query_row(
                "SELECT payload_hash, status, commit_marker, envelope_json, created_at
                 FROM action_witnesses WHERE kind = ?1 AND key = ?2 LIMIT 1",
                params![kind.as_str(), key],
                |r| {
                    Ok(WitnessRecord {
                        kind,
                        key: key.to_string(),
                        payload_hash: r.get(0)?,
                        status: r.get(1)?,
                        commit_marker: r.get(2)?,
                        envelope_json: r.get(3)?,
                        created_at: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(DecapodError::StorageError)?;
        if direct.is_some() {
            return Ok(direct);
        }
        self.read_legacy_fallback(kind, key)
    }

    fn put_if_absent(&self, record: &WitnessRecord) -> Result<bool, DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = (|| -> Result<bool, DecapodError> {
            let exists_direct: bool = conn
                .query_row(
                    "SELECT 1 FROM action_witnesses WHERE kind = ?1 AND key = ?2 LIMIT 1",
                    params![record.kind.as_str(), &record.key],
                    |_| Ok(()),
                )
                .optional()
                .map_err(DecapodError::StorageError)?
                .is_some();
            if exists_direct {
                return Ok(false);
            }
            if self
                .read_legacy_fallback(record.kind, &record.key)?
                .is_some()
            {
                return Ok(false);
            }
            let changed = conn
                .execute(
                    "INSERT OR IGNORE INTO action_witnesses
                     (kind, key, payload_hash, status, commit_marker, envelope_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        record.kind.as_str(),
                        &record.key,
                        &record.payload_hash,
                        &record.status,
                        &record.commit_marker,
                        &record.envelope_json,
                        &record.created_at
                    ],
                )
                .map_err(DecapodError::StorageError)?;
            Ok(changed > 0)
        })();
        match res {
            Ok(inserted) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(inserted)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    fn upsert(&self, record: &WitnessRecord) -> Result<(), DecapodError> {
        let conn = self.connect_write()?;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(DecapodError::StorageError)?;
        let res = conn
            .execute(
                "INSERT OR REPLACE INTO action_witnesses
                 (kind, key, payload_hash, status, commit_marker, envelope_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record.kind.as_str(),
                    &record.key,
                    &record.payload_hash,
                    &record.status,
                    &record.commit_marker,
                    &record.envelope_json,
                    &record.created_at
                ],
            )
            .map_err(DecapodError::StorageError);
        match res {
            Ok(_) => {
                conn.execute_batch("COMMIT")
                    .map_err(DecapodError::StorageError)?;
                Ok(())
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    fn list(&self, kind: Option<WitnessKind>) -> Result<Vec<WitnessRecord>, DecapodError> {
        let conn = self.connect_read()?;
        let mut by_id: BTreeMap<(WitnessKind, String), WitnessRecord> = BTreeMap::new();

        // Seed from legacy fallback first so dedicated Plane 4 records take precedence.
        for legacy in self.list_legacy_fallback(kind)? {
            by_id.insert((legacy.kind, legacy.key.clone()), legacy);
        }

        let mut stmt = match kind {
            Some(_) => conn.prepare(
                "SELECT kind, key, payload_hash, status, commit_marker, envelope_json, created_at
                 FROM action_witnesses WHERE kind = ?1",
            ),
            None => conn.prepare(
                "SELECT kind, key, payload_hash, status, commit_marker, envelope_json, created_at
                 FROM action_witnesses",
            ),
        }
        .map_err(DecapodError::StorageError)?;

        let mut push_row = |r: &crate::core::db::Row<'_>| -> Result<(), DecapodError> {
            let kind_str: String = r.get(0).map_err(DecapodError::StorageError)?;
            let Some(parsed_kind) = WitnessKind::parse(&kind_str) else {
                return Ok(());
            };
            let rec = WitnessRecord {
                kind: parsed_kind,
                key: r.get(1).map_err(DecapodError::StorageError)?,
                payload_hash: r.get(2).map_err(DecapodError::StorageError)?,
                status: r.get(3).map_err(DecapodError::StorageError)?,
                commit_marker: r.get(4).map_err(DecapodError::StorageError)?,
                envelope_json: r.get(5).map_err(DecapodError::StorageError)?,
                created_at: r.get(6).map_err(DecapodError::StorageError)?,
            };
            by_id.insert((rec.kind, rec.key.clone()), rec);
            Ok(())
        };

        if let Some(k) = kind {
            let mut rows = stmt
                .query([k.as_str()])
                .map_err(DecapodError::StorageError)?;
            while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
                push_row(&row)?;
            }
        } else {
            let mut rows = stmt.query([]).map_err(DecapodError::StorageError)?;
            while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
                push_row(&row)?;
            }
        }

        Ok(by_id.into_values().collect())
    }
}

/// Ensure the `action_witnesses` table exists on a caller-supplied SQLite connection
/// when composing inside an existing `DbBroker::with_transaction` boundary.
pub fn ensure_witness_table_on_conn(conn: &Connection) -> Result<(), DecapodError> {
    conn.execute_batch(ACTION_WITNESSES_SCHEMA)
        .map_err(DecapodError::StorageError)
}
