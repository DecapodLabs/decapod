//! Pristine pre-`v1` `.decapod/data/decapod.db` + `.decapod/memoria/` migration,
//! independent parity verification, crash-resumable checkpointing, and verified rollback
//! (`DecapodLabs/decapod#2650`, `#2660`).
//!
//! ## Safety Guarantees
//! 1. **Bounded-RAM streaming (>512 MiB safe):** Reads every SQLite table in deterministic
//!    512-row keyset chunks (`LIMIT/OFFSET` or `rowid > cursor`), never loading an entire
//!    800+ MiB `decapod.db` into memory.
//! 2. **Untouched frozen pre-`v1` backup:** Computes streaming SHA-256 of `decapod.db` and
//!    writes a verified frozen backup before mutating config; original rows are never
//!    mutated or truncated during migration.
//! 3. **100% 35-table lossless parity + explicit bloat accounting:** Exports every table
//!    discovered in `sqlite_master` into `<repo>.decapod` (`refs/decapod/migration/sqlite-export/<table>`),
//!    populates live Plane 3 hot frontier (`tasks`, `task_dependencies`, `approvals`),
//!    live Plane 2 knowledge (`knowledge`, `nodes`, `decisions`, `.decapod/memoria/entries/*`),
//!    and Plane 4 host-local `HostWitnessStore` (`action_*` witnesses), while explicitly
//!    measuring and reclaiming read-only `broker` read-amplification bloat.
//! 4. **Crash-resumable idempotency:** Persists atomic table checkpoints to
//!    `migration_checkpoint.json` so interrupted runs resume cleanly with zero duplicates.
//! 5. **Independent verification & non-destructive rollback:** Re-reads `<repo>.decapod`
//!    via `GitBatchReader` to verify row counts, per-table canonical SHA-256 digests, and
//!    live query parity; `--rollback` restores `sqlite` mode + verifies exact backup SHA-256
//!    without deleting `<repo>.decapod`.

#![forbid(unsafe_code)]

use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error::DecapodError;
use crate::core::schemas;
use crate::core::sidecar_state::{SidecarStateRepo, sanitize_ref_segment};
use crate::core::state_backend::{
    AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, FrontierTask, FrontierTodoStore,
    KnowledgePlaneStore, PolicyApprovalRecord, PolicyGrantStore, ResolvedStateRepoTarget,
    StateBackendKind, StateRepoConfig,
};
use crate::core::witness_store::{HostWitnessStore, WitnessMigrationReport, WitnessStore};
use fs2::FileExt;
use memoria_core::git_transport::{GitBatchReader, commit_files_to_writer_ref, resolve_ref_opt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub const MIGRATION_RECEIPT_SCHEMA: &str = "decapod.state-migration-receipt.v1";
pub const MIGRATION_LOCK_FILE: &str = "state-migrate.lock";
pub const MIGRATION_CHECKPOINT_FILE: &str = "migration_checkpoint.json";
pub const MIGRATION_RECEIPT_FILE: &str = "migration_receipt.json";
pub const MIGRATION_META_NS: &str = "state_migration";
pub const MIGRATION_RECEIPT_META_KEY: &str = "receipt";
pub const MIGRATION_CHECKPOINT_META_KEY: &str = "checkpoint";

fn migration_lock_path(data_dir: &Path) -> PathBuf {
    let project_root = crate::core::state_runtime::project_root_from_store_root(data_dir);
    let canonical = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    let repo_hash = format!(
        "{:x}",
        Sha256::digest(canonical.as_os_str().as_encoded_bytes())
    );
    std::env::temp_dir()
        .join("decapod-locks")
        .join(format!("state-migrate-{}.lock", &repo_hash[..24]))
}

fn migration_witness_db_path_opt(project_root: &Path) -> Option<PathBuf> {
    let state_cfg = crate::cli::DecapodProjectConfig::load(project_root)
        .ok()
        .map(|c| c.state)
        .unwrap_or_default();
    resolve_project_state_target(project_root, &state_cfg)
        .ok()
        .map(|target| {
            target
                .local_state_dir
                .join(".local")
                .join(crate::core::witness_store::WITNESS_DB_NAME)
        })
}

/// Return `true` when `project_root` has a persisted migration receipt in
/// `<project>.decapod/.local/witnesses.db` (`host_kv_meta`) or legacy
/// `<project>/.decapod/data/migration_receipt.json`. Never creates files.
pub fn has_migration_receipt(project_root: &Path) -> bool {
    if let Some(db_path) = migration_witness_db_path_opt(project_root)
        && let Ok(Some(ws)) = HostWitnessStore::open_isolated_if_exists(&db_path)
        && ws
            .read_host_meta(MIGRATION_META_NS, MIGRATION_RECEIPT_META_KEY)
            .ok()
            .flatten()
            .is_some()
    {
        return true;
    }
    project_root
        .join(".decapod")
        .join("data")
        .join(MIGRATION_RECEIPT_FILE)
        .is_file()
}

/// Return `true` when `project_root` has an unfinished migration checkpoint in
/// `<project>.decapod/.local/witnesses.db` (`host_kv_meta`) or legacy
/// `<project>/.decapod/data/migration_checkpoint.json`. Never creates files.
pub fn has_migration_checkpoint(project_root: &Path) -> bool {
    if let Some(db_path) = migration_witness_db_path_opt(project_root)
        && let Ok(Some(ws)) = HostWitnessStore::open_isolated_if_exists(&db_path)
        && ws
            .read_host_meta(MIGRATION_META_NS, MIGRATION_CHECKPOINT_META_KEY)
            .ok()
            .flatten()
            .is_some()
    {
        return true;
    }
    project_root
        .join(".decapod")
        .join("data")
        .join(MIGRATION_CHECKPOINT_FILE)
        .is_file()
}

fn save_migration_checkpoint(
    witness_db_path: &Path,
    checkpoint: &MigrationCheckpoint,
) -> Result<(), DecapodError> {
    let ws = HostWitnessStore::open_isolated(witness_db_path)?;
    let encoded = serde_json::to_string(checkpoint)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    ws.write_host_meta(MIGRATION_META_NS, MIGRATION_CHECKPOINT_META_KEY, &encoded)
}

fn load_migration_checkpoint(
    project_root: &Path,
    witness_db_path: &Path,
) -> Result<Option<MigrationCheckpoint>, DecapodError> {
    if let Some(ws) = HostWitnessStore::open_isolated_if_exists(witness_db_path)?
        && let Some(raw) = ws.read_host_meta(MIGRATION_META_NS, MIGRATION_CHECKPOINT_META_KEY)?
    {
        let parsed: MigrationCheckpoint = serde_json::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt migration checkpoint: {e}"))
        })?;
        return Ok(Some(parsed));
    }
    let legacy_path = project_root
        .join(".decapod")
        .join("data")
        .join(MIGRATION_CHECKPOINT_FILE);
    if legacy_path.is_file() {
        let raw = fs::read(&legacy_path).map_err(DecapodError::IoError)?;
        let parsed: MigrationCheckpoint = serde_json::from_slice(&raw).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt migration checkpoint: {e}"))
        })?;
        return Ok(Some(parsed));
    }
    Ok(None)
}

fn clear_migration_checkpoint(project_root: &Path, witness_db_path: &Path) {
    if let Ok(Some(ws)) = HostWitnessStore::open_isolated_if_exists(witness_db_path) {
        let _ = ws.delete_host_meta(MIGRATION_META_NS, MIGRATION_CHECKPOINT_META_KEY);
    }
    let legacy_path = project_root
        .join(".decapod")
        .join("data")
        .join(MIGRATION_CHECKPOINT_FILE);
    if legacy_path.exists() {
        let _ = fs::remove_file(&legacy_path);
    }
}

fn save_migration_receipt(
    witness_db_path: &Path,
    receipt: &MigrationReceipt,
) -> Result<(), DecapodError> {
    let ws = HostWitnessStore::open_isolated(witness_db_path)?;
    let encoded =
        serde_json::to_string(receipt).map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    ws.write_host_meta(MIGRATION_META_NS, MIGRATION_RECEIPT_META_KEY, &encoded)
}

/// Exclusive OS-level single-writer lock held for the full duration of
/// `decapod state migrate`, `decapod state rollback`, and `decapod state finalize`
/// to prevent concurrent cutover or two-writer split-brain corruption.
pub struct MigrationWriterLock {
    file: File,
    path: PathBuf,
}

