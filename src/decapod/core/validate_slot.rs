//! Daemonless OS-kernel `flock`-based host validation slot coordination (#2846).
//!
//! Strictly preserves `INV-DAEMONLESS` (zero background daemons) and
//! `INV-BOUNDED-VALIDATE` (waiting is always bounded by the validation timeout).
//! Because slots are backed by OS kernel `flock` locks via `fs2`, abrupt process
//! termination (`SIGKILL`, crash, panic) automatically releases the slot with
//! zero orphan lock state.

use crate::core::error::DecapodError;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Count of active validation slot guards held by the current process so nested
/// preflight helpers do not re-acquire and self-deadlock when `max_local_slots == 1`.
static ACTIVE_PROCESS_SLOT_GUARDS: AtomicUsize = AtomicUsize::new(0);

/// Returns `true` when the current process already holds at least one validation slot guard.
pub fn current_process_holds_slot() -> bool {
    ACTIVE_PROCESS_SLOT_GUARDS.load(Ordering::SeqCst) > 0
}

/// Count live validation slots currently held by other processes on this host.
pub fn active_other_slot_count(slot_dir: &Path) -> usize {
    let current_pid = std::process::id();
    list_active_slots(slot_dir)
        .into_iter()
        .filter(|m| m.pid != current_pid)
        .count()
}

/// Override environment variable for the slot lockfile directory (primarily for deterministic tests).
pub const VALIDATE_SLOT_DIR_ENV: &str = "DECAPOD_VALIDATE_SLOT_DIR";

/// Environment variable that opts into `--wait-for-slot` and sets the host-local slot cap.
pub const VALIDATE_MAX_LOCAL_SLOTS_ENV: &str = "DECAPOD_VALIDATE_MAX_LOCAL_SLOTS";

/// Upper bound for non-blocking observational slot registration when `--wait-for-slot` is off.
const MAX_OBSERVATIONAL_SLOTS: usize = 64;

/// JSON metadata written into each held `slot-<idx>.lock` file for observability.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidateSlotMetadata {
    pub slot_index: usize,
    pub pid: u32,
    pub repo_root: String,
    pub branch: String,
    pub started_at_utc: String,
}

/// Configuration for acquiring or observing a host-local validation slot.
#[derive(Debug, Clone)]
pub struct ValidateSlotConfig {
    pub slot_dir: PathBuf,
    pub max_local_slots: usize,
    pub wait_for_slot: bool,
    pub timeout: Duration,
    pub poll_interval: Duration,
    pub status_interval: Duration,
    pub repo_root: String,
    pub branch: String,
}

impl ValidateSlotConfig {
    pub fn for_run(
        repo_root: &Path,
        branch: String,
        wait_for_slot: bool,
        max_local_slots: usize,
        timeout: Duration,
    ) -> Self {
        Self {
            slot_dir: default_slot_dir(),
            max_local_slots,
            wait_for_slot,
            timeout,
            poll_interval: Duration::from_millis(100),
            status_interval: Duration::from_secs(10),
            repo_root: repo_root.to_string_lossy().to_string(),
            branch,
        }
    }
}

/// RAII guard holding an exclusive OS kernel `flock` on `slot-<idx>.lock`.
/// Automatically clears metadata and releases the lock on `Drop` (and the OS
/// kernel releases it immediately on `SIGKILL`).
#[derive(Debug)]
pub struct ValidateSlotGuard {
    file: File,
    pub path: PathBuf,
    pub metadata: ValidateSlotMetadata,
}

