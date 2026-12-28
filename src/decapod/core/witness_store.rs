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
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Dedicated host-local SQLite filename under `<decapod_data_root>/witnesses.db`.
pub const WITNESS_DB_NAME: &str = "witnesses.db";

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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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

    fn ensure_initialized(&self) -> Result<(), DecapodError> {
        if let Some(parent) = self.witness_db_path.parent() {
            fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let conn = self.connect()?;
        conn.execute_batch(ACTION_WITNESSES_SCHEMA)
            .map_err(DecapodError::StorageError)?;
        Ok(())
    }

    fn connect(&self) -> Result<Connection, DecapodError> {
        let conn = Connection::open(&self.witness_db_path).map_err(DecapodError::StorageError)?;
        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA busy_timeout = 5000;",
        );
        Ok(conn)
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
        let dest_conn = self.connect()?;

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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
        let conn = self.connect()?;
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