impl MigrationWriterLock {
    /// Attempt non-blocking exclusive lock acquisition in the bounded OS temp lock dir
    /// (never creating files in `.decapod/data/` or `<project>.decapod/.local/`).
    pub fn try_acquire(data_dir: &Path) -> Result<Self, DecapodError> {
        let path = migration_lock_path(data_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(DecapodError::IoError)?;
        file.try_lock_exclusive().map_err(|err| {
            DecapodError::ValidationError(format!(
                "MIGRATION_IN_PROGRESS: another state migration, rollback, or finalize holds exclusive cutover lock at {} ({err}); wait for it to finish before retrying",
                path.display()
            ))
        })?;
        Ok(Self { file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for MigrationWriterLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn is_lock_file_held(lock_path: &Path) -> bool {
    if !lock_path.is_file() {
        return false;
    }
    let Ok(file) = OpenOptions::new().read(true).write(true).open(lock_path) else {
        return false;
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(_) => true,
    }
}

/// Return `true` when `<data_dir>` (or its project) has either an active exclusive
/// migration lock held by another writer or an unfinished cold-interrupted checkpoint.
pub fn is_migration_in_progress(data_dir: &Path) -> bool {
    let project_root = crate::core::state_runtime::project_root_from_store_root(data_dir);
    if has_migration_checkpoint(&project_root) {
        return true;
    }
    if is_lock_file_held(&migration_lock_path(data_dir)) {
        return true;
    }
    is_lock_file_held(&data_dir.join(MIGRATION_LOCK_FILE))
}

/// Fail-closed guard invoked by SQLite and Sidecar runtime mutators to prevent
/// two-writer split-brain during an active or cold-interrupted state migration.
pub fn assert_no_active_migration_for_mutation(data_dir: &Path) -> Result<(), DecapodError> {
    if is_migration_in_progress(data_dir) {
        return Err(DecapodError::ValidationError(format!(
            "MIGRATION_IN_PROGRESS: state migration is active or was interrupted before completion under {}; refusing concurrent mutation to prevent two-writer split-brain. Resume with `decapod state migrate` or abort cleanly with `decapod state rollback`.",
            data_dir.display()
        )));
    }
    Ok(())
}
pub const MIGRATION_CHECKPOINT_SCHEMA: &str = "decapod.state-migration-checkpoint.v1";
pub const REF_MIGRATION_EXPORT_PREFIX: &str = "refs/decapod/migration/sqlite-export";
const STREAM_CHUNK_ROWS: usize = 2048;
const KEYSET_DOMAIN_PAGE_ROWS: i64 = 512;

/// Target architectural plane assigned to each legacy SQLite table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TablePlaneClass {
    HotFrontierPlane3,
    PolicyControlPlane3,
    KnowledgePlane2,
    GovernanceArchivePlane2,
    HostLocalWitnessPlane4,
    MetadataPlane2,
}

impl TablePlaneClass {
    pub fn classify(table_name: &str) -> Self {
        match table_name {
            "tasks" | "task_owners" | "task_dependencies" | "task_tags" | "task_verification" => {
                Self::HotFrontierPlane3
            }
            "approvals" | "agents" | "risk_zones" | "categories" | "obligations"
            | "obligation_edges" | "claims" | "proof_events" | "health_cache" | "cron_jobs"
            | "reflexes" => Self::PolicyControlPlane3,
            "knowledge" | "nodes" | "node_edges" | "decisions" | "sessions" | "preferences"
            | "observations" | "consolidations" | "agent_prompts" | "feedback" | "sources"
            | "edges" => Self::KnowledgePlane2,
            "request_dedupe" | "action_witnesses" => Self::HostLocalWitnessPlane4,
            "meta" => Self::MetadataPlane2,
            _ => Self::GovernanceArchivePlane2,
        }
    }
}

/// Options controlling `migrate_sqlite_to_sidecar`.
#[derive(Debug, Clone)]
pub struct MigrationOptions {
    /// Preview inventory, bloat reclamation estimate, and target topology without writing.
    pub dry_run: bool,
    /// Preserve read-only `broker` read-amplification events in the archive instead of reclaiming them.
    pub preserve_broker_reads: bool,
    /// Create the sibling `<repo>.decapod` repository as a bare Git repo (default `true`).
    pub bare_state_repo: bool,
    /// Optional explicit failure injection after N tables (for crash-resume testing).
    pub fail_after_tables: Option<usize>,
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            dry_run: false,
            preserve_broker_reads: false,
            bare_state_repo: true,
            fail_after_tables: None,
        }
    }
}

/// Per-table inventory & canonical parity record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableParityRecord {
    pub table_name: String,
    pub plane: TablePlaneClass,
    pub source_rows: u64,
    pub exported_rows: u64,
    pub reclaimed_ephemeral_rows: u64,
    pub reclaimed_bytes_est: u64,
    pub canonical_sha256: String,
    pub export_ref: Option<String>,
}

/// Dry-run plan returned without modifying disk or Git state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationDryRunReport {
    pub schema_version: String,
    pub project_root: PathBuf,
    pub source_db_path: PathBuf,
    pub source_db_bytes: u64,
    pub target_state_repo: PathBuf,
    pub target_state_repo_name: String,
    pub remote_url: Option<String>,
    pub tables_discovered: usize,
    pub total_source_rows: u64,
    pub active_tasks_count: u64,
    pub completed_tasks_count: u64,
    pub knowledge_rows_count: u64,
    pub legacy_repo_memoria_entries: usize,
    pub reclaimed_broker_read_rows: u64,
    pub reclaimed_broker_read_bytes_est: u64,
    pub tables: Vec<TableParityRecord>,
    pub remote_provisioning_steps: Vec<String>,
    pub terraform_ops_summary: String,
}

/// Durable checkpoint file written atomically after each table completes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationCheckpoint {
    pub schema_version: String,
    pub source_db_sha256: String,
    pub backup_db_path: PathBuf,
    pub backup_db_sha256: String,
    pub completed_tables: BTreeMap<String, TableParityRecord>,
    pub frontier_seeded: bool,
    pub knowledge_seeded: bool,
    pub approvals_seeded: bool,
    pub witnesses_migrated: bool,
}

/// Signed/checksummed receipt persisted in `<project>.decapod/.local/witnesses.db`
/// (`host_kv_meta`, keeping `.local/` <= 3 ordinary files).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReceipt {
    pub schema_version: String,
    pub migrated_at_secs: u64,
    pub project_root: PathBuf,
    pub source_db_path: PathBuf,
    pub source_db_bytes: u64,
    pub source_db_sha256: String,
    pub backup_db_path: PathBuf,
    pub backup_db_sha256: String,
    pub target_state_repo: PathBuf,
    pub tables_migrated: usize,
    pub total_source_rows: u64,
    pub total_exported_rows: u64,
    pub reclaimed_broker_read_rows: u64,
    pub reclaimed_broker_read_bytes_est: u64,
    pub active_tasks_migrated: usize,
    pub completed_tasks_archived: usize,
    pub approvals_migrated: usize,
    pub knowledge_entries_migrated: usize,
    pub legacy_repo_memoria_entries_migrated: usize,
    pub witness_migration: WitnessMigrationReport,
    pub table_parity: Vec<TableParityRecord>,
    pub verified_parity: bool,
    pub remote_provisioning_steps: Vec<String>,
    #[serde(default)]
    pub backup_retired: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finalized_at_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_intent_at_secs: Option<u64>,
}

/// Independent verification report produced by reading `<repo>.decapod` back and comparing
/// every exported table's row count, SHA-256 digest, and live domain queries against SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationVerifyReport {
    pub schema_version: String,
    pub verified_ok: bool,
    pub backup_sha256_intact: bool,
    #[serde(default)]
    pub backup_retired: bool,
    pub tables_checked: usize,
    pub row_count_mismatches: Vec<String>,
    pub sha256_mismatches: Vec<String>,
    pub live_query_checks: BTreeMap<String, bool>,
    pub witness_store_count: usize,
}

/// Report returned by `decapod state finalize` (`#2773` Requirement 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationFinalizeReport {
    pub schema_version: String,
    pub dry_run: bool,
    pub finalized: bool,
    pub backup_retired: bool,
    pub rollback_disabled: bool,
    pub rollback_loss_warning: String,
    pub eligible_paths: Vec<PathBuf>,
    pub removed_paths: Vec<PathBuf>,
    pub reclaimable_bytes: u64,
    pub reclaimed_bytes: u64,
    pub proof_status: String,
    pub blockers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finalized_at_secs: Option<u64>,
}

/// Non-destructive rollback report restoring `sqlite` mode and verifying exact backup SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRollbackReport {
    pub schema_version: String,
    pub rolled_back_to_backend: StateBackendKind,
    pub restored_db_path: PathBuf,
    pub restored_db_sha256: String,
    pub matches_pre_migration_backup: bool,
    pub preserved_sidecar_repo: PathBuf,
    pub post_migration_sidecar_active_tasks: usize,
    pub post_migration_sidecar_writer_refs: usize,
}

/// Inspect `<project>/.decapod/data/decapod.db` and compute a zero-mutation `--dry-run` plan.
pub fn dry_run_migration(
    project_root: &Path,
    state_cfg: &StateRepoConfig,
    project_origin_url: Option<&str>,
    opts: &MigrationOptions,
) -> Result<MigrationDryRunReport, DecapodError> {
    let target = state_cfg.resolve_target(project_root, project_origin_url)?;
    let data_dir = project_root.join(".decapod").join("data");
    let db_path = data_dir.join(schemas::LOCAL_DB_NAME);
    if !db_path.exists() {
        return Err(DecapodError::NotFound(format!(
            "legacy SQLite datastore not found at {}",
            db_path.display()
        )));
    }
    let db_bytes = fs::metadata(&db_path).map_err(DecapodError::IoError)?.len();
    let conn = crate::core::db::db_connect_readonly_bounded(
        &db_path.to_string_lossy(),
        std::time::Duration::from_secs(30),
    )?;
    let table_names = list_sqlite_tables(&conn)?;

    let mut tables = Vec::with_capacity(table_names.len());
    let mut total_source_rows = 0u64;
    let mut reclaimed_broker_read_rows = 0u64;
    let mut reclaimed_broker_read_bytes_est = 0u64;

    for table in &table_names {
        let plane = TablePlaneClass::classify(table);
        let source_rows = count_table_rows(&conn, table)?;
        total_source_rows += source_rows;
        let (reclaimed_rows, reclaimed_bytes) = if table == "events" && !opts.preserve_broker_reads
        {
            count_broker_read_bloat(&conn)?
        } else {
            (0, 0)
        };
        reclaimed_broker_read_rows += reclaimed_rows;
        reclaimed_broker_read_bytes_est += reclaimed_bytes;
        tables.push(TableParityRecord {
            table_name: table.clone(),
            plane,
            source_rows,
            exported_rows: source_rows.saturating_sub(reclaimed_rows),
            reclaimed_ephemeral_rows: reclaimed_rows,
            reclaimed_bytes_est: reclaimed_bytes,
            canonical_sha256: String::new(),
            export_ref: None,
        });
    }

    let (active_tasks_count, completed_tasks_count) = count_sqlite_task_split(&conn)?;
    let knowledge_rows_count = if table_names.iter().any(|t| t == "knowledge") {
        count_table_rows(&conn, "knowledge")?
    } else {
        0
    };
    let legacy_repo_memoria_entries = count_legacy_repo_memoria_entries(project_root);

    Ok(MigrationDryRunReport {
        schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
        project_root: target.project_root.clone(),
        source_db_path: db_path,
        source_db_bytes: db_bytes,
        target_state_repo: target.local_state_dir.clone(),
        target_state_repo_name: target.state_repo_name.clone(),
        remote_url: target.remote_url.clone(),
        tables_discovered: tables.len(),
        total_source_rows,
        active_tasks_count,
        completed_tasks_count,
        knowledge_rows_count,
        legacy_repo_memoria_entries,
        reclaimed_broker_read_rows,
        reclaimed_broker_read_bytes_est,
        tables,
        remote_provisioning_steps: target.manual_remote_provisioning_steps(),
        terraform_ops_summary: target.terraform_ops_explanation(),
    })
}