impl Drop for ValidateSlotGuard {
    fn drop(&mut self) {
        let _ = self.file.set_len(0);
        let _ = self.file.flush();
        let _ = FileExt::unlock(&self.file);
        ACTIVE_PROCESS_SLOT_GUARDS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Explicitly release a host-local compute validation slot guard before entering
/// a remote provider (GitHub Actions / Buildkite) polling wait (#2948).
///
/// Returns `true` when an active guard was released and `false` when no slot
/// guard was held. Dropping the guard immediately clears lock metadata, releases
/// the OS kernel `flock`, and decrements the in-process guard counter so
/// unrelated local validations are neither starved under `--wait-for-slot` nor
/// misled by false ambient-load signals while this process idles on HTTPS polls.
pub fn release_before_remote_wait(guard: Option<ValidateSlotGuard>) -> bool {
    match guard {
        Some(active) => {
            drop(active);
            true
        }
        None => false,
    }
}

/// Resolve the per-user lockfile directory (`DECAPOD_VALIDATE_SLOT_DIR` or
/// `$TMPDIR/decapod-validate-slots`).
pub fn default_slot_dir() -> PathBuf {
    if let Ok(raw) = std::env::var(VALIDATE_SLOT_DIR_ENV) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    std::env::temp_dir().join("decapod-validate-slots")
}

/// Parse `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS` if present. Rejects `0` or invalid integers.
pub fn parse_max_local_slots_env() -> Result<Option<usize>, DecapodError> {
    let Ok(raw) = std::env::var(VALIDATE_MAX_LOCAL_SLOTS_ENV) else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = trimmed.parse::<usize>().map_err(|_| {
        DecapodError::ValidationError(format!(
            "INVALID_VALIDATE_SLOT_CONFIG: {VALIDATE_MAX_LOCAL_SLOTS_ENV}='{trimmed}' must be a positive integer >= 1"
        ))
    })?;
    if parsed == 0 {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_VALIDATE_SLOT_CONFIG: {VALIDATE_MAX_LOCAL_SLOTS_ENV} must be >= 1"
        )));
    }
    Ok(Some(parsed))
}

/// Resolve effective `(wait_for_slot, max_local_slots)` from CLI flags and env var.
pub fn resolve_slot_policy(
    cli_wait_for_slot: bool,
    cli_max_local_slots: Option<usize>,
) -> Result<(bool, usize), DecapodError> {
    if let Some(0) = cli_max_local_slots {
        return Err(DecapodError::ValidationError(
            "INVALID_VALIDATE_SLOT_CONFIG: --max-local-slots must be >= 1".to_string(),
        ));
    }
    let env_max = parse_max_local_slots_env()?;
    let wait_for_slot = cli_wait_for_slot || env_max.is_some();
    let max_local_slots = cli_max_local_slots.or(env_max).unwrap_or(1);
    Ok((wait_for_slot, max_local_slots))
}

/// List all currently held (actively `flock`-ed) validation slots in `slot_dir`.
/// Unlocked or stale lockfiles are ignored without modifying them.
pub fn list_active_slots(slot_dir: &Path) -> Vec<ValidateSlotMetadata> {
    let Ok(entries) = std::fs::read_dir(slot_dir) else {
        return vec![];
    };
    let mut active = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(idx) = parse_slot_index(name) else {
            continue;
        };
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        // Probe lock state non-blockingly: if we CAN acquire the lock, the file
        // is stale/unlocked; immediately release and skip it.
        if file.try_lock_exclusive().is_ok() {
            let _ = FileExt::unlock(&file);
            continue;
        }
        // Contended => a live process holds the OS kernel flock!
        let mut contents = String::new();
        let _ = file.seek(SeekFrom::Start(0));
        let _ = file.read_to_string(&mut contents);
        if let Ok(meta) = serde_json::from_str::<ValidateSlotMetadata>(contents.trim()) {
            active.push(meta);
        } else {
            active.push(ValidateSlotMetadata {
                slot_index: idx,
                pid: 0,
                repo_root: "<initializing>".to_string(),
                branch: "<unknown>".to_string(),
                started_at_utc: String::new(),
            });
        }
    }
    active.sort_by_key(|m| m.slot_index);
    active
}

/// Enter host-local validation slot coordination.
///
/// - When `config.wait_for_slot` is `true`, blocks cleanly (bounded by
///   `config.timeout`) until one of `0..config.max_local_slots` is acquired,
///   printing periodic status notices to `stderr`.
/// - When `config.wait_for_slot` is `false`, never blocks: if other active local
///   validation slots are detected, emits a concise non-blocking diagnostic
///   notice to `stderr` (never touching `stdout`), and registers an
///   observational lock if a free slot is available.
pub fn enter_validation_slot(
    config: &ValidateSlotConfig,
) -> Result<Option<ValidateSlotGuard>, DecapodError> {
    if config.wait_for_slot {
        let guard = acquire_slot_blocking(config)?;
        return Ok(Some(guard));
    }

    // Non-blocking diagnostic mode: detect any active concurrent local validations.
    let current_pid = std::process::id();
    let others: Vec<ValidateSlotMetadata> = list_active_slots(&config.slot_dir)
        .into_iter()
        .filter(|m| m.pid != current_pid)
        .collect();
    if !others.is_empty() {
        eprintln!(
            "decapod validate: notice: {} other local validation(s) active on this host ({}); pass --wait-for-slot (or set {VALIDATE_MAX_LOCAL_SLOTS_ENV}=1) to serialize.",
            others.len(),
            format_active_holders(&others)
        );
    }

    // Best-effort non-blocking observational slot registration so concurrent
    // invocations can observe this validation run.
    let _ = ensure_slot_dir(&config.slot_dir);
    for idx in 0..MAX_OBSERVATIONAL_SLOTS {
        if let Ok(Some(guard)) = try_acquire_slot_index(config, idx) {
            return Ok(Some(guard));
        }
    }
    Ok(None)
}

