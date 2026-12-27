//! Unified durable managed resource & ownership ledger (#2034, #2035).
//!
//! Tracks linked worktrees, standalone clones, task-scoped build scratch
//! directories, containers, container images, volumes, and VM disks with
//! monotonic generation fencing, directory identity `(dev, ino, birth, xattr)`,
//! authenticated merge evidence, and immutable reclaim receipts.
//!
//! Storage boundary:
//! - Local mode persists ledger records into `events::WORKSPACE_LIFECYCLE`
//!   inside `.decapod/data/decapod.db` and projects the latest generation per
//!   `resource_id`.
//! - Cloud mode persists non-secret machine-local records under
//!   `<machine_config_dir>/cloud-workspaces/<repo_hash>/ledger/` and NEVER
//!   creates or touches `.decapod/data/decapod.db`.

use crate::core::error::DecapodError;
use crate::core::workspace_lifecycle::{
    self, DirectoryIdentity, cloud_lifecycle_dir, is_cloud_workspace_root, is_state_workspace_root,
};
use crate::core::{db, events, fs_permissions, time};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const LEDGER_SCHEMA_VERSION: u16 = 1;
pub const LEDGER_EVENT_TYPE: &str = "workspace.ledger.record";

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Cargo,
    SwiftPm,
    Xcode,
    Js,
    Bazel,
    CiTmp,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ManagedResourceKind {
    LinkedWorktree,
    StandaloneClone,
    BuildScratch { tool: ToolKind },
    Container,
    ContainerImage,
    ContainerVolume,
    VmDisk,
}

impl ManagedResourceKind {
    pub fn is_checkout(&self) -> bool {
        matches!(self, Self::LinkedWorktree | Self::StandaloneClone)
    }