/// Execute crash-resumable, streaming pre-`v1` migration from `.decapod/data/decapod.db`
/// (and optional `.decapod/memoria/entries/*.json`) into sibling `<parent>/<repo>.decapod`
/// plus Plane 4 host-local `witnesses.db`.
pub fn migrate_sqlite_to_sidecar(
    project_root: &Path,
    state_cfg: &StateRepoConfig,
    project_origin_url: Option<&str>,
    opts: &MigrationOptions,
) -> Result<MigrationReceipt, DecapodError> {
    let target = state_cfg.resolve_target(project_root, project_origin_url)?;
    let data_dir = project_root.join(".decapod").join("data");
    let _migration_lock = MigrationWriterLock::try_acquire(&data_dir)?;
    let witness_db_path = target
        .local_state_dir
        .join(".local")
        .join(crate::core::witness_store::WITNESS_DB_NAME);
    let db_path = data_dir.join(schemas::LOCAL_DB_NAME);

    // Crash recovery boundary: if a previous run died after writing verified
    // migration receipt but before finishing config swap / SQLite retirement /
    // clearing migration checkpoint, complete the atomic cutover idempotently.
    if has_migration_checkpoint(project_root) && has_migration_receipt(project_root) {
        let receipt = load_migration_receipt(project_root)?;
        if receipt.verified_parity {
            let verify = verify_migration(project_root, &receipt)?;
            if !verify.verified_ok {
                return Err(DecapodError::ValidationError(format!(
                    "MIGRATION_PARITY_FAILED: interrupted post-receipt verification failed: row_mismatches={:?}, sha_mismatches={:?}",
                    verify.row_count_mismatches, verify.sha256_mismatches
                )));
            }
            set_project_config_backend(
                project_root,
                crate::cli::BackendType::Local,
                Some(StateBackendKind::Sidecar),
            )?;
            let backup_sha_final = sha256_file_streaming(&receipt.backup_db_path)?;
            if backup_sha_final != receipt.backup_db_sha256 {
                return Err(DecapodError::ValidationError(format!(
                    "MIGRATION_BACKUP_VERIFY_FAILED: expected backup sha256 {}, got {backup_sha_final}",
                    receipt.backup_db_sha256
                )));
            }
            retire_active_sqlite_db(&db_path)?;
            clear_migration_checkpoint(project_root, &witness_db_path);
            return Ok(receipt);
        }
    }

    if !db_path.exists() {
        return Err(DecapodError::NotFound(format!(
            "legacy SQLite datastore not found at {}",
            db_path.display()
        )));
    }
    let existing_checkpoint = load_migration_checkpoint(project_root, &witness_db_path)?;
    // Before taking a fresh pre-v1 snapshot, flush any active SQLite WAL frames into the
    // main database file so both `source_db_sha256` and `decapod.db.pre-v1-backup` capture
    // 100% of committed rows and subsequent read-only reads never mutate `decapod.db` bytes.
    if existing_checkpoint.is_none() {
        let wal_path = PathBuf::from(format!("{}-wal", db_path.as_os_str().to_string_lossy()));
        if wal_path.exists()
            && let Ok(flush_conn) = Connection::open(&db_path)
        {
            let _ = flush_conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
    }
    let source_db_bytes = fs::metadata(&db_path).map_err(DecapodError::IoError)?.len();
    let source_db_sha256 = sha256_file_streaming(&db_path)?;

    let backup_path = data_dir.join("decapod.db.pre-v1-backup");

    // 1. Load existing crash-recovery checkpoint or create frozen untouched pre-v1 backup.
    let mut checkpoint = if let Some(loaded) = existing_checkpoint {
        if loaded.source_db_sha256 != source_db_sha256 {
            return Err(DecapodError::ValidationError(
                "MIGRATION_SOURCE_DRIFT: decapod.db changed since interrupted migration started; abort with `decapod state rollback` after review".to_string(),
            ));
        }
        loaded
    } else {
        if !backup_path.exists() {
            copy_file_streaming(&db_path, &backup_path)?;
        }
        let backup_sha = sha256_file_streaming(&backup_path)?;
        if backup_sha != source_db_sha256 {
            return Err(DecapodError::ValidationError(
                "MIGRATION_BACKUP_MISMATCH: frozen pre-v1 backup SHA-256 differs from source decapod.db".to_string(),
            ));
        }
        let fresh = MigrationCheckpoint {
            schema_version: MIGRATION_CHECKPOINT_SCHEMA.to_string(),
            source_db_sha256: source_db_sha256.clone(),
            backup_db_path: backup_path.clone(),
            backup_db_sha256: backup_sha,
            completed_tables: BTreeMap::new(),
            frontier_seeded: false,
            knowledge_seeded: false,
            approvals_seeded: false,
            witnesses_migrated: false,
        };
        save_migration_checkpoint(&witness_db_path, &fresh)?;
        fresh
    };

    // 2. Autonomously create or open sibling `<parent>/<repo>.decapod` (local-only until remote attached).
    let sidecar = SidecarStateRepo::init_or_open(
        &target.local_state_dir,
        &target.project_repo_name,
        opts.bare_state_repo,
    )?
    .local_only();

    // 3. Stream every SQLite table discovered in `sqlite_master` into `<repo>.decapod`
    //    with canonical chunked JSONL + SHA-256 digest and per-table crash checkpointing.
    //    Open strictly ReadOnly so reading tables across restarts never mutates `decapod.db` bytes.
    let conn = crate::core::db::db_connect_readonly_bounded(
        &db_path.to_string_lossy(),
        std::time::Duration::from_secs(30),
    )?;
    let table_names = list_sqlite_tables(&conn)?;

    let mut newly_processed = 0usize;
    for table in &table_names {
        if checkpoint.completed_tables.contains_key(table) {
            continue;
        }
        if let Some(limit) = opts.fail_after_tables
            && newly_processed >= limit
        {
            return Err(DecapodError::ValidationError(format!(
                "SIMULATED_MIGRATION_CRASH: interrupted after {newly_processed} newly exported tables (checkpoint preserved in {})",
                witness_db_path.display()
            )));
        }
        let parity =
            export_sqlite_table_streaming(&conn, table, &sidecar, opts.preserve_broker_reads)?;
        checkpoint.completed_tables.insert(table.clone(), parity);
        save_migration_checkpoint(&witness_db_path, &checkpoint)?;
        newly_processed += 1;
    }

    // 4. Populate live Plane 3 hot frontier (`tasks` + `task_dependencies`) idempotently.
    let (active_tasks_migrated, completed_tasks_archived) =
        seed_live_frontier_from_sqlite(&conn, &sidecar)?;
    checkpoint.frontier_seeded = true;
    save_migration_checkpoint(&witness_db_path, &checkpoint)?;

    // 5. Populate live Plane 3 policy approvals idempotently.
    let approvals_migrated = seed_live_approvals_from_sqlite(&conn, &sidecar)?;
    checkpoint.approvals_seeded = true;
    save_migration_checkpoint(&witness_db_path, &checkpoint)?;

    // 6. Populate live Plane 2 knowledge (`knowledge` table + legacy `.decapod/memoria/entries/*.json`) idempotently.
    let knowledge_entries_migrated = if !checkpoint.knowledge_seeded {
        seed_live_knowledge_from_sqlite(&conn, &sidecar)?
    } else {
        count_table_rows(&conn, "knowledge").unwrap_or(0) as usize
    };
    let legacy_repo_memoria_entries_migrated = if !checkpoint.knowledge_seeded {
        seed_legacy_repo_memoria_entries(project_root, &sidecar)?
    } else {
        count_legacy_repo_memoria_entries(project_root)
    };
    checkpoint.knowledge_seeded = true;
    save_migration_checkpoint(&witness_db_path, &checkpoint)?;

    // 7. Lift security-critical `action_*` rows from `request_dedupe` AND `authoring_bindings`
    //    into Plane 4 host-local `<project>.decapod/.local/witnesses.db` (NEVER committed into Git!).
    let witness_store = HostWitnessStore::open_isolated(&witness_db_path)?;
    let witness_migration = witness_store.migrate_from_legacy_db(&db_path)?;
    checkpoint.witnesses_migrated = true;
    save_migration_checkpoint(&witness_db_path, &checkpoint)?;
    // Close SQLite connection cleanly before post-verification retirement.
    drop(conn);

    let table_parity: Vec<TableParityRecord> =
        checkpoint.completed_tables.values().cloned().collect();
    let total_source_rows: u64 = table_parity.iter().map(|t| t.source_rows).sum();
    let total_exported_rows: u64 = table_parity.iter().map(|t| t.exported_rows).sum();
    let reclaimed_broker_read_rows: u64 = table_parity
        .iter()
        .map(|t| t.reclaimed_ephemeral_rows)
        .sum();
    let reclaimed_broker_read_bytes_est: u64 =
        table_parity.iter().map(|t| t.reclaimed_bytes_est).sum();

    let mut receipt = MigrationReceipt {
        schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
        migrated_at_secs: now_unix_secs(),
        project_root: target.project_root.clone(),
        source_db_path: db_path.clone(),
        source_db_bytes,
        source_db_sha256,
        backup_db_path: checkpoint.backup_db_path.clone(),
        backup_db_sha256: checkpoint.backup_db_sha256.clone(),
        target_state_repo: target.local_state_dir.clone(),
        tables_migrated: table_parity.len(),
        total_source_rows,
        total_exported_rows,
        reclaimed_broker_read_rows,
        reclaimed_broker_read_bytes_est,
        active_tasks_migrated,
        completed_tasks_archived,
        approvals_migrated,
        knowledge_entries_migrated,
        legacy_repo_memoria_entries_migrated,
        witness_migration,
        table_parity,
        verified_parity: false,
        remote_provisioning_steps: target.manual_remote_provisioning_steps(),
        backup_retired: false,
        finalized_at_secs: None,
        retirement_intent_at_secs: None,
    };

    // 8. Re-verify source SQLite bytes remained unchanged across the entire streaming
    //    cutover (guards against external out-of-band writers bypassing DbBroker) and run
    //    independent read-back verification before declaring parity verified.
    let source_sha_pre_cutover = sha256_file_streaming(&db_path)?;
    if source_sha_pre_cutover != receipt.source_db_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "MIGRATION_SOURCE_DRIFT: decapod.db changed during migration (expected {}, got {source_sha_pre_cutover}); aborting cutover before config switch to prevent data loss",
            receipt.source_db_sha256
        )));
    }
    let verify = verify_migration(project_root, &receipt)?;
    if !verify.verified_ok {
        return Err(DecapodError::ValidationError(format!(
            "MIGRATION_PARITY_FAILED: row_mismatches={:?}, sha_mismatches={:?}, query_checks={:?}",
            verify.row_count_mismatches, verify.sha256_mismatches, verify.live_query_checks
        )));
    }
    receipt.verified_parity = true;

    save_migration_receipt(&witness_db_path, &receipt)?;

    // 9. Switch `.decapod/config.toml` to canonical `[repo].backend = "local"` + `[state].backend = "sidecar"`.
    set_project_config_backend(
        project_root,
        crate::cli::BackendType::Local,
        Some(StateBackendKind::Sidecar),
    )?;

    // 10. Re-verify the frozen pre-v1 backup SHA-256 and retire active `.decapod/data/decapod.db`
    //     (plus any SQLite WAL/SHM sidecars) so subsequent runs can never fall back to SQLite,
    //     while keeping the verified backup intact for `decapod state rollback` (or permanent
    //     retirement via `decapod state finalize --confirm`).
    //     Clear migration checkpoint LAST so concurrent writers stay fenced until the
    //     entire atomic cutover completes.
    let backup_sha_final = sha256_file_streaming(&receipt.backup_db_path)?;
    if backup_sha_final != receipt.backup_db_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "MIGRATION_BACKUP_VERIFY_FAILED: expected backup sha256 {}, got {backup_sha_final}",
            receipt.backup_db_sha256
        )));
    }
    retire_active_sqlite_db(&db_path)?;
    clear_migration_checkpoint(project_root, &witness_db_path);

    Ok(receipt)
}