/// Acquire one of `0..config.max_local_slots`, blocking up to `config.timeout`.
pub fn acquire_slot_blocking(
    config: &ValidateSlotConfig,
) -> Result<ValidateSlotGuard, DecapodError> {
    if config.max_local_slots == 0 {
        return Err(DecapodError::ValidationError(
            "INVALID_VALIDATE_SLOT_CONFIG: max_local_slots must be >= 1".to_string(),
        ));
    }
    ensure_slot_dir(&config.slot_dir)?;

    let start = Instant::now();
    let deadline = start + config.timeout;
    let mut last_status_emitted: Option<Instant> = None;

    loop {
        for idx in 0..config.max_local_slots {
            if let Some(guard) = try_acquire_slot_index(config, idx)? {
                if last_status_emitted.is_some() {
                    eprintln!(
                        "decapod validate: acquired local validation slot {}/{} after {}ms.",
                        idx + 1,
                        config.max_local_slots,
                        start.elapsed().as_millis()
                    );
                }
                return Ok(guard);
            }
        }

        let now = Instant::now();
        if now >= deadline {
            let active = list_active_slots(&config.slot_dir);
            return Err(DecapodError::ValidationError(format!(
                "VALIDATE_SLOT_TIMEOUT: timed out after {}s waiting for a local validation slot (max_local_slots={}); active holders: {}",
                config.timeout.as_secs(),
                config.max_local_slots,
                format_active_holders(&active)
            )));
        }

        let should_emit = last_status_emitted
            .is_none_or(|prev| now.duration_since(prev) >= config.status_interval);
        if should_emit {
            let active = list_active_slots(&config.slot_dir);
            let elapsed_s = start.elapsed().as_secs();
            let remaining_s = deadline.saturating_duration_since(now).as_secs();
            eprintln!(
                "decapod validate: waiting for local validation slot (max_local_slots={}, elapsed={}s, remaining={}s; active: {})...",
                config.max_local_slots,
                elapsed_s,
                remaining_s,
                format_active_holders(&active)
            );
            last_status_emitted = Some(now);
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            continue;
        }
        std::thread::sleep(config.poll_interval.min(remaining));
    }
}

fn try_acquire_slot_index(
    config: &ValidateSlotConfig,
    idx: usize,
) -> Result<Option<ValidateSlotGuard>, DecapodError> {
    let path = config.slot_dir.join(format!("slot-{idx}.lock"));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(DecapodError::IoError)?;

    match file.try_lock_exclusive() {
        Ok(()) => {
            let metadata = ValidateSlotMetadata {
                slot_index: idx,
                pid: std::process::id(),
                repo_root: config.repo_root.clone(),
                branch: config.branch.clone(),
                started_at_utc: crate::core::time::now_rfc3339(),
            };
            let json = serde_json::to_string(&metadata).unwrap_or_default();
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.write_all(json.as_bytes());
            let _ = file.flush();
            ACTIVE_PROCESS_SLOT_GUARDS.fetch_add(1, Ordering::SeqCst);
            Ok(Some(ValidateSlotGuard {
                file,
                path,
                metadata,
            }))
        }
        Err(err) if is_lock_contention(&err) => Ok(None),
        Err(err) => Err(DecapodError::IoError(err)),
    }
}

fn ensure_slot_dir(slot_dir: &Path) -> Result<(), DecapodError> {
    std::fs::create_dir_all(slot_dir).map_err(DecapodError::IoError)
}

fn parse_slot_index(file_name: &str) -> Option<usize> {
    let rest = file_name.strip_prefix("slot-")?;
    let num = rest.strip_suffix(".lock")?;
    num.parse::<usize>().ok()
}

