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
";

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

    /// Open the Plane 4 host-local witness store for `store_root`, enforcing strict
    /// isolation (never opening `decapod.db`) when `[repo] backend = "state"`.
    pub fn open_for_store(store_root: &Path) -> Result<Self, DecapodError> {
        crate::core::state_runtime::open_witness_store_for_store(store_root)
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
        let conn = Connection::open(legacy_path).map_err(DecapodError::StorageError)?;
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
        let conn = Connection::open(legacy_path).map_err(DecapodError::StorageError)?;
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
    /// `decapod.db::request_dedupe` table into this host-local `witnesses.db`
    /// without modifying or deleting the source SQLite database.
    pub fn migrate_from_legacy_db(
        &self,
        legacy_db_path: &Path,
    ) -> Result<WitnessMigrationReport, DecapodError> {
        let mut report = WitnessMigrationReport::default();
        if !legacy_db_path.exists() {
            return Ok(report);
        }
        let legacy_conn = Connection::open(legacy_db_path).map_err(DecapodError::StorageError)?;
        let has_table: bool = legacy_conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'request_dedupe')",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if !has_table {
            return Ok(report);
        }
        const PAGE_SIZE: i64 = 512;
        // `request_dedupe` is `WITHOUT ROWID` with `PRIMARY KEY (request_id)`;
        // keyset-paginate on `request_id` directly so it runs in O(N) over the
        // primary B-tree index without exceeding Dactyl's `max_rows` query budget.
        let mut last_request_id = String::new();
        let dest_conn = self.connect()?;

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
                for (req_id, payload_hash, status, commit_marker, envelope_json, created_at) in page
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