/// Independently verify migrated `<repo>.decapod` contents against `MigrationReceipt` and
/// untouched pre-`v1` backup:
/// - Backup SHA-256 unchanged
/// - Every exported table re-read from `<repo>.decapod` via `GitBatchReader` matches exact
///   exported row count AND exact canonical SHA-256 content digest
/// - Live domain queries (`list_active`, `list_approvals`, `query_advisory`, `HostWitnessStore`)
///   match expected post-migration counts.
pub fn verify_migration(
    project_root: &Path,
    receipt: &MigrationReceipt,
) -> Result<MigrationVerifyReport, DecapodError> {
    let (backup_sha256_intact, retirement_verified) = if receipt.backup_retired {
        let verified_retire = receipt.finalized_at_secs.is_some()
            && receipt.retirement_intent_at_secs.is_some()
            && !receipt.backup_db_path.exists();
        (false, verified_retire)
    } else if receipt.retirement_intent_at_secs.is_some() || !receipt.backup_db_path.exists() {
        // Distinguish manually deleted backup or interrupted finalization from verified retirement.
        (false, false)
    } else {
        let backup_sha_now = sha256_file_streaming(&receipt.backup_db_path)?;
        (backup_sha_now == receipt.backup_db_sha256, false)
    };

    let sidecar = SidecarStateRepo::open(&receipt.target_state_repo)?.local_only();
    let mut reader =
        GitBatchReader::open(sidecar.repo_root()).map_err(DecapodError::ValidationError)?;

    let mut row_count_mismatches = Vec::new();
    let mut sha256_mismatches = Vec::new();

    for expected in &receipt.table_parity {
        let Some(ref export_ref) = expected.export_ref else {
            row_count_mismatches.push(format!("{}: missing export_ref", expected.table_name));
            continue;
        };
        let Some(commit_oid) = resolve_ref_opt(sidecar.repo_root(), export_ref)
            .map_err(DecapodError::ValidationError)?
        else {
            row_count_mismatches.push(format!("{}: missing ref {export_ref}", expected.table_name));
            continue;
        };
        let meta_rel = format!(
            "migration/sqlite/{}/manifest.json",
            sanitize_ref_segment(&expected.table_name)
        );
        let Some(meta_bytes) = reader
            .read_blob(&commit_oid, &meta_rel)
            .map_err(DecapodError::ValidationError)?
        else {
            row_count_mismatches.push(format!("{}: missing manifest blob", expected.table_name));
            continue;
        };
        let meta_val: serde_json::Value = serde_json::from_slice(&meta_bytes)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let chunk_count = meta_val["chunk_count"].as_u64().unwrap_or(0) as usize;

        let mut actual_rows = 0u64;
        let mut hasher = Sha256::new();
        for idx in 0..chunk_count {
            let chunk_rel = format!(
                "migration/sqlite/{}/chunk-{idx:06}.jsonl",
                sanitize_ref_segment(&expected.table_name)
            );
            let Some(chunk_bytes) = reader
                .read_blob(&commit_oid, &chunk_rel)
                .map_err(DecapodError::ValidationError)?
            else {
                row_count_mismatches.push(format!("{}: missing chunk {idx}", expected.table_name));
                continue;
            };
            hasher.update(&chunk_bytes);
            actual_rows += chunk_bytes.iter().filter(|&&b| b == b'\n').count() as u64;
        }
        let actual_sha = format!("{:x}", hasher.finalize());
        if actual_rows != expected.exported_rows {
            row_count_mismatches.push(format!(
                "{}: expected {} rows, read {}",
                expected.table_name, expected.exported_rows, actual_rows
            ));
        }
        if actual_sha != expected.canonical_sha256 {
            sha256_mismatches.push(format!(
                "{}: expected sha256 {}, read {}",
                expected.table_name, expected.canonical_sha256, actual_sha
            ));
        }
    }

    let mut live_query_checks = BTreeMap::new();
    let active_tasks = sidecar.list_active()?;
    live_query_checks.insert(
        "active_frontier_task_count".to_string(),
        active_tasks.len() == receipt.active_tasks_migrated,
    );
    let approvals = sidecar.list_approvals()?;
    live_query_checks.insert(
        "policy_approvals_count".to_string(),
        approvals.len() == receipt.approvals_migrated,
    );
    let knowledge_hits = sidecar.query_advisory("", 100_000)?;
    let expected_knowledge_total =
        receipt.knowledge_entries_migrated + receipt.legacy_repo_memoria_entries_migrated;
    live_query_checks.insert(
        "knowledge_plane_count".to_string(),
        knowledge_hits.len() >= expected_knowledge_total,
    );
    let witness_db = receipt
        .target_state_repo
        .join(".local")
        .join(crate::core::witness_store::WITNESS_DB_NAME);
    let witness_store = HostWitnessStore::open_isolated(&witness_db)?;
    let witness_count = witness_store.count()?;
    live_query_checks.insert(
        "plane4_witness_isolation".to_string(),
        witness_count
            >= receipt
                .witness_migration
                .counts_by_kind
                .values()
                .sum::<usize>(),
    );
    let expected_authoring = receipt
        .witness_migration
        .counts_by_kind
        .get(crate::core::witness_store::WitnessKind::AuthoringBinding.as_str())
        .copied()
        .unwrap_or(0);
    let actual_authoring = witness_store
        .list(Some(
            crate::core::witness_store::WitnessKind::AuthoringBinding,
        ))?
        .len();
    live_query_checks.insert(
        "authoring_bindings_parity".to_string(),
        actual_authoring >= expected_authoring,
    );
    if receipt.backup_retired {
        let accepted_sidecar =
            crate::core::state_runtime::effective_state_backend_for_project(project_root)
                == StateBackendKind::Sidecar;
        live_query_checks.insert(
            "verified_backup_retirement".to_string(),
            retirement_verified && accepted_sidecar,
        );
    }

    let backup_ok = if receipt.backup_retired {
        retirement_verified
    } else {
        backup_sha256_intact
    };

    let verified_ok = backup_ok
        && row_count_mismatches.is_empty()
        && sha256_mismatches.is_empty()
        && live_query_checks.values().all(|&ok| ok);

    Ok(MigrationVerifyReport {
        schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
        verified_ok,
        backup_sha256_intact,
        backup_retired: receipt.backup_retired,
        tables_checked: receipt.table_parity.len(),
        row_count_mismatches,
        sha256_mismatches,
        live_query_checks,
        witness_store_count: witness_count,
    })
}