fn is_lock_contention(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::WouldBlock {
        return true;
    }
    #[cfg(unix)]
    {
        let code = err.raw_os_error();
        code == Some(libc::EWOULDBLOCK) || code == Some(libc::EAGAIN)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn format_active_holders(holders: &[ValidateSlotMetadata]) -> String {
    if holders.is_empty() {
        return "none".to_string();
    }
    holders
        .iter()
        .map(|h| {
            format!(
                "slot={} pid={} repo={} branch={}",
                h.slot_index, h.pid, h.repo_root, h.branch
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn test_config(slot_dir: &Path, max_local_slots: usize, branch: &str) -> ValidateSlotConfig {
        ValidateSlotConfig {
            slot_dir: slot_dir.to_path_buf(),
            max_local_slots,
            wait_for_slot: true,
            timeout: Duration::from_secs(5),
            poll_interval: Duration::from_millis(15),
            status_interval: Duration::from_secs(1),
            repo_root: "/tmp/test-repo".to_string(),
            branch: branch.to_string(),
        }
    }

    #[test]
    fn max_slots_1_serializes_concurrent_acquisitions_with_zero_orphans() {
        let temp = tempfile::tempdir().unwrap();
        let slot_dir = temp.path().join("slots");

        let cfg1 = test_config(&slot_dir, 1, "agent/one");
        let cfg2 = test_config(&slot_dir, 1, "agent/two");

        let guard1 = acquire_slot_blocking(&cfg1).unwrap();
        assert_eq!(guard1.metadata.slot_index, 0);

        let acquired_ts = Arc::new(std::sync::Mutex::new(None::<Instant>));
        let acquired_ts_bg = Arc::clone(&acquired_ts);
        let ready = Arc::new(Barrier::new(2));
        let ready_bg = Arc::clone(&ready);

        let handle = std::thread::spawn(move || {
            ready_bg.wait();
            let guard2 = acquire_slot_blocking(&cfg2).unwrap();
            *acquired_ts_bg.lock().unwrap() = Some(Instant::now());
            assert_eq!(guard2.metadata.slot_index, 0);
            assert_eq!(guard2.metadata.branch, "agent/two");
            drop(guard2);
        });

        ready.wait();
        std::thread::sleep(Duration::from_millis(120));
        let release_ts = Instant::now();
        drop(guard1);

        handle.join().unwrap();
        let second_acquired = acquired_ts.lock().unwrap().expect("second must acquire");
        assert!(
            second_acquired >= release_ts,
            "second acquisition must wait until first slot drops"
        );
        // Zero orphan lock state after both guards drop.
        assert!(
            list_active_slots(&slot_dir).is_empty(),
            "no active slots should remain after all guards drop"
        );
    }

    #[test]
    fn max_slots_2_admits_two_concurrent_holders_and_blocks_third() {
        let temp = tempfile::tempdir().unwrap();
        let slot_dir = temp.path().join("slots");

        let cfg1 = test_config(&slot_dir, 2, "agent/a");
        let cfg2 = test_config(&slot_dir, 2, "agent/b");
        let cfg3 = test_config(&slot_dir, 2, "agent/c");

        let guard1 = acquire_slot_blocking(&cfg1).unwrap();
        let guard2 = acquire_slot_blocking(&cfg2).unwrap();
        assert_ne!(guard1.metadata.slot_index, guard2.metadata.slot_index);

        let active = list_active_slots(&slot_dir);
        assert_eq!(active.len(), 2);

        let third_acquired = Arc::new(std::sync::Mutex::new(None::<Instant>));
        let third_acquired_bg = Arc::clone(&third_acquired);
        let ready = Arc::new(Barrier::new(2));
        let ready_bg = Arc::clone(&ready);

        let handle = std::thread::spawn(move || {
            ready_bg.wait();
            let guard3 = acquire_slot_blocking(&cfg3).unwrap();
            *third_acquired_bg.lock().unwrap() = Some(Instant::now());
            drop(guard3);
        });

        ready.wait();
        std::thread::sleep(Duration::from_millis(120));
        let release_ts = Instant::now();
        drop(guard1);

        handle.join().unwrap();
        let third_ts = third_acquired.lock().unwrap().expect("third must acquire");
        assert!(
            third_ts >= release_ts,
            "third holder must block until one of the two slots drops"
        );

        drop(guard2);
        assert!(list_active_slots(&slot_dir).is_empty());
    }

    #[test]
    fn list_active_slots_reports_live_metadata_and_ignores_stale_unlocked_files() {
        let temp = tempfile::tempdir().unwrap();
        let slot_dir = temp.path().join("slots");
        std::fs::create_dir_all(&slot_dir).unwrap();

        // Create a stale, unlocked lockfile simulating a dead/crashed process.
        let stale_meta = ValidateSlotMetadata {
            slot_index: 5,
            pid: 999_999,
            repo_root: "/tmp/stale-repo".to_string(),
            branch: "stale-branch".to_string(),
            started_at_utc: "2020-01-01T00:00:00Z".to_string(),
        };
        std::fs::write(
            slot_dir.join("slot-5.lock"),
            serde_json::to_string(&stale_meta).unwrap(),
        )
        .unwrap();

        // Stale unlocked file must be ignored.
        assert!(list_active_slots(&slot_dir).is_empty());

        // Acquire a live slot and verify its metadata is reported while stale is still ignored.
        let cfg = test_config(&slot_dir, 2, "agent/live");
        let guard = acquire_slot_blocking(&cfg).unwrap();

        let active = list_active_slots(&slot_dir);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].slot_index, 0);
        assert_eq!(active[0].pid, std::process::id());
        assert_eq!(active[0].repo_root, "/tmp/test-repo");
        assert_eq!(active[0].branch, "agent/live");

        drop(guard);
        assert!(list_active_slots(&slot_dir).is_empty());
    }

    #[test]
    fn timeout_returns_bounded_error_and_zero_slots_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let slot_dir = temp.path().join("slots");

        let zero_cfg = test_config(&slot_dir, 0, "agent/zero");
        let err = acquire_slot_blocking(&zero_cfg).unwrap_err().to_string();
        assert!(err.contains("INVALID_VALIDATE_SLOT_CONFIG"), "{err}");

        let holder_cfg = test_config(&slot_dir, 1, "agent/holder");
        let _guard = acquire_slot_blocking(&holder_cfg).unwrap();

        let mut waiter_cfg = test_config(&slot_dir, 1, "agent/waiter");
        waiter_cfg.timeout = Duration::from_millis(80);
        let timeout_err = acquire_slot_blocking(&waiter_cfg).unwrap_err().to_string();
        assert!(
            timeout_err.contains("VALIDATE_SLOT_TIMEOUT"),
            "{timeout_err}"
        );
    }

    #[test]
    fn release_before_remote_wait_unlocks_slot_immediately_for_second_validator_2948() {
        let temp = tempfile::tempdir().unwrap();
        let slot_dir = temp.path().join("slots");

        // Local preflight phase acquires slot 0 under max_local_slots=1.
        let remote_preflight_cfg = test_config(&slot_dir, 1, "agent/remote-ci-branch");
        let guard = enter_validation_slot(&remote_preflight_cfg)
            .unwrap()
            .expect("slot 0 acquired for local preflight");
        assert!(current_process_holds_slot());
        assert_eq!(list_active_slots(&slot_dir).len(), 1);

        // Before release, a second local validation cannot acquire slot 0.
        let mut blocked_cfg = test_config(&slot_dir, 1, "agent/second-local-repo");
        blocked_cfg.timeout = Duration::from_millis(60);
        let err = acquire_slot_blocking(&blocked_cfg).unwrap_err().to_string();
        assert!(err.contains("VALIDATE_SLOT_TIMEOUT"), "{err}");

        // Transitioning into remote CI polling drops the local compute slot.
        assert!(release_before_remote_wait(Some(guard)));
        assert!(!release_before_remote_wait(None));
        assert!(list_active_slots(&slot_dir).is_empty());

        // Second local validation now acquires slot 0 immediately.
        let started = Instant::now();
        let second_cfg = test_config(&slot_dir, 1, "agent/second-local-repo");
        let second_guard = acquire_slot_blocking(&second_cfg)
            .expect("second local validation must acquire slot 0 once remote polling starts");
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "expected immediate acquisition, took {:?}",
            started.elapsed()
        );
        assert_eq!(second_guard.metadata.slot_index, 0);
        drop(second_guard);
        assert!(list_active_slots(&slot_dir).is_empty());
    }
}