    pub fn is_build_scratch(&self) -> bool {
        matches!(self, Self::BuildScratch { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationMode {
    #[default]
    Auto,
    LinkedWorktree,
    StandaloneClone,
    ReflinkClone,
    TrustedAlternates,
    SparseWorktree,
}

impl IsolationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LinkedWorktree => "linked_worktree",
            Self::StandaloneClone => "standalone_clone",
            Self::ReflinkClone => "reflink_clone",
            Self::TrustedAlternates => "trusted_alternates",
            Self::SparseWorktree => "sparse_worktree",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResourceIdentity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inode: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_nanos: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xattr_nonce: Option<String>,
}

impl From<DirectoryIdentity> for ResourceIdentity {
    fn from(id: DirectoryIdentity) -> Self {
        Self {
            device: Some(id.device),
            inode: Some(id.inode),
            created_nanos: id.created_nanos,
            xattr_nonce: id.xattr_nonce,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResourceOwner {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workstream_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_custody_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedResourceState {
    Active,
    MergedObserved,
    CustodyReconciled,
    ReclaimEligible,
    Reclaimed,
    Blocked,
    LegacyUnverified,
}

impl ManagedResourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::MergedObserved => "merged_observed",
            Self::CustodyReconciled => "custody_reconciled",
            Self::ReclaimEligible => "reclaim_eligible",
            Self::Reclaimed => "reclaimed",
            Self::Blocked => "blocked",
            Self::LegacyUnverified => "legacy_unverified",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Reclaimed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    MergeCommit,
    Squash,
    Rebase,
    FastForward,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeEvidence {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    pub head_oid: String,
    pub base_branch: String,
    pub base_oid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit_oid: Option<String>,
    pub strategy: MergeStrategy,
    pub patch_equivalence: bool,
    pub observed_at: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forge_observation_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReclaimReceipt {
    pub receipt_id: String,
    pub reclaimed_at: String,
    pub reason: String,
    pub physical_bytes_reclaimed: u64,
    pub apparent_bytes_reclaimed: u64,
    pub actor: String,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_evidence: Option<MergeEvidence>,
    /// Dactyl 0.24.0 (`#164`) digest-bound cleanup effect receipt (privacy-sanitized).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_effect_receipt: Option<memoria_core::data_handler::CleanupEffectReceipt>,
    /// Privacy-safe reclaim summary compatible with Propodus `#299` `workspace_retirement_summary_safe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sanitized_summary: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedResourceRecord {
    pub schema_version: u16,
    pub resource_id: String,
    pub invocation_id: String,
    pub generation: u64,
    pub kind: ManagedResourceKind,
    pub isolation_mode: IsolationMode,
    pub canonical_path: PathBuf,
    pub identity: ResourceIdentity,
    pub owner: ResourceOwner,
    pub state: ManagedResourceState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_evidence: Option<MergeEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reclaim_receipt: Option<ReclaimReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_runtime: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TransitionPayload {
    pub merge_evidence: Option<MergeEvidence>,
    pub reclaim_receipt: Option<ReclaimReceipt>,
    pub blocked_reason: Option<String>,
    pub cloud_custody_id: Option<String>,
    pub pr_number: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LedgerEventEnvelope {
    event_type: String,
    event_id: String,
    ts: String,
    record: ManagedResourceRecord,
}

fn ledger_err(code: &str, detail: impl AsRef<str>) -> DecapodError {
    DecapodError::ValidationError(format!("{code}: {}", detail.as_ref()))
}

pub fn canonical_repo_id(repo_root: &Path) -> String {
    if let Ok(id) = crate::core::repo_identity::resolve_repository_identity(repo_root)
        && !id.canonical_name.trim().is_empty()
    {
        return id.canonical_name;
    }
    let canonical = repo_root
        .canonicalize()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let digest = format!(
        "{:x}",
        Sha256::digest(canonical.as_os_str().as_encoded_bytes())
    );
    format!("local:{}", &digest[..16])
}

pub fn deterministic_resource_id(kind: &ManagedResourceKind, canonical_path: &Path) -> String {
    let mut hasher = Sha256::new();
    let kind_json = serde_json::to_string(kind).unwrap_or_default();
    hasher.update(kind_json.as_bytes());
    hasher.update([0u8]);
    hasher.update(canonical_path.as_os_str().as_encoded_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("res_{}", &digest[..24])
}

pub fn cloud_ledger_dir(repo_root: &Path) -> Result<PathBuf, DecapodError> {
    Ok(cloud_lifecycle_dir(repo_root)?.join("ledger"))
}

fn cloud_record_file(repo_root: &Path, resource_id: &str) -> Result<PathBuf, DecapodError> {
    let digest = format!("{:x}", Sha256::digest(resource_id.as_bytes()));
    Ok(cloud_ledger_dir(repo_root)?.join(format!("{}.json", &digest[..32])))
}

fn cloud_receipt_file(repo_root: &Path, receipt_id: &str) -> Result<PathBuf, DecapodError> {
    let safe = receipt_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect::<String>();
    Ok(cloud_ledger_dir(repo_root)?
        .join("receipts")
        .join(format!("{safe}.receipt.json")))
}

const LEDGER_CUSTODY_KIND: &str = "ledger_record";

fn persist_record(repo_root: &Path, record: &ManagedResourceRecord) -> Result<(), DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let root = main_repo.canonicalize().unwrap_or(main_repo);
    if is_cloud_workspace_root(&root) {
        let dir = cloud_ledger_dir(&root)?;
        fs_permissions::ensure_private_dir(&dir)?;
        let path = cloud_record_file(&root, &record.resource_id)?;
        let bytes = serde_json::to_vec_pretty(record)
            .map_err(|e| ledger_err("WORKSPACE_LEDGER_SERIALIZE", e.to_string()))?;
        fs_permissions::write_private(&path, bytes).map_err(DecapodError::IoError)?;
        if let Some(receipt) = record.reclaim_receipt.as_ref() {
            let receipt_dir = dir.join("receipts");
            fs_permissions::ensure_private_dir(&receipt_dir)?;
            let receipt_path = cloud_receipt_file(&root, &receipt.receipt_id)?;
            if !receipt_path.exists() {
                let receipt_bytes = serde_json::to_vec_pretty(receipt)
                    .map_err(|e| ledger_err("WORKSPACE_LEDGER_SERIALIZE", e.to_string()))?;
                fs_permissions::write_private(&receipt_path, receipt_bytes)
                    .map_err(DecapodError::IoError)?;
            }
        }
        return Ok(());
    }
    if is_state_workspace_root(&root) {
        let store_root = root.join(".decapod/data");
        let ws = crate::core::witness_store::HostWitnessStore::open_for_store(&store_root)?;
        if record.state == ManagedResourceState::Reclaimed {
            // Prune reclaimed workspace custody rows so idle rows in witnesses.db scale
            // O(concurrent work), never O(historical workspaces) (#2648).
            let _ = ws.remove_workspace_custody(LEDGER_CUSTODY_KIND, &record.resource_id)?;
        } else {
            let encoded = serde_json::to_string(record)
                .map_err(|e| ledger_err("WORKSPACE_LEDGER_SERIALIZE", e.to_string()))?;
            ws.upsert_workspace_custody(LEDGER_CUSTODY_KIND, &record.resource_id, &encoded)?;
        }
        return Ok(());
    }

    let envelope = LedgerEventEnvelope {
        event_type: LEDGER_EVENT_TYPE.to_string(),
        event_id: crate::core::ulid::new_ulid(),
        ts: time::now_epoch_z(),
        record: record.clone(),
    };
    let payload = serde_json::to_value(&envelope)
        .map_err(|e| ledger_err("WORKSPACE_LEDGER_SERIALIZE", e.to_string()))?;
    events::append(
        &root.join(".decapod/data"),
        events::WORKSPACE_LIFECYCLE,
        &payload,
    )?;
    Ok(())
}

/// Project all latest-generation managed resource records for a repository.
/// Read-only: never creates `.decapod/data/decapod.db` when missing or in Cloud mode.
pub fn list_resources(repo_root: &Path) -> Result<Vec<ManagedResourceRecord>, DecapodError> {
    list_resources_for_backend(repo_root, false)
}

pub(crate) fn list_resources_for_backend(
    repo_root: &Path,
    cloud_mode: bool,
) -> Result<Vec<ManagedResourceRecord>, DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let root = main_repo.canonicalize().unwrap_or(main_repo);
    if cloud_mode || is_cloud_workspace_root(&root) {
        let dir = cloud_ledger_dir(&root)?;
        match fs::symlink_metadata(&dir) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(ledger_err(
                    "WORKSPACE_LEDGER_UNAVAILABLE",
                    format!(
                        "Cloud workspace ledger is not an owned directory: {}",
                        dir.display()
                    ),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(DecapodError::IoError(error)),
        }
        let mut records = BTreeMap::<String, ManagedResourceRecord>::new();
        for entry in fs::read_dir(&dir).map_err(DecapodError::IoError)? {
            let entry = entry.map_err(DecapodError::IoError)?;
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                continue;
            }
            if !entry.file_type().map_err(DecapodError::IoError)?.is_file() {
                return Err(ledger_err(
                    "WORKSPACE_LEDGER_UNAVAILABLE",
                    format!(
                        "Cloud ledger record is not a regular file: {}",
                        path.display()
                    ),
                ));
            }
            let bytes = fs::read(&path).map_err(DecapodError::IoError)?;
            let record: ManagedResourceRecord = serde_json::from_slice(&bytes).map_err(|e| {
                ledger_err(
                    "WORKSPACE_LEDGER_CORRUPT",
                    format!("unreadable ledger record {}: {e}", path.display()),
                )
            })?;
            match records.get(&record.resource_id) {
                Some(existing) if existing.generation > record.generation => {}
                _ => {
                    records.insert(record.resource_id.clone(), record);
                }
            }
        }
        return Ok(records.into_values().collect());
    }
    if is_state_workspace_root(&root) {
        let store_root = root.join(".decapod/data");
        let db_path = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        let Some(ws) =
            crate::core::witness_store::HostWitnessStore::open_isolated_if_exists(&db_path)?
        else {
            return Ok(Vec::new());
        };
        let mut records = BTreeMap::<String, ManagedResourceRecord>::new();
        for row in ws.list_workspace_custody_by_kind(LEDGER_CUSTODY_KIND)? {
            let record: ManagedResourceRecord =
                serde_json::from_str(&row.payload_json).map_err(|e| {
                    ledger_err(
                        "WORKSPACE_LEDGER_CORRUPT",
                        format!(
                            "unreadable host custody ledger record {}: {e}",
                            row.custody_key
                        ),
                    )
                })?;
            match records.get(&record.resource_id) {
                Some(existing) if existing.generation > record.generation => {}
                _ => {
                    records.insert(record.resource_id.clone(), record);
                }
            }
        }
        return Ok(records.into_values().collect());
    }

    let db_path = events::canonical_db_path(&root.join(".decapod/data"));
    match fs::symlink_metadata(&db_path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(ledger_err(
                "WORKSPACE_LEDGER_UNAVAILABLE",
                format!(
                    "Local workspace ledger is not a regular file: {}",
                    db_path.display()
                ),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(DecapodError::IoError(error)),
    }
    let conn = db::db_connect_for_validate(&db_path.to_string_lossy())?;
    if !conn.has_table("events")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
         FROM events
         WHERE stream = ?1 AND event_type = ?2
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(
        db::params![events::WORKSPACE_LIFECYCLE, LEDGER_EVENT_TYPE],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        },
    )?;

    let mut latest = BTreeMap::<String, ManagedResourceRecord>::new();
    for row in rows {
        let (event_id, ts, event_type, actor, subject_kind, subject_id, raw) = row?;
        let value = events::reconstruct_stored_payload(
            events::WORKSPACE_LIFECYCLE,
            &event_id,
            &ts,
            &event_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw,
        )
        .map_err(|error| {
            ledger_err(
                "WORKSPACE_LEDGER_CORRUPT",
                format!("could not read workspace lifecycle event {event_id}: {error}"),
            )
        })?;
        let envelope = serde_json::from_value::<LedgerEventEnvelope>(value).map_err(|error| {
            ledger_err(
                "WORKSPACE_LEDGER_CORRUPT",
                format!("could not decode workspace lifecycle event {event_id}: {error}"),
            )
        })?;
        let rec = envelope.record;
        match latest.get(&rec.resource_id) {
            Some(existing) if existing.generation > rec.generation => {}
            _ => {
                latest.insert(rec.resource_id.clone(), rec);
            }
        }
    }
    Ok(latest.into_values().collect())
}

pub fn get_resource(
    repo_root: &Path,
    resource_id: &str,
) -> Result<Option<ManagedResourceRecord>, DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let root = main_repo.canonicalize().unwrap_or(main_repo);
    if is_cloud_workspace_root(&root) {
        let path = cloud_record_file(&root, resource_id)?;
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).map_err(DecapodError::IoError)?;
        let record: ManagedResourceRecord = serde_json::from_slice(&bytes).map_err(|e| {
            ledger_err(
                "WORKSPACE_LEDGER_CORRUPT",
                format!("unreadable ledger record {}: {e}", path.display()),
            )
        })?;
        return Ok(Some(record));
    }
    if is_state_workspace_root(&root) {
        let store_root = root.join(".decapod/data");
        let db_path = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        let Some(ws) =
            crate::core::witness_store::HostWitnessStore::open_isolated_if_exists(&db_path)?
        else {
            return Ok(None);
        };
        let Some(row) = ws.get_workspace_custody(LEDGER_CUSTODY_KIND, resource_id)? else {
            return Ok(None);
        };
        let record: ManagedResourceRecord =
            serde_json::from_str(&row.payload_json).map_err(|e| {
                ledger_err(
                    "WORKSPACE_LEDGER_CORRUPT",
                    format!("unreadable host custody ledger record {resource_id}: {e}"),
                )
            })?;
        return Ok(Some(record));
    }
    Ok(list_resources(&root)?
        .into_iter()
        .find(|r| r.resource_id == resource_id))
}

pub fn find_by_path(
    repo_root: &Path,
    path: &Path,
) -> Result<Option<ManagedResourceRecord>, DecapodError> {
    let normalized = normalize_path(path);
    let mut best: Option<ManagedResourceRecord> = None;
    for rec in list_resources(repo_root)? {
        if normalize_path(&rec.canonical_path) == normalized {
            let replace = best
                .as_ref()
                .is_none_or(|b| rec.generation >= b.generation && rec.updated_at >= b.updated_at);
            if replace {
                best = Some(rec);
            }
        }
    }
    Ok(best)
}

fn normalize_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Register a newly created managed resource into the ledger (generation = 1, or
/// monotonic bump if re-registering an active same-id resource).
pub fn register_resource(
    repo_root: &Path,
    mut record: ManagedResourceRecord,
) -> Result<ManagedResourceRecord, DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let _lease = workspace_lifecycle::acquire_named_lease(
        &main_repo,
        &format!("ledger:{}", record.resource_id),
    )?;

    let now = time::now_epoch_z();
    if record.schema_version == 0 {
        record.schema_version = LEDGER_SCHEMA_VERSION;
    }
    if record.resource_id.trim().is_empty() {
        record.resource_id = deterministic_resource_id(&record.kind, &record.canonical_path);
    }
    if record.invocation_id.trim().is_empty() {
        record.invocation_id = crate::core::ulid::new_ulid();
    }
    if record.created_at.is_empty() {
        record.created_at = now.clone();
    }
    record.updated_at = now;

    if let Some(existing) = get_resource(&main_repo, &record.resource_id)? {
        if existing.reclaim_receipt.is_some()
            && existing.state == ManagedResourceState::Reclaimed
            && record.reclaim_receipt.is_none()
        {
            // A recycled path after clean reclamation starts a brand-new invocation
            // with a strictly higher generation fence, preserving monotonic ordering.
            record.generation = existing.generation.saturating_add(1);
        } else {
            record.generation = existing.generation.saturating_add(1);
        }
    } else if record.generation == 0 {
        record.generation = 1;
    }

    persist_record(&main_repo, &record)?;
    Ok(record)
}

/// Perform a generation-fenced durable state transition on a managed resource.
///
/// Enforces:
/// - Exact generation match (`expected_generation == current.generation`)
/// - Valid lifecycle edges (`Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible -> Reclaimed`,
///   plus `Blocked` transitions and recovery from `Blocked`)
/// - Immutable `reclaim_receipt` once `Reclaimed`
pub fn transition_state(
    repo_root: &Path,
    resource_id: &str,
    expected_generation: u64,
    next_state: ManagedResourceState,
    payload: TransitionPayload,
) -> Result<ManagedResourceRecord, DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let _lease =
        workspace_lifecycle::acquire_named_lease(&main_repo, &format!("ledger:{resource_id}"))?;

    let mut current = get_resource(&main_repo, resource_id)?.ok_or_else(|| {
        ledger_err(
            "WORKSPACE_LEDGER_NOT_FOUND",
            format!("managed resource {resource_id:?} not found"),
        )
    })?;

    if current.generation != expected_generation {
        return Err(ledger_err(
            "WORKSPACE_LEDGER_GENERATION_CONFLICT",
            format!(
                "stale generation fence for {resource_id}: expected {expected_generation}, current {}",
                current.generation
            ),
        ));
    }

    if current.state == ManagedResourceState::Reclaimed || current.reclaim_receipt.is_some() {
        return Err(ledger_err(
            "WORKSPACE_LEDGER_RECEIPT_IMMUTABLE",
            format!("reclaim receipt for {resource_id} is immutable once reclaimed"),
        ));
    }

    if !is_valid_transition(current.state, next_state, &current.kind) {
        return Err(ledger_err(
            "WORKSPACE_LEDGER_INVALID_TRANSITION",
            format!(
                "invalid transition {:?} -> {:?} for {:?}",
                current.state, next_state, current.kind
            ),
        ));
    }

    if next_state == ManagedResourceState::Reclaimed && payload.reclaim_receipt.is_none() {
        return Err(ledger_err(
            "WORKSPACE_LEDGER_RECEIPT_REQUIRED",
            format!(
                "transition to Reclaimed for {resource_id} requires an immutable reclaim_receipt"
            ),
        ));
    }

    current.generation = current.generation.saturating_add(1);
    current.state = next_state;
    current.updated_at = time::now_epoch_z();
    if let Some(evidence) = payload.merge_evidence {
        current.merge_evidence = Some(evidence);
    }
    if let Some(mut receipt) = payload.reclaim_receipt {
        receipt.generation = current.generation;
        current.reclaim_receipt = Some(receipt);
    }
    if next_state == ManagedResourceState::Blocked {
        current.blocked_reason = payload.blocked_reason;
    } else if next_state != ManagedResourceState::LegacyUnverified {
        current.blocked_reason = None;
    }
    if let Some(custody_id) = payload.cloud_custody_id {
        current.owner.cloud_custody_id = Some(custody_id);
    }
    if let Some(pr_number) = payload.pr_number {
        current.owner.pr_number = Some(pr_number);
    }

    persist_record(&main_repo, &current)?;
    Ok(current)
}

fn is_valid_transition(
    from: ManagedResourceState,
    to: ManagedResourceState,
    kind: &ManagedResourceKind,
) -> bool {
    use ManagedResourceState::*;
    if from == to && from != Reclaimed {
        return true;
    }
    match (from, to) {
        // Primary fenced checkout pipeline:
        // Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible -> Reclaimed
        (Active, MergedObserved) => true,
        (MergedObserved, CustodyReconciled) => true,
        (CustodyReconciled, ReclaimEligible) => true,
        (ReclaimEligible, Reclaimed) => true,
        // Build scratch and runtime artifacts can become ReclaimEligible directly
        // once their owning process/run ends without waiting for PR merge.
        (Active, ReclaimEligible) if !kind.is_checkout() => true,
        // Any non-terminal state may become Blocked when a safety gate triggers.
        (Active | MergedObserved | CustodyReconciled | ReclaimEligible, Blocked) => true,
        // Blocked may re-enter evaluation once the blocker resolves.
        (Blocked, Active | MergedObserved | CustodyReconciled | ReclaimEligible) => true,
        // LegacyUnverified never silently becomes Reclaimed without explicit operator adoption.
        (LegacyUnverified, Blocked) => true,
        _ => false,
    }
}

/// Re-verify that a filesystem-backed resource still matches its recorded
/// `(dev, ino, created_nanos / xattr_nonce)` and is not a symlink escape.
pub fn verify_record_identity(record: &ManagedResourceRecord) -> Result<(), DecapodError> {
    let path = &record.canonical_path;
    let meta = fs::symlink_metadata(path).map_err(|e| {
        ledger_err(
            "WORKSPACE_IDENTITY_UNAVAILABLE",
            format!("cannot stat {}: {e}", path.display()),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(ledger_err(
            "WORKSPACE_SYMLINK_ESCAPE",
            format!("managed resource path {} is a symlink", path.display()),
        ));
    }
    if !meta.is_dir() {
        return Err(ledger_err(
            "WORKSPACE_IDENTITY_MISMATCH",
            format!(
                "managed resource path {} is not a directory",
                path.display()
            ),
        ));
    }
    let observed = workspace_lifecycle::inspect_directory_identity(path)?;
    if let Some(expected_dev) = record.identity.device
        && observed.device != expected_dev
    {
        return Err(ledger_err(
            "WORKSPACE_IDENTITY_MISMATCH",
            format!(
                "device mismatch on {}: expected {expected_dev}, observed {}",
                path.display(),
                observed.device
            ),
        ));
    }
    if let Some(expected_ino) = record.identity.inode
        && observed.inode != expected_ino
    {
        return Err(ledger_err(
            "WORKSPACE_IDENTITY_MISMATCH",
            format!(
                "inode mismatch on {}: expected {expected_ino}, observed {}",
                path.display(),
                observed.inode
            ),
        ));
    }
    if let Some(expected_created) = record.identity.created_nanos {
        if observed.created_nanos != Some(expected_created) {
            return Err(ledger_err(
                "WORKSPACE_IDENTITY_MISMATCH",
                format!(
                    "birth timestamp mismatch on {}: expected {expected_created}, observed {:?}",
                    path.display(),
                    observed.created_nanos
                ),
            ));
        }
    } else if let Some(expected_nonce) = record.identity.xattr_nonce.as_deref()
        && observed.xattr_nonce.as_deref() != Some(expected_nonce)
    {
        return Err(ledger_err(
            "WORKSPACE_IDENTITY_MISMATCH",
            format!("xattr generation nonce mismatch on {}", path.display()),
        ));
    }
    Ok(())
}

/// Convenience helper for registering a linked/sparse worktree from `workspace.rs::create_worktree`.
#[allow(clippy::too_many_arguments)]
pub fn register_worktree_resource(
    main_repo: &Path,
    worktree_path: &Path,
    invocation_id: &str,
    identity: DirectoryIdentity,
    isolation_mode: IsolationMode,
    branch: &str,
    base_oid: &str,
    task_id: Option<String>,
    agent_id: Option<String>,
) -> Result<ManagedResourceRecord, DecapodError> {
    register_worktree_resource_with_workstream(
        main_repo,
        worktree_path,
        invocation_id,
        identity,
        isolation_mode,
        branch,
        base_oid,
        task_id,
        agent_id,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn register_worktree_resource_with_workstream(
    main_repo: &Path,
    worktree_path: &Path,
    invocation_id: &str,
    identity: DirectoryIdentity,
    isolation_mode: IsolationMode,
    branch: &str,
    base_oid: &str,
    task_id: Option<String>,
    agent_id: Option<String>,
    workstream_id: Option<String>,
) -> Result<ManagedResourceRecord, DecapodError> {
    let canonical_path = normalize_path(worktree_path);
    let kind = ManagedResourceKind::LinkedWorktree;
    let resource_id = deterministic_resource_id(&kind, &canonical_path);
    let now = time::now_epoch_z();
    let record = ManagedResourceRecord {
        schema_version: LEDGER_SCHEMA_VERSION,
        resource_id,
        invocation_id: invocation_id.to_string(),
        generation: 1,
        kind,
        isolation_mode,
        canonical_path,
        identity: identity.into(),
        owner: ResourceOwner {
            repo_id: canonical_repo_id(main_repo),
            task_id,
            workstream_id,
            branch: Some(branch.to_string()),
            base_oid: Some(base_oid.to_string()),
            pr_number: None,
            cloud_custody_id: None,
            agent_id,
            owner_pid: None,
        },
        state: ManagedResourceState::Active,
        created_at: now.clone(),
        updated_at: now,
        merge_evidence: None,
        reclaim_receipt: None,
        blocked_reason: None,
        runtime_ref: None,
        container_runtime: None,
    };
    register_resource(main_repo, record)
}

/// Convenience helper for registering a standalone/reflink clone from `plugins/container.rs::prepare_workspace_clone`.
#[allow(clippy::too_many_arguments)]
pub fn register_clone_resource(
    main_repo: &Path,
    clone_path: &Path,
    invocation_id: &str,
    identity: DirectoryIdentity,
    isolation_mode: IsolationMode,
    branch: &str,
    base_oid: &str,
    task_id: Option<String>,
    agent_id: Option<String>,
    container_runtime: Option<String>,
) -> Result<ManagedResourceRecord, DecapodError> {
    let canonical_path = normalize_path(clone_path);
    let kind = ManagedResourceKind::StandaloneClone;
    let resource_id = deterministic_resource_id(&kind, &canonical_path);
    let now = time::now_epoch_z();
    let record = ManagedResourceRecord {
        schema_version: LEDGER_SCHEMA_VERSION,
        resource_id,
        invocation_id: invocation_id.to_string(),
        generation: 1,
        kind,
        isolation_mode,
        canonical_path,
        identity: identity.into(),
        owner: ResourceOwner {
            repo_id: canonical_repo_id(main_repo),
            task_id,
            workstream_id: None,
            branch: Some(branch.to_string()),
            base_oid: Some(base_oid.to_string()),
            pr_number: None,
            cloud_custody_id: None,
            agent_id,
            owner_pid: Some(std::process::id()),
        },
        state: ManagedResourceState::Active,
        created_at: now.clone(),
        updated_at: now,
        merge_evidence: None,
        reclaim_receipt: None,
        blocked_reason: None,
        runtime_ref: None,
        container_runtime,
    };
    register_resource(main_repo, record)
}

/// Register a task/run-scoped reproducible build scratch directory (e.g. custom `CARGO_TARGET_DIR`).
pub fn register_build_scratch_resource(
    main_repo: &Path,
    scratch_path: &Path,
    tool: ToolKind,
    task_id: Option<String>,
    invocation_id: Option<String>,
) -> Result<ManagedResourceRecord, DecapodError> {
    let canonical_path = normalize_path(scratch_path);
    let invocation = invocation_id.unwrap_or_else(crate::core::ulid::new_ulid);
    let mut id = workspace_lifecycle::inspect_directory_identity(&canonical_path)?;
    if id.created_nanos.is_none() && id.xattr_nonce.is_none() {
        id.xattr_nonce = workspace_lifecycle::write_directory_nonce(&canonical_path, &invocation);
    }
    let kind = ManagedResourceKind::BuildScratch { tool };
    let resource_id = deterministic_resource_id(&kind, &canonical_path);
    let now = time::now_epoch_z();
    let record = ManagedResourceRecord {
        schema_version: LEDGER_SCHEMA_VERSION,
        resource_id,
        invocation_id: invocation,
        generation: 1,
        kind,
        isolation_mode: IsolationMode::Auto,
        canonical_path,
        identity: id.into(),
        owner: ResourceOwner {
            repo_id: canonical_repo_id(main_repo),
            task_id,
            workstream_id: None,
            branch: None,
            base_oid: None,
            pr_number: None,
            cloud_custody_id: None,
            agent_id: Some(crate::current_agent_id()),
            owner_pid: Some(std::process::id()),
        },
        state: ManagedResourceState::Active,
        created_at: now.clone(),
        updated_at: now,
        merge_evidence: None,
        reclaim_receipt: None,
        blocked_reason: None,
        runtime_ref: None,
        container_runtime: None,
    };
    let saved = register_resource(main_repo, record)?;
    let tag = ownership_tag_for_record(&saved);
    let _ =
        memoria_core::data_handler::write_scratch_ownership_sidecar(&saved.canonical_path, &tag);
    Ok(saved)
}

fn sanitize_dactyl_tag_field(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
        .take(128)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

/// Build a strictly validated Dactyl `0.24.0` [`dactyl_db::OwnershipTag`] for a
/// managed resource record without leaking raw host filesystem paths or secrets.
pub fn ownership_tag_for_record(
    rec: &ManagedResourceRecord,
) -> memoria_core::data_handler::OwnershipTag {
    let repo_id = sanitize_dactyl_tag_field(&rec.owner.repo_id, "repo");
    let task_id = rec
        .owner
        .task_id
        .as_deref()
        .map(|s| sanitize_dactyl_tag_field(s, "task"))
        .unwrap_or_else(|| sanitize_dactyl_tag_field(&rec.resource_id, "task"));
    let agent_id = rec
        .owner
        .agent_id
        .as_deref()
        .map(|s| sanitize_dactyl_tag_field(s, "agent"))
        .unwrap_or_else(|| "decapod".to_string());
    let lease_id = rec
        .owner
        .cloud_custody_id
        .as_deref()
        .map(|s| sanitize_dactyl_tag_field(s, "lease"))
        .unwrap_or_else(|| sanitize_dactyl_tag_field(&rec.invocation_id, "lease"));
    let run_id = sanitize_dactyl_tag_field(&rec.invocation_id, "run");
    let retention_class = match rec.kind {
        ManagedResourceKind::BuildScratch { .. } => {
            memoria_core::data_handler::RetentionClass::BuildCache
        }
        _ => memoria_core::data_handler::RetentionClass::EphemeralScratch,
    };
    memoria_core::data_handler::OwnershipTag {
        repo_id,
        task_id,
        agent_id,
        lease_id,
        run_id,
        owner_scope: memoria_core::data_handler::ResourceOwnerScope::TaskExclusive,
        retention_class,
    }
}

/// Build a privacy-sanitized, digest-bound Dactyl `0.24.0` [`dactyl_db::CleanupEffectReceipt`].
///
/// Never embeds raw host filesystem paths, user prompts, or credentials in `target_id`,
/// `authorized_root`, or `detail`: target identities are hashed opaque IDs (`res_<sha256>`).
#[allow(clippy::too_many_arguments)]
pub fn build_sanitized_cleanup_receipt(
    rec: Option<&ManagedResourceRecord>,
    resource_id: &str,
    backend: memoria_core::data_handler::RunnerBackendKind,
    store_scope: memoria_core::data_handler::RunnerStoreScope,
    target_kind: memoria_core::data_handler::CleanupTargetKind,
    outcome: memoria_core::data_handler::CleanupEffectOutcome,
    reason_code: &str,
    physical_bytes: u64,
    apparent_bytes: u64,
    trigger_observation_digest: Option<String>,
    independent_readback_performed: bool,
    stop_before_delete_verified: Option<bool>,
) -> Result<memoria_core::data_handler::CleanupEffectReceipt, DecapodError> {
    let ownership = rec.map(ownership_tag_for_record).unwrap_or_else(|| {
        memoria_core::data_handler::OwnershipTag {
            repo_id: "repo".to_string(),
            task_id: sanitize_dactyl_tag_field(resource_id, "task"),
            agent_id: sanitize_dactyl_tag_field(&crate::current_agent_id(), "agent"),
            lease_id: sanitize_dactyl_tag_field(resource_id, "lease"),
            run_id: sanitize_dactyl_tag_field(resource_id, "run"),
            owner_scope: memoria_core::data_handler::ResourceOwnerScope::TaskExclusive,
            retention_class: memoria_core::data_handler::RetentionClass::EphemeralScratch,
        }
    });
    let safe_target_id = sanitize_dactyl_tag_field(resource_id, "managed_resource");
    let authorized_root =
        if backend == memoria_core::data_handler::RunnerBackendKind::LocalScratchFs {
            // Privacy-safe opaque scope label (never a raw host filesystem path).
            Some(format!("decapod-managed:{}", ownership.repo_id))
        } else {
            None
        };
    let target = memoria_core::data_handler::CleanupTarget {
        backend,
        store_scope,
        target_kind,
        target_id: safe_target_id,
        ownership,
        authorized_root,
    };
    let pre_state = memoria_core::data_handler::ObservedResourceState {
        exists: true,
        running: Some(false),
        physical_bytes: Some(physical_bytes),
        logical_bytes: Some(apparent_bytes),
        entry_count: None,
        ownership_verified: Some(true),
        store_scope_observed: Some(store_scope),
        mount_summary: None,
    };
    let post_state = memoria_core::data_handler::ObservedResourceState {
        exists: !matches!(
            outcome,
            memoria_core::data_handler::CleanupEffectOutcome::CompletedVerified
                | memoria_core::data_handler::CleanupEffectOutcome::AlreadyAbsentIdempotent
        ),
        running: Some(false),
        physical_bytes: Some(0),
        logical_bytes: Some(0),
        entry_count: Some(0),
        ownership_verified: Some(true),
        store_scope_observed: Some(store_scope),
        mount_summary: None,
    };
    let reclaimed = match outcome {
        memoria_core::data_handler::CleanupEffectOutcome::CompletedVerified => {
            if backend == memoria_core::data_handler::RunnerBackendKind::LocalScratchFs {
                memoria_core::data_handler::ReclaimedBytesReport::host_verified(
                    physical_bytes,
                    Some(apparent_bytes),
                    Some("host_fs_readback_verified".to_string()),
                )
            } else {
                memoria_core::data_handler::ReclaimedBytesReport::guest_trim_only(
                    Some(physical_bytes),
                    Some("container_runtime_retired".to_string()),
                )
            }
        }
        memoria_core::data_handler::CleanupEffectOutcome::AlreadyAbsentIdempotent => {
            memoria_core::data_handler::ReclaimedBytesReport::zero_no_change(Some(
                "already_absent".to_string(),
            ))
        }
        _ => memoria_core::data_handler::ReclaimedBytesReport::unmeasurable(Some(
            sanitize_dactyl_tag_field(reason_code, "cleanup_incomplete"),
        )),
    };
    let safe_reason = sanitize_dactyl_tag_field(reason_code, "reclaimed");
    memoria_core::data_handler::CleanupEffectReceipt::build(
        target,
        outcome,
        Some(safe_reason.clone()),
        Some(format!("reclaim:{safe_reason}")),
        pre_state,
        post_state,
        independent_readback_performed,
        stop_before_delete_verified,
        reclaimed,
        trigger_observation_digest,
        Some(0),
    )
    .map_err(|e| ledger_err("WORKSPACE_CLEANUP_RECEIPT_INVALID", e.to_string()))
}

/// Verify that a string contains no raw host filesystem paths, traversal, or secrets.
pub fn is_privacy_safe_metadata(value: &str) -> bool {
    if value.len() > 256 || value.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return false;
    }
    for forbidden in [
        "/Users/",
        "/home/",
        "/var/",
        "/tmp/",
        "/etc/",
        "/opt/",
        "/root/",
        "/Volumes/",
        "/private/",
        "/mnt/",
        "/srv/",
        "/usr/",
        "/proc/",
        "/dev/",
        "file://",
        "~/",
        "..",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "sk_live_",
        "sk_test_",
        "dpc_at_",
        "dpc_rt_",
        "Bearer ",
        "DPoP ",
        "-----BEGIN ",
    ] {
        if value.contains(forbidden) {
            return false;
        }
    }
    if value.starts_with('/') || value.contains(":\\") || value.starts_with("\\\\") {
        return false;
    }
    true
}

/// Build a privacy-safe reclaim summary object matching Propodus `#299`'s strict
/// `workspace_retirement_summary_safe` allowlist (zero raw host paths, prompts, or secrets).
pub fn sanitized_reclaim_summary(
    receipt: &memoria_core::data_handler::CleanupEffectReceipt,
    reclaim_mode: &str,
    removed_worktree: bool,
    removed_branch: bool,
    removed_metadata: bool,
    remaining_items: u64,
) -> serde_json::Value {
    let outcome = match receipt.outcome {
        memoria_core::data_handler::CleanupEffectOutcome::CompletedVerified
        | memoria_core::data_handler::CleanupEffectOutcome::AlreadyAbsentIdempotent => "reclaimed",
        memoria_core::data_handler::CleanupEffectOutcome::PartialEffect => "partial",
        _ => "unknown",
    };
    let raw_reason = receipt
        .reason_code
        .as_deref()
        .unwrap_or("post_merge_reclaimed");
    let reason_code = if is_privacy_safe_metadata(raw_reason) {
        raw_reason.to_string()
    } else {
        "reclaimed".to_string()
    };
    let safe_mode = if is_privacy_safe_metadata(reclaim_mode) {
        reclaim_mode.to_string()
    } else {
        "workspace_gc".to_string()
    };
    let host_class = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        other => other,
    };
    let freed_bytes = receipt
        .reclaimed
        .host_reclaimed_bytes
        .or(receipt.reclaimed.logical_bytes_removed)
        .unwrap_or(0);
    serde_json::json!({
        "outcome": outcome,
        "reclaim_mode": safe_mode,
        "removed_worktree": removed_worktree,
        "removed_branch": removed_branch,
        "removed_metadata": removed_metadata,
        "freed_bytes": freed_bytes,
        "remaining_items": remaining_items,
        "reason_code": reason_code,
        "host_class": host_class,
        "attempt_count": 1,
        "clean": outcome == "reclaimed" && remaining_items == 0,
        "observed_at": time::now_epoch_z(),
    })
}

/// Register a workspace container or container image in the unified ledger.
#[allow(clippy::too_many_arguments)]
pub fn register_container_artifact(
    main_repo: &Path,
    workspace_path: &Path,
    kind: ManagedResourceKind,
    invocation_id: &str,
    runtime: &str,
    runtime_ref: &str,
    branch: Option<String>,
    task_id: Option<String>,
) -> Result<ManagedResourceRecord, DecapodError> {
    let canonical_path = normalize_path(workspace_path);
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_string(&kind).unwrap_or_default().as_bytes());
    hasher.update([0u8]);
    hasher.update(runtime.as_bytes());
    hasher.update([0u8]);
    hasher.update(runtime_ref.as_bytes());
    let resource_id = format!("res_{}", &format!("{:x}", hasher.finalize())[..24]);
    let now = time::now_epoch_z();
    let record = ManagedResourceRecord {
        schema_version: LEDGER_SCHEMA_VERSION,
        resource_id,
        invocation_id: invocation_id.to_string(),
        generation: 1,
        kind,
        isolation_mode: IsolationMode::Auto,
        canonical_path,
        identity: ResourceIdentity::default(),
        owner: ResourceOwner {
            repo_id: canonical_repo_id(main_repo),
            task_id,
            workstream_id: None,
            branch,
            base_oid: None,
            pr_number: None,
            cloud_custody_id: None,
            agent_id: Some(crate::current_agent_id()),
            owner_pid: Some(std::process::id()),
        },
        state: ManagedResourceState::Active,
        created_at: now.clone(),
        updated_at: now,
        merge_evidence: None,
        reclaim_receipt: None,
        blocked_reason: None,
        runtime_ref: Some(runtime_ref.to_string()),
        container_runtime: Some(runtime.to_string()),
    };
    register_resource(main_repo, record)
}