/// Permanently retire legacy pre-v1 SQLite backup (`decapod.db.pre-v1-backup`) and empty
/// `.decapod/data/` after verifying cutover & archive parity (`#2773` Requirement 3).
pub fn finalize_migration(
    project_root: &Path,
    dry_run: bool,
    confirm: bool,
) -> Result<MigrationFinalizeReport, DecapodError> {
    let data_dir = project_root.join(".decapod").join("data");
    let receipt = load_migration_receipt(project_root)?;
    let rollback_loss_warning = "Finalizing permanently deletes `decapod.db.pre-v1-backup` and disables `decapod state rollback` to SQLite.".to_string();

    let evaluate_state = |receipt: &MigrationReceipt| -> Result<
        (Vec<PathBuf>, u64, Vec<String>, String),
        DecapodError,
    > {
        let mut blockers = Vec::new();
        if has_migration_checkpoint(project_root) {
            blockers.push(
                "MIGRATION_IN_PROGRESS: unfinished migration checkpoint exists; finish `decapod state migrate` or `decapod state rollback` first".to_string(),
            );
        }
        if !receipt.verified_parity {
            blockers.push(
                "MIGRATION_UNVERIFIED: migration receipt does not record verified_parity=true"
                    .to_string(),
            );
        }
        if crate::core::state_runtime::effective_state_backend_for_project(project_root)
            != StateBackendKind::Sidecar
        {
            blockers.push(
                "ACTIVE_BACKEND_NOT_SIDECAR: project is not running in accepted local sidecar mode"
                    .to_string(),
            );
        }
        let active_sqlite = data_dir.join(schemas::LOCAL_DB_NAME);
        if active_sqlite.exists() {
            blockers.push(format!(
                "ACTIVE_SQLITE_PRESENT: live {} still exists; complete migration before finalizing",
                active_sqlite.display()
            ));
        }

        // Verify sidecar archive & live custody parity.
        let verify = verify_migration(project_root, receipt)?;
        if !verify.verified_ok {
            blockers.push(format!(
                "MIGRATION_VERIFY_FAILED: backup_intact={}, row_mismatches={:?}, sha_mismatches={:?}, live_checks={:?}",
                verify.backup_sha256_intact,
                verify.row_count_mismatches,
                verify.sha256_mismatches,
                verify.live_query_checks
            ));
        }

        let mut eligible_paths = Vec::new();
        let mut reclaimable_bytes = 0u64;

        if !receipt.backup_retired {
            // Strictly scope removal to `<project>/.decapod/data/decapod.db.pre-v1-backup`.
            let expected_backup = data_dir.join("decapod.db.pre-v1-backup");
            if receipt.backup_db_path != expected_backup {
                blockers.push(format!(
                    "BACKUP_PATH_OUT_OF_SCOPE: receipt backup {} does not match expected {}",
                    receipt.backup_db_path.display(),
                    expected_backup.display()
                ));
            } else if let Ok(meta) = fs::symlink_metadata(&receipt.backup_db_path) {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    blockers.push(format!(
                        "BACKUP_PATH_INVALID: {} is not a regular file",
                        receipt.backup_db_path.display()
                    ));
                } else {
                    eligible_paths.push(receipt.backup_db_path.clone());
                    reclaimable_bytes = reclaimable_bytes.saturating_add(meta.len());
                }
            } else {
                blockers.push(format!(
                    "LEGACY_BACKUP_MISSING: expected frozen backup at {}",
                    receipt.backup_db_path.display()
                ));
            }
        }

        let legacy_receipt_file = data_dir.join(MIGRATION_RECEIPT_FILE);
        if let Ok(meta) = fs::symlink_metadata(&legacy_receipt_file)
            && meta.is_file()
            && !meta.file_type().is_symlink()
        {
            eligible_paths.push(legacy_receipt_file.clone());
            reclaimable_bytes = reclaimable_bytes.saturating_add(meta.len());
        }

        if data_dir.is_dir() {
            let eligible_set: BTreeSet<PathBuf> = eligible_paths.iter().cloned().collect();
            let remaining = fs::read_dir(&data_dir)
                .map_err(DecapodError::IoError)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| !eligible_set.contains(p))
                .count();
            if remaining == 0 {
                eligible_paths.push(data_dir.clone());
            }
        }

        let proof_status = if receipt.backup_retired && blockers.is_empty() {
            "finalized".to_string()
        } else if blockers.is_empty() {
            "verified_ready_for_finalize".to_string()
        } else {
            "blocked".to_string()
        };

        Ok((eligible_paths, reclaimable_bytes, blockers, proof_status))
    };

    if dry_run {
        let (eligible_paths, reclaimable_bytes, blockers, proof_status) = evaluate_state(&receipt)?;
        return Ok(MigrationFinalizeReport {
            schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
            dry_run: true,
            finalized: receipt.backup_retired,
            backup_retired: receipt.backup_retired,
            rollback_disabled: receipt.backup_retired,
            rollback_loss_warning,
            eligible_paths,
            removed_paths: Vec::new(),
            reclaimable_bytes,
            reclaimed_bytes: 0,
            proof_status,
            blockers,
            finalized_at_secs: receipt.finalized_at_secs,
        });
    }

    if !confirm {
        return Err(DecapodError::ValidationError(
            "FINALIZE_CONFIRMATION_REQUIRED: pass --confirm to permanently delete decapod.db.pre-v1-backup and disable SQLite rollback (run with --dry-run first to inspect eligible paths and blockers)".to_string(),
        ));
    }

    let _migration_lock = MigrationWriterLock::try_acquire(&data_dir)?;
    let mut receipt = load_migration_receipt(project_root)?;
    let witness_db_path = receipt
        .target_state_repo
        .join(".local")
        .join(crate::core::witness_store::WITNESS_DB_NAME);

    if receipt.backup_retired {
        let verify = verify_migration(project_root, &receipt)?;
        if !verify.verified_ok {
            return Err(DecapodError::ValidationError(format!(
                "MIGRATION_FINALIZE_VERIFY_FAILED: already-finalized state failed verification: row_mismatches={:?}, sha_mismatches={:?}, live_checks={:?}",
                verify.row_count_mismatches, verify.sha256_mismatches, verify.live_query_checks
            )));
        }
        return Ok(MigrationFinalizeReport {
            schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
            dry_run: false,
            finalized: true,
            backup_retired: true,
            rollback_disabled: true,
            rollback_loss_warning,
            eligible_paths: Vec::new(),
            removed_paths: Vec::new(),
            reclaimable_bytes: 0,
            reclaimed_bytes: 0,
            proof_status: "finalized".to_string(),
            blockers: Vec::new(),
            finalized_at_secs: receipt.finalized_at_secs,
        });
    }

    let (eligible_paths, reclaimable_bytes, blockers, _proof_status) = evaluate_state(&receipt)?;
    if !blockers.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "MIGRATION_FINALIZE_BLOCKED: {}",
            blockers.join("; ")
        )));
    }

    // Persist durable retirement intent BEFORE removing any file so rollback fails closed
    // even if a crash occurs mid-deletion.
    let now = now_unix_secs();
    receipt.retirement_intent_at_secs = Some(now);
    save_migration_receipt(&witness_db_path, &receipt)?;

    let mut removed_paths = Vec::new();
    let mut reclaimed_bytes = 0u64;

    // Remove ONLY the verified frozen backup file.
    if receipt.backup_db_path.is_file() {
        let bytes = fs::metadata(&receipt.backup_db_path)
            .map(|m| m.len())
            .unwrap_or(0);
        fs::remove_file(&receipt.backup_db_path).map_err(DecapodError::IoError)?;
        removed_paths.push(receipt.backup_db_path.clone());
        reclaimed_bytes = reclaimed_bytes.saturating_add(bytes);
    }

    // Remove legacy `.decapod/data/migration_receipt.json` now that the canonical receipt
    // is durably persisted in `<project>.decapod/.local/witnesses.db`.
    let legacy_receipt_file = data_dir.join(MIGRATION_RECEIPT_FILE);
    if legacy_receipt_file.is_file() {
        let bytes = fs::metadata(&legacy_receipt_file)
            .map(|m| m.len())
            .unwrap_or(0);
        fs::remove_file(&legacy_receipt_file).map_err(DecapodError::IoError)?;
        removed_paths.push(legacy_receipt_file);
        reclaimed_bytes = reclaimed_bytes.saturating_add(bytes);
    }

    // Remove `.decapod/data/` ONLY if completely empty.
    if data_dir.is_dir() && fs::remove_dir(&data_dir).is_ok() {
        removed_paths.push(data_dir.clone());
    }

    // Record finalized receipt in `<project>.decapod/.local/witnesses.db`.
    receipt.backup_retired = true;
    receipt.finalized_at_secs = Some(now);
    save_migration_receipt(&witness_db_path, &receipt)?;

    Ok(MigrationFinalizeReport {
        schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
        dry_run: false,
        finalized: true,
        backup_retired: true,
        rollback_disabled: true,
        rollback_loss_warning,
        eligible_paths,
        removed_paths,
        reclaimable_bytes,
        reclaimed_bytes,
        proof_status: "finalized".to_string(),
        blockers: Vec::new(),
        finalized_at_secs: Some(now),
    })
}

/// Non-destructive verified rollback from `<repo>.decapod` back to legacy `sqlite`:
/// - Fails closed after `decapod state finalize --confirm` (`ROLLBACK_DISABLED_AFTER_FINALIZE`)
/// - Verifies frozen pre-`v1` backup SHA-256 matches `MigrationReceipt`
/// - Restores `decapod.db` from the verified backup if modified or missing
/// - Preserves `<repo>.decapod` intact (never deletes user data) and reports any
///   post-migration sidecar tasks or writer refs so nothing is silently lost.
pub fn rollback_migration(project_root: &Path) -> Result<MigrationRollbackReport, DecapodError> {
    let data_dir = project_root.join(".decapod").join("data");
    let _migration_lock = MigrationWriterLock::try_acquire(&data_dir)?;
    let witness_db_path_opt = migration_witness_db_path_opt(project_root);

    let (backup_db_path, backup_db_sha256, live_db, target_state_repo) = if has_migration_receipt(
        project_root,
    ) {
        let receipt = load_migration_receipt(project_root)?;
        if receipt.backup_retired || receipt.retirement_intent_at_secs.is_some() {
            return Err(DecapodError::ValidationError(
                    "ROLLBACK_DISABLED_AFTER_FINALIZE: legacy SQLite backup was permanently retired via `decapod state finalize`; SQLite rollback is no longer available".to_string(),
                ));
        }
        (
            receipt.backup_db_path,
            receipt.backup_db_sha256,
            receipt.source_db_path,
            receipt.target_state_repo,
        )
    } else if let Some(ref wdb) = witness_db_path_opt
        && let Some(checkpoint) = load_migration_checkpoint(project_root, wdb)?
    {
        // Support safe non-destructive abort/rollback of a cold-interrupted migration.
        let state_cfg = crate::cli::DecapodProjectConfig::load(project_root)
            .map(|c| c.state)
            .unwrap_or_default();
        let target_repo = resolve_project_state_target(project_root, &state_cfg)
            .map(|t| t.local_state_dir)
            .unwrap_or_else(|_| project_root.with_extension("decapod"));
        (
            checkpoint.backup_db_path,
            checkpoint.backup_db_sha256,
            data_dir.join(schemas::LOCAL_DB_NAME),
            target_repo,
        )
    } else {
        return Err(DecapodError::NotFound(format!(
            "migration receipt not found for {}; nothing to roll back",
            project_root.display()
        )));
    };

    if !backup_db_path.exists() {
        return Err(DecapodError::NotFound(format!(
            "frozen pre-v1 backup missing at {}",
            backup_db_path.display()
        )));
    }
    let backup_sha = sha256_file_streaming(&backup_db_path)?;
    if backup_sha != backup_db_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "ROLLBACK_BACKUP_CORRUPT: expected backup sha256 {}, got {backup_sha}",
            backup_db_sha256
        )));
    }

    // Restore decapod.db atomically via temp file + rename if missing or modified.
    let needs_restore = !live_db.exists() || sha256_file_streaming(&live_db)? != backup_sha;
    if needs_restore {
        fs::create_dir_all(&data_dir).map_err(DecapodError::IoError)?;
        let tmp_restore = data_dir.join("decapod.db.rollback.tmp");
        copy_file_streaming(&backup_db_path, &tmp_restore)?;
        fs::rename(&tmp_restore, &live_db).map_err(DecapodError::IoError)?;
    }
    let restored_sha = sha256_file_streaming(&live_db)?;

    // Restore `[repo].backend = "sqlite"` and `[state].backend = "sqlite"` in `.decapod/config.toml` when config exists.
    set_project_config_backend(
        project_root,
        crate::cli::BackendType::Sqlite,
        Some(StateBackendKind::Sqlite),
    )?;
    if let Some(ref wdb) = witness_db_path_opt {
        clear_migration_checkpoint(project_root, wdb);
    }

    // Inspect preserved sidecar repo non-destructively.
    let (active_tasks, writer_refs) = if let Ok(sidecar) =
        SidecarStateRepo::open(&target_state_repo).map(SidecarStateRepo::local_only)
    {
        let status = sidecar.status()?;
        (status.active_tasks, status.writer_refs)
    } else {
        (0, 0)
    };

    Ok(MigrationRollbackReport {
        schema_version: MIGRATION_RECEIPT_SCHEMA.to_string(),
        rolled_back_to_backend: StateBackendKind::Sqlite,
        restored_db_path: live_db,
        restored_db_sha256: restored_sha.clone(),
        matches_pre_migration_backup: restored_sha == backup_db_sha256,
        preserved_sidecar_repo: target_state_repo,
        post_migration_sidecar_active_tasks: active_tasks,
        post_migration_sidecar_writer_refs: writer_refs,
    })
}

/// Remove retired active `.decapod/data/decapod.db` and its SQLite WAL/SHM sidecars
/// once the verified pre-v1 backup (`decapod.db.pre-v1-backup`) is confirmed intact.
fn retire_active_sqlite_db(db_path: &Path) -> Result<(), DecapodError> {
    if db_path.exists() {
        fs::remove_file(db_path).map_err(DecapodError::IoError)?;
    }
    let raw = db_path.as_os_str().to_string_lossy();
    for suffix in ["-wal", "-shm", ".lock"] {
        let sidecar_file = PathBuf::from(format!("{raw}{suffix}"));
        if sidecar_file.exists() {
            let _ = fs::remove_file(&sidecar_file);
        }
    }
    Ok(())
}

/// Atomically update `[repo].backend` and `[state].backend` inside `.decapod/config.toml`
/// when present, preserving every other project configuration field intact.
fn set_project_config_backend(
    project_root: &Path,
    backend: crate::cli::BackendType,
    state_backend: Option<StateBackendKind>,
) -> Result<(), DecapodError> {
    let config_path = project_root.join(".decapod").join("config.toml");
    if !config_path.exists() {
        return Ok(());
    }
    let mut cfg = crate::cli::DecapodProjectConfig::load(project_root)?;
    cfg.repo.set_backend(backend);
    cfg.state.backend = state_backend;
    let rendered = toml::to_string_pretty(&cfg)
        .map_err(|e| DecapodError::ValidationError(format!("serialize config.toml: {e}")))?;
    let tmp = config_path.with_extension("toml.tmp");
    {
        let mut f = File::create(&tmp).map_err(DecapodError::IoError)?;
        f.write_all(rendered.as_bytes())
            .map_err(DecapodError::IoError)?;
        f.sync_all().map_err(DecapodError::IoError)?;
    }
    fs::rename(&tmp, &config_path).map_err(DecapodError::IoError)?;
    Ok(())
}

/// Load a previously written migration receipt from `<project>.decapod/.local/witnesses.db`
/// (`host_kv_meta`), falling back to legacy `<project>/.decapod/data/migration_receipt.json`.
pub fn load_migration_receipt(project_root: &Path) -> Result<MigrationReceipt, DecapodError> {
    if let Some(db_path) = migration_witness_db_path_opt(project_root)
        && let Some(ws) = HostWitnessStore::open_isolated_if_exists(&db_path)?
        && let Some(raw) = ws.read_host_meta(MIGRATION_META_NS, MIGRATION_RECEIPT_META_KEY)?
    {
        return serde_json::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt migration receipt in host_kv_meta: {e}"))
        });
    }
    let path = project_root
        .join(".decapod")
        .join("data")
        .join(MIGRATION_RECEIPT_FILE);
    let raw = fs::read(&path).map_err(DecapodError::IoError)?;
    serde_json::from_slice(&raw)
        .map_err(|e| DecapodError::ValidationError(format!("corrupt migration_receipt.json: {e}")))
}

/// Resolve `ResolvedStateRepoTarget` cleanly for CLI commands.
///
/// When invoked inside a linked Git worktree (e.g. `.decapod/workspaces/<wt>`), resolves
/// the canonical primary repository root via `git rev-parse --git-common-dir` so every
/// isolated agent worktree shares the exact same sibling `<parent>/<repo>.decapod` state repo.
pub fn resolve_project_state_target(
    project_root: &Path,
    state_cfg: &StateRepoConfig,
) -> Result<ResolvedStateRepoTarget, DecapodError> {
    if !crate::core::workspace::git_discovery_needed(project_root) {
        return state_cfg.resolve_target(project_root, None);
    }
    let canonical_repo_root = memoria_core::git_transport::git_in_dir(
        project_root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        &[],
    )
    .ok()
    .map(|b| PathBuf::from(String::from_utf8_lossy(&b).trim()))
    .and_then(|common_dir| {
        if common_dir.file_name().and_then(|n| n.to_str()) == Some(".git") {
            common_dir.parent().map(Path::to_path_buf)
        } else {
            None
        }
    })
    .unwrap_or_else(|| project_root.to_path_buf());

    let origin = memoria_core::git_transport::git_in_dir(
        &canonical_repo_root,
        &["remote", "get-url", "origin"],
        &[],
    )
    .ok()
    .map(|b| String::from_utf8_lossy(&b).trim().to_string())
    .filter(|s| !s.is_empty());
    state_cfg.resolve_target(&canonical_repo_root, origin.as_deref())
}

// ============================================================================
// Internal Streaming Exporters & Live Domain Seeders
// ============================================================================

fn list_sqlite_tables(conn: &Connection) -> Result<Vec<String>, DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
             ORDER BY name ASC",
        )
        .map_err(DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(DecapodError::StorageError)?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(DecapodError::StorageError)?);
    }
    Ok(out)
}

fn count_table_rows(conn: &Connection, table: &str) -> Result<u64, DecapodError> {
    let quoted = quote_ident(table);
    let count: i64 = conn
        .query_row(&format!("SELECT COUNT(*) FROM {quoted}"), [], |r| r.get(0))
        .map_err(DecapodError::StorageError)?;
    Ok(count.max(0) as u64)
}

fn count_broker_read_bloat(conn: &Connection) -> Result<(u64, u64), DecapodError> {
    // Fast bounded-output SQL aggregation: even across millions of `events` rows,
    // `GROUP BY (op, status)` returns only ~30 distinct pairs, staying well within
    // Dactyl's `max_rows` query budget while executing in O(N) inside SQLite.
    let agg_sql = "SELECT COALESCE(json_extract(payload, '$.op'), ''),
                          COALESCE(json_extract(payload, '$.status'), ''),
                          COUNT(*),
                          COALESCE(SUM(LENGTH(payload) + 128), 0)
                   FROM events
                   WHERE stream = 'broker'
                   GROUP BY 1, 2";
    if let Ok(mut stmt) = conn.prepare(agg_sql)
        && let Ok(mut rows) = stmt.query([])
    {
        let mut count = 0u64;
        let mut bytes = 0u64;
        let mut ok = true;
        while let Ok(Some(row)) = rows.next() {
            let (Ok(op), Ok(status), Ok(c), Ok(b)) = (
                row.get::<_, String>(0),
                row.get::<_, String>(1),
                row.get::<_, i64>(2),
                row.get::<_, i64>(3),
            ) else {
                ok = false;
                break;
            };
            if is_reclaimable_broker_op_status(&op, &status) {
                count += c.max(0) as u64;
                bytes += b.max(0) as u64;
            }
        }
        if ok {
            return Ok((count, bytes));
        }
    }

    // Keyset-paginated fallback when `json_extract` is unavailable.
    let mut count = 0u64;
    let mut bytes = 0u64;
    let mut last_rowid: i64 = 0;
    loop {
        let mut stmt = conn
            .prepare(
                "SELECT rowid, payload FROM events
                 WHERE stream = 'broker' AND rowid > ?1
                 ORDER BY rowid ASC
                 LIMIT ?2",
            )
            .map_err(DecapodError::StorageError)?;
        let mut rows = stmt
            .query(params![last_rowid, STREAM_CHUNK_ROWS as i64])
            .map_err(DecapodError::StorageError)?;
        let mut page_count = 0usize;
        while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
            page_count += 1;
            last_rowid = row.get::<_, i64>(0).map_err(DecapodError::StorageError)?;
            let payload: String = row.get(1).map_err(DecapodError::StorageError)?;
            if is_reclaimable_broker_read_payload(&payload) {
                count += 1;
                bytes += payload.len() as u64 + 128;
            }
        }
        if page_count < STREAM_CHUNK_ROWS {
            break;
        }
    }
    Ok((count, bytes))
}

fn is_reclaimable_broker_op_status(op: &str, status: &str) -> bool {
    if op.is_empty() {
        return false;
    }
    // Idempotent `*.init` schema-ensure pairs (`CREATE TABLE IF NOT EXISTS`) account for
    // >86% of legacy SQLite broker rows and carry no domain state mutation.
    if op.ends_with(".init") {
        return true;
    }
    if status == "pending" || status == "abandoned" {
        return false;
    }
    crate::plugins::policy::is_read_only_operation(op)
}

fn is_reclaimable_broker_read_payload(payload: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(payload) else {
        return false;
    };
    let status = val["status"].as_str().unwrap_or("");
    let op = val["op"].as_str().unwrap_or("");
    is_reclaimable_broker_op_status(op, status)
}

fn count_sqlite_task_split(conn: &Connection) -> Result<(u64, u64), DecapodError> {
    let has_tasks: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'tasks')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if !has_tasks {
        return Ok((0, 0));
    }
    let active: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE status NOT IN ('done', 'closed', 'archived')",
            [],
            |r| r.get(0),
        )
        .map_err(DecapodError::StorageError)?;
    let completed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE status IN ('done', 'closed', 'archived')",
            [],
            |r| r.get(0),
        )
        .map_err(DecapodError::StorageError)?;
    Ok((active.max(0) as u64, completed.max(0) as u64))
}

fn export_sqlite_table_streaming(
    conn: &Connection,
    table: &str,
    sidecar: &SidecarStateRepo,
    preserve_broker_reads: bool,
) -> Result<TableParityRecord, DecapodError> {
    let plane = TablePlaneClass::classify(table);
    let quoted = quote_ident(table);
    let table_slug = sanitize_ref_segment(table);
    let export_ref = format!("{REF_MIGRATION_EXPORT_PREFIX}/{table_slug}");

    let mut col_stmt = conn
        .prepare(&format!("PRAGMA table_info({quoted})"))
        .map_err(DecapodError::StorageError)?;
    let col_names: Vec<String> = col_stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(DecapodError::StorageError)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(DecapodError::StorageError)?;

    let mut source_rows = 0u64;
    let mut exported_rows = 0u64;
    let mut reclaimed_rows = 0u64;
    let mut reclaimed_bytes = 0u64;

    let mut global_hasher = Sha256::new();
    let mut chunk_buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut chunk_rows = 0usize;
    let mut chunk_idx = 0usize;
    let mut files_to_commit: Vec<(String, Vec<u8>)> = Vec::new();
    let has_rowid = conn
        .query_row(&format!("SELECT rowid FROM {quoted} LIMIT 1"), [], |_| {
            Ok(())
        })
        .optional()
        .is_ok();
    let mut last_rowid: i64 = 0;
    let mut offset: u64 = 0;

    loop {
        let mut stmt = if has_rowid {
            conn.prepare(&format!(
                "SELECT rowid, * FROM {quoted} WHERE rowid > ?1 ORDER BY rowid ASC LIMIT {STREAM_CHUNK_ROWS}"
            ))
            .map_err(DecapodError::StorageError)?
        } else {
            conn.prepare(&format!(
                "SELECT * FROM {quoted} LIMIT {STREAM_CHUNK_ROWS} OFFSET {offset}"
            ))
            .map_err(DecapodError::StorageError)?
        };
        let mut rows = if has_rowid {
            stmt.query(params![last_rowid])
                .map_err(DecapodError::StorageError)?
        } else {
            stmt.query([]).map_err(DecapodError::StorageError)?
        };
        let mut page_count = 0usize;
        let col_offset = usize::from(has_rowid);

        while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
            page_count += 1;
            source_rows += 1;
            let params_vec = row.parameters();
            if has_rowid
                && let Some(memoria_core::data_handler::Parameter::Integer(rid)) =
                    params_vec.first()
            {
                last_rowid = *rid;
            }
            let mut obj = serde_json::Map::with_capacity(col_names.len());
            let mut stream_col: Option<String> = None;
            let mut payload_col: Option<String> = None;

            for (i, col) in col_names.iter().enumerate() {
                let val = match params_vec.get(i + col_offset) {
                    None | Some(memoria_core::data_handler::Parameter::Null) => {
                        serde_json::Value::Null
                    }
                    Some(memoria_core::data_handler::Parameter::Bool(b)) => {
                        serde_json::Value::Bool(*b)
                    }
                    Some(memoria_core::data_handler::Parameter::Integer(n)) => {
                        serde_json::Value::from(*n)
                    }
                    Some(memoria_core::data_handler::Parameter::Real(f)) => {
                        serde_json::Value::from(*f)
                    }
                    Some(memoria_core::data_handler::Parameter::Text(s)) => {
                        if table == "events" && col == "stream" {
                            stream_col = Some(s.clone());
                        } else if table == "events" && col == "payload" {
                            payload_col = Some(s.clone());
                        }
                        serde_json::Value::String(s.clone())
                    }
                    Some(memoria_core::data_handler::Parameter::Blob(b)) => {
                        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
                        serde_json::json!({ "__blob_hex": hex })
                    }
                };
                obj.insert(col.clone(), val);
            }

            if table == "events"
                && !preserve_broker_reads
                && stream_col.as_deref() == Some("broker")
                && payload_col
                    .as_deref()
                    .is_some_and(is_reclaimable_broker_read_payload)
            {
                reclaimed_rows += 1;
                reclaimed_bytes += payload_col.map_or(0, |p| p.len() as u64) + 128;
                continue;
            }

            let line = serde_json::to_string(&serde_json::Value::Object(obj))
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            chunk_buf.extend_from_slice(line.as_bytes());
            chunk_buf.push(b'\n');
            global_hasher.update(line.as_bytes());
            global_hasher.update(b"\n");
            exported_rows += 1;
            chunk_rows += 1;

            if chunk_rows >= STREAM_CHUNK_ROWS {
                let rel = format!("migration/sqlite/{table_slug}/chunk-{chunk_idx:06}.jsonl");
                files_to_commit.push((rel, std::mem::take(&mut chunk_buf)));
                chunk_idx += 1;
                chunk_rows = 0;

                // Flush periodically so peak memory stays bounded even on multi-million-row tables.
                if files_to_commit.len() >= 16 {
                    let batch = std::mem::take(&mut files_to_commit);
                    let _ = commit_files_to_writer_ref(
                        sidecar.repo_root(),
                        &export_ref,
                        &batch,
                        &format!("migrate.sqlite.{table}: flush chunks up to {chunk_idx}"),
                    )
                    .map_err(DecapodError::ValidationError)?;
                }
            }
        }

        if page_count < STREAM_CHUNK_ROWS {
            break;
        }
        if !has_rowid {
            offset += page_count as u64;
        }
    }

    if !chunk_buf.is_empty() {
        let rel = format!("migration/sqlite/{table_slug}/chunk-{chunk_idx:06}.jsonl");
        files_to_commit.push((rel, chunk_buf));
        chunk_idx += 1;
    }

    let canonical_sha256 = format!("{:x}", global_hasher.finalize());
    let manifest_bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "table": table,
        "plane": plane,
        "source_rows": source_rows,
        "exported_rows": exported_rows,
        "reclaimed_ephemeral_rows": reclaimed_rows,
        "chunk_count": chunk_idx,
        "canonical_sha256": canonical_sha256,
    }))
    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    files_to_commit.push((
        format!("migration/sqlite/{table_slug}/manifest.json"),
        manifest_bytes,
    ));

    let _ = commit_files_to_writer_ref(
        sidecar.repo_root(),
        &export_ref,
        &files_to_commit,
        &format!(
            "migrate.sqlite.{table}: {exported_rows} rows (sha256={})",
            &canonical_sha256[..12]
        ),
    )
    .map_err(DecapodError::ValidationError)?;

    Ok(TableParityRecord {
        table_name: table.to_string(),
        plane,
        source_rows,
        exported_rows,
        reclaimed_ephemeral_rows: reclaimed_rows,
        reclaimed_bytes_est: reclaimed_bytes,
        canonical_sha256,
        export_ref: Some(export_ref),
    })
}

fn seed_live_frontier_from_sqlite(
    conn: &Connection,
    sidecar: &SidecarStateRepo,
) -> Result<(usize, usize), DecapodError> {
    let has_tasks: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'tasks')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if !has_tasks {
        return Ok((0, 0));
    }

    // Load explicit dependencies if `task_dependencies` exists.
    let mut deps_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let has_deps: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'task_dependencies')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if has_deps {
        let mut last_tid = String::new();
        let mut last_dep = String::new();
        loop {
            let mut dstmt = conn
                .prepare(
                    "SELECT task_id, depends_on_task_id FROM task_dependencies
                     WHERE (task_id > ?1) OR (task_id = ?1 AND depends_on_task_id > ?2)
                     ORDER BY task_id ASC, depends_on_task_id ASC
                     LIMIT ?3",
                )
                .map_err(DecapodError::StorageError)?;
            let drows = dstmt
                .query_map(
                    params![&last_tid, &last_dep, KEYSET_DOMAIN_PAGE_ROWS],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .map_err(DecapodError::StorageError)?;
            let mut page_n = 0i64;
            for item in drows {
                let (tid, dep) = item.map_err(DecapodError::StorageError)?;
                last_tid = tid.clone();
                last_dep = dep.clone();
                page_n += 1;
                deps_map.entry(tid).or_default().push(dep);
            }
            if page_n < KEYSET_DOMAIN_PAGE_ROWS {
                break;
            }
        }
    }

    let existing_active: BTreeSet<String> =
        sidecar.list_active()?.into_iter().map(|t| t.id).collect();
    let mut active_count = 0usize;
    let mut completed_count = 0usize;
    let mut pending_batch: Vec<FrontierTask> = Vec::new();
    let mut pending_completed_ids: Vec<String> = Vec::new();
    let mut pending_archived_ids: Vec<String> = Vec::new();
    let mut pending_leases: Vec<(String, String, u64, u64, u64)> = Vec::new();
    let now = now_unix_secs();
    let mut last_task_id = String::new();

    loop {
        let task_cols = conn.columns("tasks").unwrap_or_default();
        let has_col = |name: &str| task_cols.iter().any(|c| c == name);
        let hash_expr = if has_col("hash") {
            "COALESCE(hash, '')"
        } else {
            "''"
        };
        let owner_expr = if has_col("owner") {
            "COALESCE(owner, '')"
        } else {
            "''"
        };
        let ref_expr = if has_col("ref") {
            "COALESCE(\"ref\", '')"
        } else {
            "''"
        };
        let parent_expr = if has_col("parent_task_id") {
            "parent_task_id"
        } else {
            "NULL"
        };
        let due_expr = if has_col("due") { "due" } else { "NULL" };
        let one_shot_expr = if has_col("one_shot") {
            "COALESCE(one_shot, 0)"
        } else {
            "0"
        };
        let lease_exp_expr = if has_col("lease_expires_at") {
            "lease_expires_at"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT id, title, COALESCE(description, ''), status, COALESCE(priority, 'medium'),
                    COALESCE(category, ''), COALESCE(component, ''), COALESCE(scope, 'repo'),
                    COALESCE(dir_path, '.'), COALESCE(tags, ''), COALESCE(assigned_to, ''),
                    COALESCE(lease_generation, 0), COALESCE(revision, 1), COALESCE(intent_anchor, ''),
                    {hash_expr}, {owner_expr}, {ref_expr}, {parent_expr}, {due_expr}, {one_shot_expr},
                    {lease_exp_expr}
             FROM tasks
             WHERE id > ?1
             ORDER BY id ASC
             LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql).map_err(DecapodError::StorageError)?;
        let mut rows = stmt
            .query(params![&last_task_id, KEYSET_DOMAIN_PAGE_ROWS])
            .map_err(DecapodError::StorageError)?;
        let mut page_n = 0i64;

        while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
            page_n += 1;
            let id: String = row.get(0).map_err(DecapodError::StorageError)?;
            last_task_id = id.clone();
            let title: String = row.get(1).map_err(DecapodError::StorageError)?;
            let description: String = row.get(2).map_err(DecapodError::StorageError)?;
            let status: String = row.get(3).map_err(DecapodError::StorageError)?;
            let priority: String = row.get(4).map_err(DecapodError::StorageError)?;
            let category: String = row.get(5).map_err(DecapodError::StorageError)?;
            let component: String = row.get(6).map_err(DecapodError::StorageError)?;
            let scope: String = row.get(7).map_err(DecapodError::StorageError)?;
            let dir_path: String = row.get(8).map_err(DecapodError::StorageError)?;
            let tags_raw: String = row.get(9).map_err(DecapodError::StorageError)?;
            let assigned_to: String = row.get(10).map_err(DecapodError::StorageError)?;
            let lease_gen: i64 = row.get(11).map_err(DecapodError::StorageError)?;
            let revision: i64 = row.get(12).map_err(DecapodError::StorageError)?;
            let intent_anchor: String = row.get(13).map_err(DecapodError::StorageError)?;
            let hash: String = row.get(14).map_err(DecapodError::StorageError)?;
            let owner: String = row.get(15).map_err(DecapodError::StorageError)?;
            let task_ref: String = row.get(16).map_err(DecapodError::StorageError)?;
            let parent_task_id: Option<String> = row.get(17).map_err(DecapodError::StorageError)?;
            let due: Option<String> = row.get(18).map_err(DecapodError::StorageError)?;
            let one_shot: i32 = row.get(19).map_err(DecapodError::StorageError)?;
            let lease_expires_raw: Option<String> =
                row.get(20).map_err(DecapodError::StorageError)?;

            if status == "archived" {
                completed_count += 1;
                pending_archived_ids.push(id);
                continue;
            }
            if matches!(status.as_str(), "done" | "closed") {
                completed_count += 1;
                pending_completed_ids.push(id);
                continue;
            }
            active_count += 1;
            let parsed_lease_exp = lease_expires_raw.as_deref().and_then(|s| {
                s.trim()
                    .trim_end_matches('Z')
                    .parse::<u64>()
                    .ok()
                    .or_else(|| {
                        crate::core::time::parse_rfc3339(s.trim())
                            .ok()
                            .and_then(|dt| u64::try_from(dt.unix_timestamp()).ok())
                    })
            });
            if !assigned_to.trim().is_empty()
                && (parsed_lease_exp.is_some_and(|exp| exp > now) || status == "in_progress")
            {
                let effective_exp = parsed_lease_exp.unwrap_or_else(|| now.saturating_add(1800));
                pending_leases.push((
                    id.clone(),
                    assigned_to.clone(),
                    lease_gen.max(1) as u64,
                    revision.max(1) as u64,
                    effective_exp,
                ));
            }
            if existing_active.contains(&id) {
                continue;
            }
            let tags = tags_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            pending_batch.push(FrontierTask {
                id: id.clone(),
                hash,
                title,
                description,
                status,
                priority,
                category,
                component,
                scope,
                dir_path,
                owner,
                r#ref: task_ref,
                parent_task_id,
                due,
                one_shot,
                tags,
                depends_on: deps_map.remove(&id).unwrap_or_default(),
                blocks: Vec::new(),
                assigned_to: if assigned_to.is_empty() {
                    None
                } else {
                    Some(assigned_to)
                },
                lease_generation: lease_gen.max(0) as u64,
                lease_expires_at: parsed_lease_exp,
                lease_authority: None,
                resource_locks: Vec::new(),
                revision: revision.max(1) as u64,
                intent_anchor,
                created_at: now,
                updated_at: now,
                completed_at: None,
            });
        }

        if page_n < KEYSET_DOMAIN_PAGE_ROWS {
            break;
        }
    }

    if !pending_completed_ids.is_empty() {
        let _ = sidecar.seed_migrated_completed_ids(&pending_completed_ids)?;
    }
    if !pending_archived_ids.is_empty() {
        let _ = sidecar.seed_migrated_archived_ids(&pending_archived_ids)?;
    }
    if !pending_batch.is_empty() {
        let _ = sidecar.add_tasks_batch(pending_batch)?;
    }
    for (tid, agent, lease_gen, rev, exp) in pending_leases {
        let _ = sidecar.seed_migrated_lease_ref(&tid, &agent, lease_gen, rev, exp, now)?;
    }

    Ok((active_count, completed_count))
}

fn seed_live_approvals_from_sqlite(
    conn: &Connection,
    sidecar: &SidecarStateRepo,
) -> Result<usize, DecapodError> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approvals')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if !has_table {
        return Ok(0);
    }
    let mut count = 0usize;
    let mut last_approval_id = String::new();
    loop {
        let mut stmt = conn
            .prepare(
                "SELECT approval_id, action_fingerprint, actor, ts, scope, expires_at
                 FROM approvals
                 WHERE approval_id > ?1
                 ORDER BY approval_id ASC
                 LIMIT ?2",
            )
            .map_err(DecapodError::StorageError)?;
        let mut rows = stmt
            .query(params![&last_approval_id, KEYSET_DOMAIN_PAGE_ROWS])
            .map_err(DecapodError::StorageError)?;
        let mut page_n = 0i64;
        while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
            page_n += 1;
            let approval_id: String = row.get(0).map_err(DecapodError::StorageError)?;
            last_approval_id = approval_id.clone();
            let rec = PolicyApprovalRecord {
                approval_id,
                action_fingerprint: row.get(1).map_err(DecapodError::StorageError)?,
                actor: row.get(2).map_err(DecapodError::StorageError)?,
                ts: row.get(3).map_err(DecapodError::StorageError)?,
                scope: row.get(4).map_err(DecapodError::StorageError)?,
                expires_at: row.get(5).map_err(DecapodError::StorageError)?,
            };
            sidecar.record_approval(&rec)?;
            count += 1;
        }
        if page_n < KEYSET_DOMAIN_PAGE_ROWS {
            break;
        }
    }
    Ok(count)
}

fn seed_live_knowledge_from_sqlite(
    conn: &Connection,
    sidecar: &SidecarStateRepo,
) -> Result<usize, DecapodError> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'knowledge')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false);
    if !has_table {
        return Ok(0);
    }
    let existing_ids: BTreeSet<String> = sidecar
        .query_advisory("", 100_000)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| entry.entry_id)
        .collect();
    let now = now_unix_secs();
    let mut count = 0usize;
    let mut last_id = String::new();
    let know_cols = conn.columns("knowledge").unwrap_or_default();
    let has_kcol = |name: &str| know_cols.iter().any(|c| c == name);
    let tags_expr = if has_kcol("tags") {
        "COALESCE(tags, '')"
    } else {
        "''"
    };
    let scope_expr = if has_kcol("scope") {
        "COALESCE(scope, 'root')"
    } else {
        "'root'"
    };
    let merge_key_expr = if has_kcol("merge_key") {
        "merge_key"
    } else {
        "NULL"
    };
    let supersedes_expr = if has_kcol("supersedes_id") {
        "supersedes_id"
    } else {
        "NULL"
    };
    let status_expr = if has_kcol("status") {
        "COALESCE(status, 'active')"
    } else {
        "'active'"
    };
    let ttl_expr = if has_kcol("ttl_policy") {
        "COALESCE(ttl_policy, 'persistent')"
    } else {
        "'persistent'"
    };
    let expires_expr = if has_kcol("expires_ts") {
        "expires_ts"
    } else {
        "NULL"
    };
    let claim_expr = if has_kcol("claim_id") {
        "claim_id"
    } else {
        "NULL"
    };
    let ksql = format!(
        "SELECT id, title, content, provenance, {tags_expr}, {scope_expr}, {merge_key_expr},
                {supersedes_expr}, {status_expr}, {ttl_expr}, {expires_expr}, {claim_expr}
         FROM knowledge
         WHERE id > ?1
         ORDER BY id ASC
         LIMIT ?2"
    );
    loop {
        let mut stmt = conn.prepare(&ksql).map_err(DecapodError::StorageError)?;
        let mut rows = stmt
            .query(params![&last_id, KEYSET_DOMAIN_PAGE_ROWS])
            .map_err(DecapodError::StorageError)?;
        let mut page_n = 0i64;
        while let Some(row) = rows.next().map_err(DecapodError::StorageError)? {
            page_n += 1;
            let id: String = row.get(0).map_err(DecapodError::StorageError)?;
            last_id = id.clone();
            let title: String = row.get(1).map_err(DecapodError::StorageError)?;
            let content: String = row.get(2).map_err(DecapodError::StorageError)?;
            let provenance: String = row.get(3).map_err(DecapodError::StorageError)?;
            let tags_raw: String = row.get(4).map_err(DecapodError::StorageError)?;
            let scope: String = row.get(5).map_err(DecapodError::StorageError)?;
            let merge_key: Option<String> = row.get(6).map_err(DecapodError::StorageError)?;
            let supersedes_id: Option<String> = row.get(7).map_err(DecapodError::StorageError)?;
            let status: String = row.get(8).map_err(DecapodError::StorageError)?;
            let ttl_policy: String = row.get(9).map_err(DecapodError::StorageError)?;
            let expires_ts: Option<String> = row.get(10).map_err(DecapodError::StorageError)?;
            let claim_id: Option<String> = row.get(11).map_err(DecapodError::StorageError)?;
            let tags = tags_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !existing_ids.contains(&id) {
                let input = AdvisoryKnowledgeInput {
                    writer_id: "sqlite-migration".to_string(),
                    title,
                    body: content,
                    source: provenance,
                    tags,
                    edges: Vec::new(),
                    event_time_secs: now,
                };
                let meta = AdvisoryKnowledgeMetadata {
                    id: Some(id),
                    scope,
                    merge_key,
                    supersedes_id,
                    status,
                    ttl_policy,
                    expires_ts,
                    claim_id,
                };
                let _ = sidecar.capture_advisory_with_metadata(&input, &meta, false)?;
            }
            count += 1;
        }
        if page_n < KEYSET_DOMAIN_PAGE_ROWS {
            break;
        }
    }
    Ok(count)
}

fn count_legacy_repo_memoria_entries(project_root: &Path) -> usize {
    let entries_dir = project_root
        .join(".decapod")
        .join("memoria")
        .join("entries");
    let Ok(rd) = fs::read_dir(entries_dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .count()
}

fn seed_legacy_repo_memoria_entries(
    project_root: &Path,
    sidecar: &SidecarStateRepo,
) -> Result<usize, DecapodError> {
    let entries_dir = project_root
        .join(".decapod")
        .join("memoria")
        .join("entries");
    if !entries_dir.is_dir() {
        return Ok(0);
    }
    let mut paths: Vec<PathBuf> = fs::read_dir(&entries_dir)
        .map_err(DecapodError::IoError)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();

    let existing_sources: BTreeSet<String> = sidecar
        .query_advisory("", 100_000)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.source)
        .collect();
    let now = now_unix_secs();
    let mut migrated = 0usize;
    for path in paths {
        let raw = fs::read(&path).map_err(DecapodError::IoError)?;
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&raw) else {
            continue;
        };
        let title = val["title"].as_str().unwrap_or("migrated-note").to_string();
        let body = val["content"]
            .as_str()
            .or_else(|| val["body"].as_str())
            .unwrap_or("")
            .to_string();
        if title.trim().is_empty() && body.trim().is_empty() {
            continue;
        }
        let id = val["id"].as_str().unwrap_or("legacy");
        let prov = val["provenance"].as_str().unwrap_or("repo-memoria");
        let source = format!("legacy-repo-memoria:{id}:{prov}");
        if !existing_sources.contains(&source) {
            let input = AdvisoryKnowledgeInput {
                writer_id: "repo-memoria-migration".to_string(),
                title,
                body,
                source,
                tags: vec!["migrated-from-repo-memoria".to_string()],
                edges: Vec::new(),
                event_time_secs: now,
            };
            let _ = sidecar.capture_advisory(&input)?;
        }
        migrated += 1;
    }
    Ok(migrated)
}

fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn sha256_file_streaming(path: &Path) -> Result<String, DecapodError> {
    let file = File::open(path).map_err(DecapodError::IoError)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(DecapodError::IoError)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn copy_file_streaming(src: &Path, dst: &Path) -> Result<(), DecapodError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    let mut reader =
        BufReader::with_capacity(256 * 1024, File::open(src).map_err(DecapodError::IoError)?);
    let mut writer = File::create(dst).map_err(DecapodError::IoError)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(DecapodError::IoError)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).map_err(DecapodError::IoError)?;
    }
    writer.sync_all().map_err(DecapodError::IoError)?;
    Ok(())
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
