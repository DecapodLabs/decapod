//! `<repo>.decapod` Git-native sidecar state, knowledge & orchestration engine
//! (`DecapodLabs/decapod#2647`, `#2649`, `#2652`, `#2660`).
//!
//! Powered directly by the pure-Rust `memoria-core` v0.2.0 crate (`GlacierV2Record`,
//! `DatagramPlane`, `RecordId`, `GitBatchReader`, `atomic_push_refs_cas`,
//! `atomic_update_refs_local`, `commit_files_to_writer_ref`).
//!
//! ## Three-Role Ref Layout inside `<parent>/<repo>.decapod`
//! - `refs/decapod/meta/manifest` — State repository identity & format contract.
//! - **Plane 2 — Knowledge Plane (Disjoint Per-Agent Writer Refs, zero contention):**
//!   - `refs/decapod/writers/<writer-id>` — Glacier v2 `DatagramPlane::AdvisoryMemory`
//!     segments (`note-data/active/writers/<writer>/<id>.seg`) + SHA-256 verified
//!     content-addressed overflow blobs (`note-data/aux/<xx>/<sha>.blob`).
//!   - Shared seamlessly by both coding agents and external non-coding Memoria agents
//!     with zero write access to the project codebase repository.
//! - **Plane 2 — Governance Dataset (Immutable Glacier `ControlPlane` Audit Archive):**
//!   - `refs/decapod/governance/<stream>` — Immutable `DatagramPlane::ControlPlane`
//!     audit, completion, and proof records + optional sealed `MMBA0002` Glacier archives.
//! - **Plane 3 — Orchestration Plane (Hot Frontier + Atomic Multi-Ref CAS Leases):**
//!   - `refs/decapod/frontier/active` — Small O(|active|) frontier of open/in-progress/blocked
//!     tasks + dependency DAG + completed-task ID set.
//!   - `refs/decapod/leases/<task-id>` — Per-task exclusive CAS lease ref.
//!   - `refs/decapod/resources/<sha256>` — Per-resource exclusive CAS lock ref.
//!   - `refs/decapod/provisional/leases/<task-id>` — Local-only offline provisional claims
//!     (never forged as remote authoritative; requires explicit reconciliation).
//!   - `refs/decapod/policy/grants` — Plane 3 policy approval grants.

#![forbid(unsafe_code)]

use crate::core::error::DecapodError;
use crate::core::state_backend::{
    AdvisoryKnowledgeHit, AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, AuditDatasetLog,
    AuthorityPlane, CachedOfflineLease, ExpiredLeaseContinuity, FrontierTask, FrontierTodoStore,
    GovernanceAuditRecord, KnowledgePlaneStore, LeaseAuthority, LeaseReceipt,
    MachineRegistrationRecord, MirroredTaskFlowTaint, PolicyApprovalRecord, PolicyGrantStore,
    PolicyTransitionReceiptState, PresenceRecord, RequirementVersionRecord,
    RequirementVersionStatus, ResolvedStateRepoTarget, TaskCommentRecord, TaskCompletionReceipt,
    TaskDecisionBinding, frontier_task_contract_digest, verify_offline_ed25519_lease,
};
use fs2::FileExt;
use memoria_core::{
    DatagramPlane, Metadata, NodeKind, RecordId, Sensitivity,
    codec::sha256_hex,
    git_transport::{
        GitBatchReader, PartialCloneOptions, RefCasOp, atomic_update_refs_local,
        commit_files_to_writer_ref, git_in_dir_with_env, is_bare_git_repository, is_git_repository,
        resolve_ref_opt, writer_ref_name,
    },
    scale_store::{
        GlacierBitemporal, GlacierBitemporalStatus, GlacierV2Record, MAX_DATAGRAM_PAYLOAD_BYTES,
        ScaleStore, decode_v2_records, encode_v2_records, normalize_words,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub const SIDECAR_SCHEMA_VERSION: &str = "decapod.sidecar-state.v1";
pub const TASK_ARCHIVE_INDEX_SCHEMA_VERSION: &str = "decapod.task-archive-index.v1";
pub const TASK_ARCHIVE_INDEX_MANIFEST_PATH: &str = "note-data/index/tasks/_manifest.json";
pub const DEFAULT_MAX_UNINDEXED_SCAN_SEGMENTS: usize = 16_384;
pub const REF_MANIFEST: &str = "refs/decapod/meta/manifest";
pub const REF_FRONTIER_ACTIVE: &str = "refs/decapod/frontier/active";
pub const REF_POLICY_GRANTS: &str = "refs/decapod/policy/grants";
pub const REF_WRITERS_PREFIX: &str = "refs/decapod/writers";
pub const REF_LEASES_PREFIX: &str = "refs/decapod/leases";
pub const REF_RESOURCES_PREFIX: &str = "refs/decapod/resources";
pub const REF_PROVISIONAL_LEASES_PREFIX: &str = "refs/decapod/provisional/leases";
pub const REF_GOVERNANCE_PREFIX: &str = "refs/decapod/governance";
pub const REF_PRESENCE_PREFIX: &str = "refs/decapod/presence";
pub const REF_MACHINES_PREFIX: &str = "refs/decapod/machines";
pub const REF_TAINTS_PREFIX: &str = "refs/decapod/taints";
pub const MACHINE_DESCRIPTOR_SCHEMA: &str = "decapod.machine-descriptor.v1";
pub const DEFAULT_MACHINE_HEARTBEAT_DEBOUNCE_SECS: u64 = 300;

const MAX_FRONTIER_CAS_RETRIES: usize = 12;
const MAX_POOLED_BATCH_READERS: usize = 6;
static STAGING_COMMIT_SEQ: AtomicU64 = AtomicU64::new(1);
static OPEN_POOLED_BATCH_READERS: AtomicUsize = AtomicUsize::new(0);

/// Environment variables forced unconditionally on every sidecar Git subprocess so
/// non-interactive CI/container runs never open `/dev/tty` or hang on credential
/// prompts when accessing an unauthenticated or private remote (`#2874`).
const NONINTERACTIVE_GIT_ENV: &[(&str, &str)] =
    &[("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")];

/// Run a sidecar Git command scoped to `repo_root` with interactive credential
/// prompts unconditionally disabled (`GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`).
fn git_in_dir(repo_root: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    git_in_dir_with_env(repo_root, args, input, NONINTERACTIVE_GIT_ENV)
}

fn validate_sidecar_git_ref_name(ref_name: &str) -> Result<(), String> {
    if ref_name.is_empty()
        || !ref_name.starts_with("refs/")
        || ref_name.contains("..")
        || ref_name.contains('\0')
        || ref_name.chars().any(char::is_whitespace)
    {
        return Err(format!("invalid git ref name: {ref_name:?}"));
    }
    Ok(())
}

fn validate_sidecar_git_oid(oid: &str) -> Result<(), String> {
    if oid.len() != 40 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid git oid: {oid:?}"));
    }
    Ok(())
}

fn partial_clone_blobless(
    remote_url: &str,
    dest: &Path,
    opts: &PartialCloneOptions,
) -> Result<PathBuf, String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let mut args: Vec<&str> = vec!["clone", "--filter=blob:none"];
    if opts.bare {
        args.push("--bare");
    } else if opts.no_checkout {
        args.push("--no-checkout");
    }
    if let Some(ref br) = opts.single_branch {
        args.push("--single-branch");
        args.push("--branch");
        args.push(br.as_str());
    }
    args.push(remote_url);
    let dest_str = dest
        .to_str()
        .ok_or_else(|| "destination path contains non-UTF-8 characters".to_string())?;
    args.push(dest_str);
    let clone_parent = dest.parent().unwrap_or_else(|| Path::new("."));
    git_in_dir(clone_parent, &args, &[]).map_err(|e| format!("partial clone failed: {e}"))?;
    Ok(dest.to_path_buf())
}

fn fetch_targeted_refs(
    repo_root: &Path,
    remote: &str,
    refspecs: &[&str],
    filter_blobless: bool,
) -> Result<(), String> {
    if refspecs.is_empty() {
        return Err("fetch_targeted_refs requires at least one refspec".into());
    }
    let mut args: Vec<&str> = vec!["fetch", "--no-tags"];
    if filter_blobless {
        args.push("--filter=blob:none");
    }
    args.push(remote);
    args.extend_from_slice(refspecs);
    git_in_dir(repo_root, &args, &[])?;
    Ok(())
}

fn atomic_push_refs_cas(repo_root: &Path, remote: &str, ops: &[RefCasOp]) -> Result<(), String> {
    if ops.is_empty() {
        return Ok(());
    }
    let mut owned_args: Vec<String> = vec!["push".into(), "--atomic".into()];
    let mut refspecs: Vec<String> = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            RefCasOp::Update {
                ref_name,
                new_oid,
                expected_old_oid,
            } => {
                validate_sidecar_git_ref_name(ref_name)?;
                validate_sidecar_git_oid(new_oid)?;
                match expected_old_oid {
                    Some(old) => {
                        validate_sidecar_git_oid(old)?;
                        owned_args.push(format!("--force-with-lease={ref_name}:{old}"));
                    }
                    None => {
                        owned_args.push(format!("--force-with-lease={ref_name}:"));
                    }
                }
                refspecs.push(format!("{new_oid}:{ref_name}"));
            }
            RefCasOp::Delete {
                ref_name,
                expected_old_oid,
            } => {
                validate_sidecar_git_ref_name(ref_name)?;
                validate_sidecar_git_oid(expected_old_oid)?;
                owned_args.push(format!("--force-with-lease={ref_name}:{expected_old_oid}"));
                refspecs.push(format!(":{ref_name}"));
            }
        }
    }
    owned_args.push(remote.to_owned());
    owned_args.extend(refspecs);
    let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    git_in_dir(repo_root, &arg_refs, &[])
        .map_err(|e| format!("cas failed: remote atomic push rejected ({e})"))?;
    Ok(())
}

fn push_writer_ref_with_retry(
    repo_root: &Path,
    remote: &str,
    writer_ref: &str,
    max_attempts: usize,
) -> Result<usize, String> {
    validate_sidecar_git_ref_name(writer_ref)?;
    let attempts = max_attempts.max(1);
    let refspec = format!("{writer_ref}:{writer_ref}");
    let mut last_err = String::new();
    for attempt in 1..=attempts {
        match git_in_dir(repo_root, &["push", remote, &refspec], &[]) {
            Ok(_) => return Ok(attempt),
            Err(e) => {
                last_err = e;
                if attempt < attempts {
                    let jitter_ms =
                        ((std::process::id() as u64).wrapping_mul(31) + (attempt as u64) * 17) % 25;
                    let delay_ms = (10u64 << (attempt - 1).min(4)) + jitter_ms;
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
            }
        }
    }
    Err(format!(
        "push_writer_ref_with_retry failed after {attempts} attempts: {last_err}"
    ))
}

/// Lifecycle status of a registered per-repository machine descriptor (`#2775`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineStatus {
    Active,
    Retired,
}

/// Disjoint per-machine descriptor persisted at
/// `refs/decapod/machines/<machine-id>:machine.json` (`#2775`).
///
/// Stores ONLY privacy-preserving domain-separated SHA-256 `machine_id`,
/// `os_arch`, `client_version`, lifecycle timestamps, and retirement status.
/// Never stores raw OS hardware UUIDs, secrets, or source code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineDescriptor {
    pub schema_version: String,
    pub machine_id: String,
    pub os_arch: String,
    pub client_version: String,
    pub identity_source: String,
    pub first_seen_secs: u64,
    pub last_seen_secs: u64,
    pub status: MachineStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LocalMachineHeartbeat {
    machine_id: String,
    last_recorded_secs: u64,
}

/// Manifest persisted at `refs/decapod/meta/manifest:manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarManifest {
    pub schema_version: String,
    pub project_repo_name: String,
    pub state_repo_name: String,
    pub created_at_secs: u64,
    pub bare: bool,
}

/// Hot active frontier state persisted at `refs/decapod/frontier/active:frontier/active.json`.
///
/// Only non-terminal tasks live in `tasks`; completed (`done`) task IDs live in `completed_ids`
/// (bounded to IDs referenced by active tasks' `depends_on` edges plus any legacy unindexed
/// migrated IDs) while unfinished archived task IDs stay strictly separated in `archived_ids`
/// (similarly bounded to active-referenced edges so archiving unfinished work can never satisfy
/// completion or prerequisite checks while keeping active frontier size O(|active| + |active_deps|)).
/// Full receipts and O(1) exact task indexes live immutably in Glacier `ControlPlane`
/// (`refs/decapod/governance/tasks`). Bulk-seeded Glacier archive counts (`seeded_archive_count`)
/// are tracked separately from actual task closures (`actual_closed_task_count`) (#2479, #2652, #2811).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveFrontierState {
    pub schema_version: String,
    pub tasks: BTreeMap<String, FrontierTask>,
    pub completed_ids: BTreeSet<String>,
    #[serde(default)]
    pub archived_ids: BTreeSet<String>,
    pub archived_task_count: u64,
    #[serde(default)]
    pub actual_closed_task_count: u64,
    #[serde(default)]
    pub seeded_archive_count: u64,
    #[serde(default)]
    pub migrated_terminal_count: u64,
    /// Atomic automatic session-expiry continuity records keyed by `task_id` (#2926).
    /// Populated ONLY by `expire_lease` (`reason == "session.expired"`) and cleared
    /// atomically by any subsequent claim, explicit release, handoff, edit, dependency
    /// change, completion, or archival.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub expired_lease_continuity: BTreeMap<String, ExpiredLeaseContinuity>,
}

/// Optional commit-bound proof and requirement metadata attached to a sidecar
/// `TaskCompletionReceipt` (#2479, #2781).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskCompletionProvenance {
    pub verification_status: Option<String>,
    pub validated_commit_sha: Option<String>,
    pub validation_record_id: Option<String>,
    pub validation_record_digest: Option<String>,
    pub repository_identity: Option<String>,
    pub requirement_rule_id: Option<String>,
    pub requirement_version_id: Option<String>,
}

/// Exclusive per-task lease state persisted at `refs/decapod/leases/<task-id>:lease.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseRefState {
    pub schema_version: String,
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: u64,
    pub revision: u64,
    pub lease_expires_at: u64,
    pub acquired_at: u64,
    pub authority: LeaseAuthority,
    pub resource_locks: Vec<String>,
    pub plane: AuthorityPlane,
}

// Keep the original deadline of this generation in the same CAS as the
// extension. Older lease.json objects start with their current deadline.
// This private storage field never grants time or changes the public lease API.
#[derive(Serialize, Deserialize)]
struct StoredLease {
    #[serde(flatten)]
    lease: LeaseRefState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    heartbeat_anchor: Option<u64>,
}

impl StoredLease {
    fn extend(&mut self, until: u64) {
        if until > self.lease.lease_expires_at {
            self.heartbeat_anchor
                .get_or_insert(self.lease.lease_expires_at);
            self.lease.lease_expires_at = until;
        }
    }
}

/// Exclusive per-resource lock record persisted at `refs/decapod/resources/<hash>:resource.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLockState {
    pub resource_key: String,
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: u64,
    pub lease_expires_at: u64,
    pub plane: AuthorityPlane,
}

/// Result of reconciling an offline `local_provisional` claim against remote CAS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisionalReconcileReport {
    pub promoted: Vec<LeaseReceipt>,
    pub conflicts: Vec<ProvisionalConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisionalConflict {
    pub task_id: String,
    pub provisional_agent: String,
    pub authoritative_holder: Option<String>,
    pub reason: String,
}

/// Live inspection status of a `<repo>.decapod` sidecar state repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarStatusReport {
    pub schema_version: String,
    pub state_repo_path: PathBuf,
    pub is_bare: bool,
    pub remote_name: Option<String>,
    pub remote_url: Option<String>,
    pub active_tasks: usize,
    pub active_leases: usize,
    pub provisional_leases: usize,
    pub resource_locks: usize,
    pub writer_refs: usize,
    pub governance_streams: usize,
    pub completed_tasks_tracked: usize,
    pub archived_task_count: u64,
    #[serde(default)]
    pub actual_closed_task_count: u64,
    #[serde(default)]
    pub seeded_archive_count: u64,
    #[serde(default)]
    pub migrated_terminal_count: u64,
    #[serde(default)]
    pub frontier_serialized_bytes: usize,
    pub policy_approvals: usize,
    pub disk_bytes: u64,
}

/// Sharded O(1) exact-ID index entry persisted at
/// `note-data/index/tasks/<sha[0..2]>/<sha[2..4]>/<sha>.json` under `refs/decapod/governance/tasks`
/// (#2811).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskArchiveIndexEntry {
    pub schema_version: String,
    pub task_id: String,
    pub status: String,
    pub completed_at: u64,
    pub final_revision: u64,
    pub proof_digest: String,
    pub receipt_sha256: String,
    pub record_id_hex: String,
    #[serde(default)]
    pub migrated_no_proof: bool,
    #[serde(default)]
    pub restricted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_binding: Option<TaskDecisionBinding>,
}

/// Manifest describing completeness of the sharded exact-ID task archive index (#2811).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskArchiveIndexManifest {
    pub schema_version: String,
    pub indexed_commit_count: u64,
    pub indexed_task_count: u64,
    pub complete: bool,
    pub rebuilt_at_secs: u64,
    #[serde(default)]
    pub compacted_archive_count: u64,
}

/// Caller scope and budget options for exact cold archived task lookup (#2811).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedTaskReadScope {
    /// Optional repository name pin; mismatch returns `UnavailableOrRestricted` without leaking IDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_name: Option<String>,
    /// When `false`, tasks tagged `private`/`restricted`/`local-only` return the exact same
    /// `AuthoritativeMiss` outcome as non-existent IDs so restricted records cannot be discovered
    /// by probing IDs.
    #[serde(default)]
    pub allow_restricted: bool,
    /// Bounded scan ceiling when the acceleration index is missing or stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_unindexed_scan_segments: Option<usize>,
}

/// Distinct recorded disposition of a historical archived/completed task (#2811, #2652, #2479).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchivedTaskDisposition {
    CompletedWithProof,
    CompletedClaimedOnly,
    ArchivedUnfinished,
    MigratedTerminalNoProof,
    Unknown,
}

/// Measured I/O and path telemetry for an exact archived task lookup (#2811).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExactTaskLookupMetrics {
    pub lookup_path: String,
    pub objects_read: u64,
    pub bytes_read: u64,
    pub segments_scanned: u64,
    pub archives_scanned: u64,
    pub index_present: bool,
    pub index_complete: bool,
}

/// Typed read-only result distinguishing found, authoritative miss, incomplete history,
/// and scope denial (#2811).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ExactArchivedTaskOutcome {
    Found {
        receipt: Box<TaskCompletionReceipt>,
        disposition: ArchivedTaskDisposition,
        archive_commit_oid: String,
    },
    AuthoritativeMiss {
        archive_commit_oid: Option<String>,
    },
    IncompleteHistory {
        reason_code: String,
        diagnostic: String,
        recovery_hint: String,
    },
    UnavailableOrRestricted {
        reason_code: String,
    },
}

/// Envelope returned by `SidecarStateRepo::resolve_archived_task_exact` (#2811).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExactArchivedTaskResult {
    pub task_id: String,
    pub outcome: ExactArchivedTaskOutcome,
    pub metrics: ExactTaskLookupMetrics,
}

/// Summary returned by bounded `SidecarStateRepo::rebuild_task_archive_index` (#2811).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskArchiveIndexRebuildReport {
    pub archive_commit_oid: String,
    pub segments_scanned: usize,
    pub archives_scanned: usize,
    pub indexed_tasks: usize,
    pub corrupt_entries_skipped: usize,
    pub complete: bool,
}

/// Summary returned by `SidecarStateRepo::compact_completed_task_history` (#2811, #2652).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskHistoryCompactionReport {
    pub archive_commit_oid: String,
    pub segments_compacted: usize,
    pub segments_retained_active: usize,
    pub records_sealed: usize,
    pub archives_created: usize,
    pub indexed_tasks_preserved: usize,
    pub bytes_copied_to_archives: u64,
}

type CommitFileEntry = (String, Vec<u8>);
type UnattachedCommitSpec<'a> = (Option<&'a str>, &'a [CommitFileEntry], &'a str);

struct PreparedArchiveCommit {
    archive_ref: String,
    archive_base: Option<String>,
    files: Vec<CommitFileEntry>,
    message: String,
    receipt: TaskCompletionReceipt,
}

struct PendingResourceCommit {
    res_ref: String,
    expected_oid: Option<String>,
    files: Vec<CommitFileEntry>,
    message: String,
}

struct PooledBatchReader {
    inner: std::sync::Mutex<Option<GitBatchReader>>,
    frontier_cache: std::sync::Mutex<Option<(String, ActiveFrontierState)>>,
    last_control_fetch: std::sync::Mutex<Option<std::time::Instant>>,
}

const NETWORK_READ_FETCH_COALESCE_SECS: u64 = 2;

impl PooledBatchReader {
    fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(None),
            frontier_cache: std::sync::Mutex::new(None),
            last_control_fetch: std::sync::Mutex::new(None),
        }
    }
}

impl Drop for PooledBatchReader {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.inner.lock()
            && guard.take().is_some()
        {
            OPEN_POOLED_BATCH_READERS.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl std::fmt::Debug for PooledBatchReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PooledBatchReader").finish_non_exhaustive()
    }
}

impl Clone for PooledBatchReader {
    fn clone(&self) -> Self {
        // Fresh uncontended reader slot per clone; reaped on Drop (INV-DAEMONLESS).
        Self::new()
    }
}

/// Memoria-powered Decapod state repository supporting BOTH:
/// - Git-native `<repo>.decapod` sidecar (`[repo] backend = "local"` / `"state"`), and
/// - Hosted Memoria Cloud backend (`[repo] backend = "darkmatter"` / `"cloud"`, via `memoria-core` `CloudObjectStoreBackend`),
///   with zero Git-style storage gates and zero local SQLite fallback.
#[derive(Debug, Clone)]
pub struct SidecarStateRepo {
    repo_root: PathBuf,
    remote: Option<String>,
    allow_offline_provisional: bool,
    sync_interval_secs: u64,
    batch_reader: PooledBatchReader,
    cloud: Option<Arc<crate::core::memoria_cloud::MemoriaCloudDriver>>,
}

impl SidecarStateRepo {
    /// Initialize (idempotently) or open an existing `<repo>.decapod` state repository.
    ///
    /// Defaults to a bare Git repository (`bare = true`) so hundreds of concurrent agents
    /// and containers operate directly on Git objects/refs with zero working-tree lock
    /// contention; non-bare mode is also supported when a human wants a visible README.
    pub fn init_or_open(
        state_repo_path: &Path,
        project_repo_name: &str,
        bare: bool,
    ) -> Result<Self, DecapodError> {
        let state_repo_name = state_repo_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo.decapod")
            .to_string();

        if !is_git_repository(state_repo_path) {
            fs::create_dir_all(state_repo_path).map_err(DecapodError::IoError)?;
            if bare {
                git_in_dir(state_repo_path, &["init", "--bare", "--quiet"], &[])
                    .map_err(DecapodError::ValidationError)?;
            } else {
                git_in_dir(state_repo_path, &["init", "--quiet"], &[])
                    .map_err(DecapodError::ValidationError)?;
            }
            let _ = git_in_dir(
                state_repo_path,
                &["config", "user.name", "Decapod State"],
                &[],
            );
            let _ = git_in_dir(
                state_repo_path,
                &["config", "user.email", "state@decapod.local"],
                &[],
            );
            // Allow non-fast-forward atomic CAS updates on custom `refs/decapod/*` namespaces
            // (used for lease/resource CAS transitions) while leaving standard branches untouched.
            let _ = git_in_dir(state_repo_path, &["config", "gc.auto", "0"], &[]);
            // Keep received pushes as immutable packfiles (`objects/pack/pack-*.{pack,idx}`)
            // rather than unpacking loose objects into racing `objects/XX/` fan-out directories
            // when dozens of concurrent agents push to a shared local bare state repo.
            let _ = git_in_dir(
                state_repo_path,
                &["config", "receive.unpackLimit", "1"],
                &[],
            );
            let _ = git_in_dir(
                state_repo_path,
                &["config", "receive.fsckObjects", "true"],
                &[],
            );
            let _ = git_in_dir(
                state_repo_path,
                &["config", "transfer.fsckObjects", "true"],
                &[],
            );
        }

        let repo = Self {
            repo_root: state_repo_path.to_path_buf(),
            remote: detect_origin_remote(state_repo_path),
            allow_offline_provisional: true,
            sync_interval_secs: 0,
            batch_reader: PooledBatchReader::new(),
            cloud: None,
        };

        if resolve_ref_opt(&repo.repo_root, REF_MANIFEST)
            .map_err(DecapodError::ValidationError)?
            .is_none()
        {
            let manifest = SidecarManifest {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                project_repo_name: project_repo_name.to_string(),
                state_repo_name,
                created_at_secs: now_unix_secs(),
                bare: is_bare_git_repository(&repo.repo_root),
            };
            let bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let _ = commit_files_to_writer_ref(
                &repo.repo_root,
                REF_MANIFEST,
                &[("manifest.json".to_string(), bytes)],
                "Initialize Decapod <repo>.decapod sidecar state manifest",
            )
            .map_err(DecapodError::ValidationError)?;
        }

        if resolve_ref_opt(&repo.repo_root, REF_FRONTIER_ACTIVE)
            .map_err(DecapodError::ValidationError)?
            .is_none()
        {
            let frontier = ActiveFrontierState {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                tasks: BTreeMap::new(),
                completed_ids: BTreeSet::new(),
                archived_ids: BTreeSet::new(),
                archived_task_count: 0,
                actual_closed_task_count: 0,
                seeded_archive_count: 0,
                migrated_terminal_count: 0,
                expired_lease_continuity: BTreeMap::new(),
            };
            let bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let _ = commit_files_to_writer_ref(
                &repo.repo_root,
                REF_FRONTIER_ACTIVE,
                &[("frontier/active.json".to_string(), bytes)],
                "Initialize Decapod hot active task frontier",
            )
            .map_err(DecapodError::ValidationError)?;
        }

        Ok(repo)
    }

    /// Initialize from a `ResolvedStateRepoTarget` (honoring configured remote URL if present).
    pub fn init_from_target(
        target: &ResolvedStateRepoTarget,
        bare: bool,
    ) -> Result<Self, DecapodError> {
        let mut repo =
            Self::init_or_open(&target.local_state_dir, &target.project_repo_name, bare)?;
        if let Some(ref url) = target.remote_url
            && repo.remote.is_none()
        {
            let _ = git_in_dir(&repo.repo_root, &["remote", "add", "origin", url], &[]);
            repo.remote = Some("origin".to_string());
        }
        Ok(repo)
    }

    /// Open (and idempotently bootstrap) a Memoria Cloud state repository
    /// backed by `memoria-core` (`CloudObjectStoreBackend` -> `dactyl-db` -> Propodus
    /// `memoria_objects` / `memoria_refs` / `memoria_ledgers` / `memoria_archives` /
    /// `memoria_record_index` / `memoria_edges`) with ZERO Git gates and ZERO local
    /// filesystem/SQLite storage.
    pub fn open_cloud_memoria(
        driver: Arc<crate::core::memoria_cloud::MemoriaCloudDriver>,
        project_repo_name: &str,
    ) -> Result<Self, DecapodError> {
        let virtual_root = PathBuf::from(format!("memoria-cloud://{}", driver.project_id()));
        let state_repo_name = virtual_root.to_string_lossy().to_string();
        let repo = Self {
            repo_root: virtual_root,
            remote: None,
            allow_offline_provisional: false,
            sync_interval_secs: 0,
            batch_reader: PooledBatchReader::new(),
            cloud: Some(Arc::clone(&driver)),
        };

        if repo.resolve_ref_fast(REF_MANIFEST)?.is_none() {
            let manifest = SidecarManifest {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                project_repo_name: project_repo_name.to_string(),
                state_repo_name,
                created_at_secs: now_unix_secs(),
                bare: true,
            };
            let bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            driver.initialize_file(
                REF_MANIFEST,
                "manifest.json",
                bytes,
                "Initialize Decapod Memoria Cloud manifest",
                |current| {
                    serde_json::from_slice::<SidecarManifest>(current).is_ok_and(|peer| {
                        peer.schema_version == manifest.schema_version
                            && peer.project_repo_name == manifest.project_repo_name
                            && peer.state_repo_name == manifest.state_repo_name
                            && peer.bare == manifest.bare
                    })
                },
            )?;
        }

        if repo.resolve_ref_fast(REF_FRONTIER_ACTIVE)?.is_none() {
            let frontier = ActiveFrontierState {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                tasks: BTreeMap::new(),
                completed_ids: BTreeSet::new(),
                archived_ids: BTreeSet::new(),
                archived_task_count: 0,
                actual_closed_task_count: 0,
                seeded_archive_count: 0,
                migrated_terminal_count: 0,
                expired_lease_continuity: BTreeMap::new(),
            };
            let bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            driver.initialize_file(
                REF_FRONTIER_ACTIVE,
                "frontier/active.json",
                bytes,
                "Initialize Decapod Memoria Cloud active frontier",
                |current| {
                    serde_json::from_slice::<ActiveFrontierState>(current)
                        .is_ok_and(|peer| peer.schema_version == frontier.schema_version)
                },
            )?;
        }

        Ok(repo)
    }

    /// Return `true` when this repository runs against hosted Memoria Cloud
    /// rather than a local Git `<repo>.decapod` sidecar.
    pub fn is_cloud_memoria(&self) -> bool {
        self.cloud.is_some()
    }

    /// Return `true` when Git-style storage gates apply (`false` for hosted Memoria Cloud).
    pub fn requires_git_gates(&self) -> bool {
        self.cloud.as_ref().is_none_or(|d| d.requires_git_gates())
    }

    /// Access the underlying Memoria Cloud driver when running in Darkmatter/Cloud mode.
    pub fn cloud_driver(&self) -> Option<&Arc<crate::core::memoria_cloud::MemoriaCloudDriver>> {
        self.cloud.as_ref()
    }

    /// Open an already-initialized `<repo>.decapod` repository.
    pub fn open(state_repo_path: &Path) -> Result<Self, DecapodError> {
        if !is_git_repository(state_repo_path) {
            return Err(DecapodError::NotFound(format!(
                "sidecar state repository not initialized at {}",
                state_repo_path.display()
            )));
        }
        Ok(Self {
            repo_root: state_repo_path.to_path_buf(),
            remote: detect_origin_remote(state_repo_path),
            allow_offline_provisional: true,
            sync_interval_secs: 0,
            batch_reader: PooledBatchReader::new(),
            cloud: None,
        })
    }

    /// Clone a remote `<repo>.decapod` repository for agent use.
    ///
    /// - For network remotes (`https://`, `http://`, `ssh://`, `git@`), uses
    ///   `--filter=blob:none` blobless partial clone so sealed Glacier archives are
    ///   fetched lazily on demand.
    /// - For local filesystem bare remotes, uses `--no-local` (avoiding Git 2.54
    ///   local-promisor packfile corruption under high-concurrency `receive-pack` pushes).
    pub fn clone_partial_from_remote(
        remote_url: &str,
        dest: &Path,
        bare: bool,
    ) -> Result<Self, DecapodError> {
        let is_network_remote = remote_url.starts_with("https://")
            || remote_url.starts_with("http://")
            || remote_url.starts_with("ssh://")
            || remote_url.starts_with("git@");
        if is_network_remote {
            let opts = PartialCloneOptions {
                bare,
                no_checkout: true,
                single_branch: None,
            };
            partial_clone_blobless(remote_url, dest, &opts)
                .map_err(DecapodError::ValidationError)?;
        } else {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
            }
            let dest_str = dest
                .to_str()
                .ok_or_else(|| DecapodError::ValidationError("non-UTF-8 clone path".into()))?;
            let mut args = vec!["clone", "--no-local"];
            if bare {
                args.push("--bare");
            } else {
                args.push("--no-checkout");
            }
            args.push(remote_url);
            args.push(dest_str);
            let clone_parent = dest.parent().unwrap_or_else(|| Path::new("."));
            git_in_dir(clone_parent, &args, &[]).map_err(DecapodError::ValidationError)?;
        }
        let _ = git_in_dir(dest, &["config", "user.name", "Decapod State"], &[]);
        let _ = git_in_dir(dest, &["config", "user.email", "state@decapod.local"], &[]);
        let _ = fetch_targeted_refs(
            dest,
            "origin",
            &[
                "+refs/decapod/meta/*:refs/decapod/meta/*",
                "+refs/decapod/frontier/*:refs/decapod/frontier/*",
                "+refs/decapod/leases/*:refs/decapod/leases/*",
                "+refs/decapod/resources/*:refs/decapod/resources/*",
                "+refs/decapod/policy/*:refs/decapod/policy/*",
                "+refs/decapod/writers/*:refs/decapod/writers/*",
                "+refs/decapod/governance/*:refs/decapod/governance/*",
                "+refs/decapod/presence/*:refs/decapod/presence/*",
                "+refs/decapod/machines/*:refs/decapod/machines/*",
                "+refs/decapod/taints/*:refs/decapod/taints/*",
            ],
            is_network_remote,
        );
        Ok(Self {
            repo_root: dest.to_path_buf(),
            remote: Some("origin".to_string()),
            allow_offline_provisional: true,
            sync_interval_secs: 0,
            batch_reader: PooledBatchReader::new(),
            cloud: None,
        })
    }

    /// Attach or update the remote used for multi-agent sync and remote atomic CAS.
    pub fn with_remote(mut self, remote_name: impl Into<String>) -> Self {
        self.remote = Some(remote_name.into());
        self
    }

    /// Disable remote push/fetch (strictly local single-host mode).
    pub fn local_only(mut self) -> Self {
        self.remote = None;
        self
    }

    /// Control whether unreachable remote CAS falls back to explicit `LocalProvisionalOffline`.
    pub fn with_offline_provisional(mut self, allowed: bool) -> Self {
        self.allow_offline_provisional = allowed;
        self
    }

    /// Configure cross-process fetch coalescing & presence push debounce interval (seconds).
    /// Setting `0` forces immediate fetch/push on every operation.
    pub fn with_sync_interval_secs(mut self, secs: u64) -> Self {
        self.sync_interval_secs = secs;
        self
    }

    pub fn sync_interval_secs(&self) -> u64 {
        self.sync_interval_secs
    }

    /// Verify a cached offline Ed25519 lease locally with zero outbound HTTP calls (`#2775`).
    pub fn verify_cached_offline_lease(
        &self,
        lease: &CachedOfflineLease,
        public_key_bytes: &[u8],
        expected_task_id: &str,
        expected_agent_id: &str,
        now_secs: u64,
    ) -> Result<(), DecapodError> {
        verify_offline_ed25519_lease(
            lease,
            public_key_bytes,
            expected_task_id,
            expected_agent_id,
            now_secs,
        )
    }

    pub fn repo_root(&self) -> &Path {
        &self.repo_root
    }

    pub fn remote_name(&self) -> Option<&str> {
        self.remote.as_deref()
    }

    /// Attach a remote URL under `origin` (creating or updating it cleanly).
    pub fn attach_remote_url(&mut self, url: &str) -> Result<(), DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(());
        }
        if git_in_dir(&self.repo_root, &["remote", "get-url", "origin"], &[]).is_ok() {
            git_in_dir(&self.repo_root, &["remote", "set-url", "origin", url], &[])
                .map_err(DecapodError::ValidationError)?;
        } else {
            git_in_dir(&self.repo_root, &["remote", "add", "origin", url], &[])
                .map_err(DecapodError::ValidationError)?;
        }
        self.remote = Some("origin".to_string());
        Ok(())
    }

    /// Push initial bootstrap refs (`manifest`, `frontier`, `policy`) to remote.
    pub fn push_bootstrap_refs(&self) -> Result<(), DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(());
        }
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let mut refspecs = Vec::new();
        for r in [REF_MANIFEST, REF_FRONTIER_ACTIVE, REF_POLICY_GRANTS] {
            if self.resolve_ref_fast(r)?.is_some() {
                refspecs.push(format!("{r}:{r}"));
            }
        }
        if refspecs.is_empty() {
            return Ok(());
        }
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, true)?;
        let mut args: Vec<&str> = vec!["push", "--atomic", remote.as_str()];
        for spec in &refspecs {
            args.push(spec.as_str());
        }
        git_in_dir(&self.repo_root, &args, &[]).map_err(DecapodError::ValidationError)?;
        Ok(())
    }

    /// Fetch latest orchestration frontier, lease, resource, policy, presence, machine, and
    /// taint refs from remote using zero-loss staged control-ref sync (`#2772`, `#2736`).
    pub fn fetch_control_refs(&self) -> Result<(), DecapodError> {
        self.sync_control_refs(true)
    }

    /// Check cross-process control-ref fetch freshness using Git's own `FETCH_HEAD` mtime
    /// and control-plane namespace content — zero extra files created.
    fn is_control_fetch_fresh(&self) -> bool {
        if self.sync_interval_secs == 0 {
            return false;
        }
        let Some(git_dir) = self.git_dir_fast() else {
            return false;
        };
        let fetch_head = git_dir.join("FETCH_HEAD");
        let Ok(meta) = fs::metadata(&fetch_head) else {
            return false;
        };
        let Ok(modified) = meta.modified() else {
            return false;
        };
        let Ok(elapsed) = std::time::SystemTime::now().duration_since(modified) else {
            return false;
        };
        if elapsed.as_secs() >= self.sync_interval_secs {
            return false;
        }
        let Ok(content) = fs::read_to_string(&fetch_head) else {
            return false;
        };
        content.trim().is_empty()
            || content.contains("refs/decapod/frontier/")
            || content.contains("refs/decapod/meta/")
            || content.contains("refs/decapod/leases/")
            || content.contains("refs/decapod/resources/")
            || content.contains("refs/decapod/policy/")
            || content.contains("refs/decapod/governance/")
            || content.contains("refs/decapod/presence/")
            || content.contains("refs/decapod/machines/")
            || content.contains("refs/decapod/taints/")
    }

    fn is_virgin_empty_frontier_commit(&self, oid: &str) -> bool {
        if !is_root_commit(&self.repo_root, oid) {
            return false;
        }
        let Ok(Some(bytes)) = self.read_blob_pooled(oid, "frontier/active.json") else {
            return false;
        };
        let Ok(state) = serde_json::from_slice::<ActiveFrontierState>(&bytes) else {
            return false;
        };
        state.tasks.is_empty()
            && state.completed_ids.is_empty()
            && state.archived_ids.is_empty()
            && state.archived_task_count == 0
            && state.actual_closed_task_count == 0
            && state.seeded_archive_count == 0
    }

    /// Zero-loss staged control-ref sync (`#2772`):
    /// 1. Coalesces reads within `sync_interval_secs` via Git's `FETCH_HEAD` mtime (zero extra
    ///    files) when `force == false`; `force == true` (CAS writes, claims, completions, retries)
    ///    always refreshes from remote.
    /// 2. Stages remote refs into `refs/remotes/<remote>/decapod/*` (`--no-tags --prune`) instead
    ///    of directly force-fetching or pruning `refs/decapod/*`.
    /// 3. Never prunes durable monotonic namespaces (`meta/*`, `frontier/*`, `policy/*`,
    ///    `governance/*`, `presence/*`, `machines/*`, `taints/*`) and enforces
    ///    `git merge-base --is-ancestor` non-rewind guard (preserving local-ahead refs and
    ///    refusing silent overwrite on divergence with `SIDECAR_REF_DIVERGED`).
    /// 4. Only prunes ephemeral lock refs (`leases/*`, `resources/*`) when the remote is
    ///    demonstrably seeded with `refs/remotes/<remote>/decapod/frontier/active`, and NEVER
    ///    erases unpublished local claims (`LocalSingleHost` / `LocalProvisionalOffline`).
    /// 5. Applies all promotions and prunes in one atomic `git update-ref --stdin` expected-old
    ///    transaction.
    pub fn sync_control_refs(&self, force: bool) -> Result<(), DecapodError> {
        self.sync_control_refs_observing_initial_root(force)
            .map(|_| ())
    }

    /// Return the exact local root eligible for create-only CAS after a fresh
    /// fetch. Neither a cached read nor a missing established frontier suffices.
    fn sync_control_refs_observing_initial_root(
        &self,
        force: bool,
    ) -> Result<Option<String>, DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(None);
        }
        let Some(ref remote) = self.remote else {
            return Ok(None);
        };
        if !force && self.is_control_fetch_fresh() {
            return Ok(None);
        }
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, false)?;
        let remote_prefix = format!("refs/remotes/{remote}/decapod");
        let refspecs = [
            format!("+refs/decapod/meta/*:{remote_prefix}/meta/*"),
            format!("+refs/decapod/frontier/*:{remote_prefix}/frontier/*"),
            format!("+refs/decapod/leases/*:{remote_prefix}/leases/*"),
            format!("+refs/decapod/resources/*:{remote_prefix}/resources/*"),
            format!("+refs/decapod/policy/*:{remote_prefix}/policy/*"),
            format!("+refs/decapod/governance/*:{remote_prefix}/governance/*"),
            format!("+refs/decapod/presence/*:{remote_prefix}/presence/*"),
            format!("+refs/decapod/machines/*:{remote_prefix}/machines/*"),
            format!("+refs/decapod/taints/*:{remote_prefix}/taints/*"),
        ];
        let mut fetch_args: Vec<&str> = vec!["fetch", "--no-tags", "--prune", remote.as_str()];
        for spec in &refspecs {
            fetch_args.push(spec.as_str());
        }
        let _ =
            git_in_dir(&self.repo_root, &fetch_args, &[]).map_err(DecapodError::ValidationError)?;

        let _sync_lock = acquire_local_sidecar_ref_lock(&self.repo_root, "sync-control")?;
        let staged_prefix_slash = format!("{remote_prefix}/");
        let mut remote_refs: BTreeMap<String, String> = BTreeMap::new();
        for (rname, oid) in self.list_refs_with_oids(&remote_prefix)? {
            if let Some(rest) = rname.strip_prefix(&staged_prefix_slash) {
                remote_refs.insert(format!("refs/decapod/{rest}"), oid);
            }
        }
        let local_refs: BTreeMap<String, String> = self
            .list_refs_with_oids("refs/decapod")?
            .into_iter()
            .collect();

        let remote_seeded = remote_refs.contains_key(REF_FRONTIER_ACTIVE);
        let local_frontier_is_virgin = local_refs
            .get(REF_FRONTIER_ACTIVE)
            .is_some_and(|oid| self.is_virgin_empty_frontier_commit(oid));

        let mut ops: Vec<RefCasOp> = Vec::new();

        // 1. Evaluate all fetched remote refs for promotion into local `refs/decapod/*`.
        for (local_ref, remote_oid) in &remote_refs {
            if is_durable_monotonic_ref(local_ref) {
                match local_refs.get(local_ref) {
                    None => {
                        ops.push(RefCasOp::Update {
                            ref_name: local_ref.clone(),
                            new_oid: remote_oid.clone(),
                            expected_old_oid: None,
                        });
                    }
                    Some(local_oid) if local_oid == remote_oid => {}
                    Some(local_oid) => {
                        if is_git_ancestor(&self.repo_root, local_oid, remote_oid) {
                            ops.push(RefCasOp::Update {
                                ref_name: local_ref.clone(),
                                new_oid: remote_oid.clone(),
                                expected_old_oid: Some(local_oid.clone()),
                            });
                        } else if is_git_ancestor(&self.repo_root, remote_oid, local_oid) {
                            // Local durable ref is strictly ahead of remote: preserve local!
                        } else if (local_ref == REF_FRONTIER_ACTIVE && local_frontier_is_virgin)
                            || (local_ref == REF_MANIFEST
                                && local_frontier_is_virgin
                                && is_root_commit(&self.repo_root, local_oid))
                        {
                            // Virgin bootstrap commit adopting an already-seeded remote.
                            ops.push(RefCasOp::Update {
                                ref_name: local_ref.clone(),
                                new_oid: remote_oid.clone(),
                                expected_old_oid: Some(local_oid.clone()),
                            });
                        } else {
                            return Err(DecapodError::ValidationError(format!(
                                "SIDECAR_REF_DIVERGED: local durable ref '{local_ref}' ({local_oid}) diverged from remote '{remote}' ({remote_oid}); refusing silent overwrite"
                            )));
                        }
                    }
                }
            } else if is_ephemeral_lock_ref(local_ref) {
                match local_refs.get(local_ref) {
                    None => {
                        ops.push(RefCasOp::Update {
                            ref_name: local_ref.clone(),
                            new_oid: remote_oid.clone(),
                            expected_old_oid: None,
                        });
                    }
                    Some(local_oid) if local_oid == remote_oid => {}
                    Some(local_oid) => {
                        if !is_git_ancestor(&self.repo_root, remote_oid, local_oid) {
                            ops.push(RefCasOp::Update {
                                ref_name: local_ref.clone(),
                                new_oid: remote_oid.clone(),
                                expected_old_oid: Some(local_oid.clone()),
                            });
                        }
                    }
                }
            }
        }

        // 2. Prune deleted remote ephemeral lock refs (`leases/*`, `resources/*`) ONLY when
        //    the remote is demonstrably seeded with `frontier/active`, and NEVER erase
        //    unpublished local claims (`LocalSingleHost` / `LocalProvisionalOffline`).
        if remote_seeded {
            let mut unpublished_local_tasks: HashSet<String> = HashSet::new();
            for (local_ref, local_oid) in &local_refs {
                if !local_ref.starts_with(&format!("{REF_LEASES_PREFIX}/")) {
                    continue;
                }
                if let Ok(Some(bytes)) = self.read_blob_pooled(local_oid, "lease.json")
                    && let Ok(lease) = serde_json::from_slice::<LeaseRefState>(&bytes)
                    && lease.authority != LeaseAuthority::RemoteCasAuthoritative
                {
                    unpublished_local_tasks.insert(lease.task_id);
                }
            }

            for (local_ref, local_oid) in &local_refs {
                if !is_ephemeral_lock_ref(local_ref) || remote_refs.contains_key(local_ref) {
                    continue;
                }
                if local_ref.starts_with(&format!("{REF_LEASES_PREFIX}/")) {
                    if let Ok(Some(bytes)) = self.read_blob_pooled(local_oid, "lease.json")
                        && let Ok(lease) = serde_json::from_slice::<LeaseRefState>(&bytes)
                        && lease.authority != LeaseAuthority::RemoteCasAuthoritative
                    {
                        continue;
                    }
                    ops.push(RefCasOp::Delete {
                        ref_name: local_ref.clone(),
                        expected_old_oid: local_oid.clone(),
                    });
                } else if local_ref.starts_with(&format!("{REF_RESOURCES_PREFIX}/")) {
                    if let Ok(Some(bytes)) = self.read_blob_pooled(local_oid, "resource.json")
                        && let Ok(lock) = serde_json::from_slice::<ResourceLockState>(&bytes)
                        && unpublished_local_tasks.contains(&lock.task_id)
                    {
                        continue;
                    }
                    ops.push(RefCasOp::Delete {
                        ref_name: local_ref.clone(),
                        expected_old_oid: local_oid.clone(),
                    });
                }
            }
        }

        if !ops.is_empty() {
            atomic_update_refs_local(&self.repo_root, &ops)
                .map_err(DecapodError::ValidationError)?;
            if let Ok(mut cache) = self.batch_reader.frontier_cache.lock() {
                *cache = None;
            }
        }
        if let Ok(mut last_fetch) = self.batch_reader.last_control_fetch.lock() {
            *last_fetch = Some(std::time::Instant::now());
        }
        Ok(if remote_refs.is_empty() && local_frontier_is_virgin {
            local_refs.get(REF_FRONTIER_ACTIVE).cloned()
        } else {
            None
        })
    }

    /// Force-sync control refs ahead of a write/CAS operation, seamlessly falling back
    /// to local-only mode (`Ok(false)`) when a private remote returns access-denied /
    /// repo-not-found (e.g. external OSS fork contributor without private sidecar access).
    fn sync_control_refs_for_write(&self) -> Result<bool, DecapodError> {
        if self.remote.is_none() {
            return Ok(false);
        }
        match self.sync_control_refs(true) {
            Ok(()) => Ok(true),
            Err(err) if is_remote_access_denied_error(&err.to_string()) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Coalesced read-path fetch: avoids back-to-back SSH/HTTPS network round trips within
    /// a single process while keeping local bare remotes (and all CAS writes) immediately fresh,
    /// and honors cross-process `FETCH_HEAD` `sync_interval_secs` coalescing.
    fn fetch_control_refs_for_read(&self) -> Result<(), DecapodError> {
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let is_network = read_remote_url_fast(&self.repo_root, remote)
            .as_deref()
            .is_some_and(is_network_remote_url);
        if is_network
            && let Ok(last_fetch) = self.batch_reader.last_control_fetch.lock()
            && last_fetch.is_some_and(|t| {
                t.elapsed() < std::time::Duration::from_secs(NETWORK_READ_FETCH_COALESCE_SECS)
            })
        {
            return Ok(());
        }
        self.sync_control_refs(false)
    }

    fn push_ref_best_effort(&self, ref_name: &str) -> Result<(), DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(());
        }
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, true)?;
        match push_writer_ref_with_retry(&self.repo_root, remote, ref_name, 5) {
            Ok(_) => Ok(()),
            Err(err) if is_remote_unreachable_error(&err) => Ok(()),
            Err(err) => Err(DecapodError::ValidationError(err)),
        }
    }

    /// Read and validate `refs/decapod/meta/manifest:manifest.json`.
    pub fn read_manifest(&self) -> Result<SidecarManifest, DecapodError> {
        let oid = self.resolve_ref_fast(REF_MANIFEST)?.ok_or_else(|| {
            DecapodError::NotFound(format!("sidecar manifest ref '{REF_MANIFEST}' missing"))
        })?;
        let bytes = self
            .read_blob_pooled(&oid, "manifest.json")?
            .ok_or_else(|| {
                DecapodError::NotFound("sidecar manifest.json missing at manifest ref".to_string())
            })?;
        serde_json::from_slice(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt sidecar manifest.json: {e}"))
        })
    }

    /// Read the raw hot active frontier state (including `completed_ids`).
    pub fn load_frontier_state(&self) -> Result<ActiveFrontierState, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        self.load_frontier_raw()
    }

    /// Read the raw hot active frontier state alongside its exact ref OID.
    pub(crate) fn load_frontier_with_oid(
        &self,
    ) -> Result<(Option<String>, ActiveFrontierState), DecapodError> {
        let oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
        let frontier = self.load_frontier_at_oid(oid.as_deref())?;
        Ok((oid, frontier))
    }

    /// Read the hot active frontier blob at an explicit pinned commit OID.
    pub(crate) fn load_frontier_at_oid(
        &self,
        oid: Option<&str>,
    ) -> Result<ActiveFrontierState, DecapodError> {
        let Some(oid) = oid else {
            return Ok(ActiveFrontierState {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                tasks: BTreeMap::new(),
                completed_ids: BTreeSet::new(),
                archived_ids: BTreeSet::new(),
                archived_task_count: 0,
                actual_closed_task_count: 0,
                seeded_archive_count: 0,
                migrated_terminal_count: 0,
                expired_lease_continuity: BTreeMap::new(),
            });
        };
        if let Some((cached_oid, cached_state)) = self
            .batch_reader
            .frontier_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            && cached_oid == oid
        {
            return Ok(cached_state.clone());
        }
        let Some(bytes) = self.read_blob_pooled(oid, "frontier/active.json")? else {
            return Ok(ActiveFrontierState {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                tasks: BTreeMap::new(),
                completed_ids: BTreeSet::new(),
                archived_ids: BTreeSet::new(),
                archived_task_count: 0,
                actual_closed_task_count: 0,
                seeded_archive_count: 0,
                migrated_terminal_count: 0,
                expired_lease_continuity: BTreeMap::new(),
            });
        };
        let state: ActiveFrontierState = serde_json::from_slice(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt frontier/active.json: {e}"))
        })?;
        *self
            .batch_reader
            .frontier_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some((oid.to_string(), state.clone()));
        Ok(state)
    }

    /// Overlay the live lease for `task_id` onto an already-loaded frontier while
    /// proving that neither the active frontier nor the task's lease ref drifted
    /// between the frontier load and the lease read (#2479).
    pub(crate) fn task_from_frontier_checked(
        &self,
        expected_frontier_oid: Option<&str>,
        frontier: &ActiveFrontierState,
        task_id: &str,
    ) -> Result<Option<FrontierTask>, DecapodError> {
        Ok(self
            .task_and_anchor_from_frontier_checked(expected_frontier_oid, frontier, task_id)?
            .map(|(task, _)| task))
    }

    /// Overlay the live lease and optional heartbeat checkpoint anchor for
    /// `task_id` onto an already-loaded frontier in one checked read (#2479, #2596).
    pub(crate) fn task_and_anchor_from_frontier_checked(
        &self,
        expected_frontier_oid: Option<&str>,
        frontier: &ActiveFrontierState,
        task_id: &str,
    ) -> Result<Option<(FrontierTask, Option<u64>)>, DecapodError> {
        let Some(mut task) = frontier.tasks.get(task_id).cloned() else {
            return Ok(None);
        };
        let lease_ref = task_lease_ref(task_id);
        let lease_entry = self.read_stored_lease(&lease_ref)?;
        let observed_lease_oid = lease_entry.as_ref().map(|(oid, _)| oid.as_str());
        let current_frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
        let current_lease_oid = self.resolve_ref_fast(&lease_ref)?;
        if current_frontier_oid.as_deref() != expected_frontier_oid
            || current_lease_oid.as_deref() != observed_lease_oid
        {
            return Err(DecapodError::ValidationError(
                "WORK_CLAIM_OBSERVATION_CHANGED: sidecar frontier or lease changed during observation; retry the read"
                    .to_string(),
            ));
        }
        let mut anchor = None;
        if let Some((_, stored)) = lease_entry {
            anchor = stored.heartbeat_anchor;
            let lease = stored.lease;
            if lease.task_id != task_id {
                return Err(DecapodError::ValidationError(format!(
                    "WORK_CLAIM_OBSERVATION_CHANGED: lease ref for '{task_id}' belongs to '{}'",
                    lease.task_id
                )));
            }
            task.assigned_to = Some(lease.agent_id);
            task.lease_generation = lease.lease_generation;
            task.lease_expires_at = Some(lease.lease_expires_at);
            task.lease_authority = Some(lease.authority);
            task.resource_locks = lease.resource_locks;
            task.revision = task.revision.max(lease.revision);
            if task.status == "open" {
                task.status = "in_progress".to_string();
            }
        }
        Ok(Some((task, anchor)))
    }

    /// Resolve the current commit OID of a Plane 2 `ControlPlane` governance stream ref.
    pub(crate) fn resolve_governance_ref_oid(
        &self,
        stream: &str,
    ) -> Result<Option<String>, DecapodError> {
        let stream_slug = sanitize_ref_segment(stream);
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/{stream_slug}");
        self.resolve_ref_fast(&target_ref)
    }

    /// Load all terminal task receipts from an explicit pinned commit OID of
    /// `refs/decapod/governance/tasks` without triggering extra remote fetches.
    pub(crate) fn load_completed_tasks_map_at_oid(
        &self,
        commit_oid: Option<&str>,
    ) -> Result<BTreeMap<String, TaskCompletionReceipt>, DecapodError> {
        let Some(commit_oid) = commit_oid else {
            return Ok(BTreeMap::new());
        };
        let mut by_id: BTreeMap<String, (u64, RecordId, TaskCompletionReceipt)> = BTreeMap::new();
        let mut ingest_record = |rec: GlacierV2Record| -> Result<(), DecapodError> {
            if rec.plane != DatagramPlane::ControlPlane {
                return Ok(());
            }
            if let Some(ref sha) = rec.overflow_sha256
                && sha.len() >= 4
            {
                let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                if let Some(blob) = self.read_blob_pooled(commit_oid, &aux_rel)?
                    && let Ok(parsed) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
                {
                    let recorded_at = rec
                        .bitemporal
                        .as_ref()
                        .map(|b| b.recorded_at_unix)
                        .unwrap_or(rec.time_unix);
                    let replace = match by_id.get(&parsed.task_id) {
                        None => true,
                        Some((prev_recorded_at, prev_rec_id, prev)) => {
                            // Deterministic total order: prefer newer completion, higher
                            // revision, newer proof-repair revision, verified over claimed,
                            // and newer Glacier recording metadata on exact ties.
                            (
                                parsed.completed_at,
                                parsed.final_revision,
                                parsed.proof_revision,
                                parsed.has_commit_bound_proof(),
                                recorded_at,
                                rec.record_id,
                            ) > (
                                prev.completed_at,
                                prev.final_revision,
                                prev.proof_revision,
                                prev.has_commit_bound_proof(),
                                *prev_recorded_at,
                                *prev_rec_id,
                            )
                        }
                    };
                    if replace {
                        by_id.insert(parsed.task_id.clone(), (recorded_at, rec.record_id, parsed));
                    }
                }
            }
            Ok(())
        };
        for seg_path in self
            .list_tree_paths(commit_oid, "note-data/active/writers")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
        {
            if let Some(seg_bytes) = self.read_blob_pooled(commit_oid, &seg_path)? {
                for rec in decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)? {
                    ingest_record(rec)?;
                }
            }
        }
        for arch_path in self
            .list_tree_paths(commit_oid, "note-data/archives")?
            .into_iter()
            .filter(|p| p.ends_with(".mba"))
        {
            if let Some(arch_bytes) = self.read_blob_pooled(commit_oid, &arch_path)? {
                for rec in decode_mmba_v2_records(&arch_bytes)? {
                    ingest_record(rec)?;
                }
            }
        }
        Ok(by_id
            .into_iter()
            .map(|(id, (_, _, receipt))| (id, receipt))
            .collect())
    }

    /// Bounded O(|ids|) pinned snapshot lookup of terminal task receipts at `commit_oid`
    /// using the sharded exact-ID index (`note-data/index/tasks/...`) with automatic
    /// fallback to `load_completed_tasks_map_at_oid` only when the index manifest is absent
    /// or incomplete (#2652, #2781, #2811).
    pub(crate) fn load_completed_tasks_for_ids_at_oid(
        &self,
        commit_oid: Option<&str>,
        ids: &[String],
    ) -> Result<BTreeMap<String, TaskCompletionReceipt>, DecapodError> {
        let Some(commit_oid) = commit_oid else {
            return Ok(BTreeMap::new());
        };
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let unique_ids: BTreeSet<&str> = ids
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if unique_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut out: BTreeMap<String, TaskCompletionReceipt> = BTreeMap::new();
        let mut missing: Vec<&str> = Vec::new();
        for task_id in unique_ids {
            let idx_path = task_archive_index_path(task_id);
            if let Some(idx_bytes) = self.read_blob_pooled(commit_oid, &idx_path)?
                && let Ok(entry) = serde_json::from_slice::<TaskArchiveIndexEntry>(&idx_bytes)
                && entry.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION
                && entry.task_id == task_id
                && entry.receipt_sha256.len() >= 4
            {
                let aux_rel = format!(
                    "note-data/aux/{}/{}.blob",
                    &entry.receipt_sha256[..2],
                    entry.receipt_sha256
                );
                if let Some(blob) = self.read_blob_pooled(commit_oid, &aux_rel)?
                    && sha256_hex(&blob) == entry.receipt_sha256
                    && let Ok(receipt) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
                    && receipt.task_id == task_id
                {
                    out.insert(task_id.to_string(), receipt);
                    continue;
                }
            }
            missing.push(task_id);
        }
        if missing.is_empty() {
            return Ok(out);
        }
        let index_complete = self
            .read_blob_pooled(commit_oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)?
            .and_then(|b| serde_json::from_slice::<TaskArchiveIndexManifest>(&b).ok())
            .is_some_and(|m| m.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION && m.complete);
        if index_complete {
            return Ok(out);
        }
        let full = self.load_completed_tasks_map_at_oid(Some(commit_oid))?;
        for task_id in missing {
            if let Some(receipt) = full.get(task_id) {
                out.insert(task_id.to_string(), receipt.clone());
            }
        }
        Ok(out)
    }

    /// Load all terminal task receipts currently visible at `refs/decapod/governance/tasks`
    /// without issuing a remote fetch (caller controls remote refresh coherence).
    pub(crate) fn load_completed_tasks_map_local(
        &self,
    ) -> Result<BTreeMap<String, TaskCompletionReceipt>, DecapodError> {
        let oid = self.resolve_governance_ref_oid("tasks")?;
        self.load_completed_tasks_map_at_oid(oid.as_deref())
    }

    /// Push a specific governance stream ref (`refs/decapod/governance/<stream>`) to the
    /// configured remote and fail closed on transport / delivery error (no silent drop).
    pub fn push_governance_stream(&self, stream: &str) -> Result<(), DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(());
        }
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let stream_slug = sanitize_ref_segment(stream);
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/{stream_slug}");
        if self.resolve_ref_fast(&target_ref)?.is_none() {
            return Ok(());
        }
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, true)?;
        let _ =
            push_writer_ref_with_retry(&self.repo_root, remote, &target_ref, 4).map_err(|e| {
                DecapodError::ValidationError(format!("SIDECAR_REMOTE_PUSH_FAILED: {e}"))
            })?;
        Ok(())
    }

    /// Append a canonical validation history or disposition event to
    /// `refs/decapod/governance/verification` (`DatagramPlane::ControlPlane`) with
    /// idempotent exact-duplicate delivery and fail-closed conflict detection (#2781).
    #[allow(clippy::too_many_arguments)]
    pub fn append_validation_history_event(
        &self,
        event_id: &str,
        actor: &str,
        candidate_sha: &str,
        op: &str,
        record_digest: &str,
        payload_json: &str,
        now_secs: u64,
    ) -> Result<(), DecapodError> {
        if self.remote.is_some() {
            self.sync_control_refs(true)?;
        }
        let existing = self.list_validation_history_events_local()?;
        for rec in &existing {
            if rec.event_id == event_id {
                let prev_digest = rec.metadata.get("record_digest").map(String::as_str);
                if prev_digest == Some(record_digest)
                    && rec.op == op
                    && rec.subject_id.as_deref() == Some(candidate_sha)
                    && rec.payload_json == payload_json
                {
                    // Idempotent duplicate delivery (e.g., retry after lost acknowledgement).
                    if self.remote.is_some() {
                        self.push_governance_stream("verification")?;
                    }
                    return Ok(());
                }
                return Err(DecapodError::ValidationError(format!(
                    "VALIDATION_HISTORY: conflicting duplicate validation record for event_id '{event_id}'"
                )));
            }
        }
        let mut metadata = BTreeMap::new();
        metadata.insert("record_digest".to_string(), record_digest.to_string());
        let audit = GovernanceAuditRecord {
            stream: "verification".to_string(),
            event_id: event_id.to_string(),
            actor: actor.to_string(),
            op: op.to_string(),
            subject_id: Some(candidate_sha.to_string()),
            recorded_at_secs: now_secs,
            payload_json: payload_json.to_string(),
            metadata,
        };
        let _ = self.append_control_record(&audit)?;
        if self.remote.is_some() {
            self.push_governance_stream("verification")?;
        }
        Ok(())
    }

    /// List all validation history and disposition events from the local pinned commit
    /// of `refs/decapod/governance/verification` without issuing a remote fetch.
    pub(crate) fn list_validation_history_events_local(
        &self,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        let commit_oid = self.resolve_governance_ref_oid("verification")?;
        self.list_control_records_at_oid(commit_oid.as_deref())
    }

    /// List all validation history and disposition events from `refs/decapod/governance/verification`,
    /// propagating any configured remote refresh failure fail-closed (#2781).
    pub fn list_validation_history_events(
        &self,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        if self.remote.is_some() {
            self.fetch_control_refs()?;
        }
        self.list_validation_history_events_local()
    }

    /// Append a governed-transition trace event to `refs/decapod/governance/traces`
    /// with idempotent exact-duplicate delivery and fail-closed conflict detection (#2589).
    #[allow(clippy::too_many_arguments)]
    pub fn append_transition_trace_event(
        &self,
        event_id: &str,
        actor: &str,
        subject_head: &str,
        op: &str,
        trace_digest: &str,
        payload_json: &str,
        now_secs: u64,
    ) -> Result<u64, DecapodError> {
        if self.remote.is_some() {
            self.sync_control_refs(true)?;
        }
        let existing = self.list_transition_trace_events_local()?;
        for (idx, rec) in existing.iter().enumerate() {
            if rec.event_id == event_id {
                let prev_digest = rec.metadata.get("trace_digest").map(String::as_str);
                if prev_digest == Some(trace_digest)
                    && rec.op == op
                    && rec.subject_id.as_deref() == Some(subject_head)
                    && rec.payload_json == payload_json
                {
                    if self.remote.is_some() {
                        self.push_governance_stream("traces")?;
                    }
                    let stored_seq = rec
                        .metadata
                        .get("seq")
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or((idx + 1) as u64);
                    return Ok(stored_seq);
                }
                return Err(DecapodError::ValidationError(format!(
                    "EVENT_ID_CONFLICT: event '{event_id}' already exists in sidecar stream 'traces' with different contents"
                )));
            }
        }
        let next_seq = existing
            .iter()
            .filter_map(|r| r.metadata.get("seq").and_then(|s| s.parse::<u64>().ok()))
            .max()
            .unwrap_or(existing.len() as u64)
            + 1;
        let mut metadata = BTreeMap::new();
        metadata.insert("trace_digest".to_string(), trace_digest.to_string());
        metadata.insert("seq".to_string(), next_seq.to_string());
        let audit = GovernanceAuditRecord {
            stream: "traces".to_string(),
            event_id: event_id.to_string(),
            actor: actor.to_string(),
            op: op.to_string(),
            subject_id: Some(subject_head.to_string()),
            recorded_at_secs: now_secs,
            payload_json: payload_json.to_string(),
            metadata,
        };
        let _ = self.append_control_record(&audit)?;
        if self.remote.is_some() {
            self.push_governance_stream("traces")?;
        }
        Ok(next_seq)
    }

    /// List governed-transition trace events from the local pinned commit of
    /// `refs/decapod/governance/traces` without issuing a remote fetch (#2589).
    ///
    /// Orders deterministically by recorded `seq` first (matching SQLite insertion order
    /// even within the same `recorded_at_secs` timestamp), falling back to `(recorded_at_secs, event_id)`.
    pub fn list_transition_trace_events_local(
        &self,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        let commit_oid = self.resolve_governance_ref_oid("traces")?;
        let mut out = self.list_control_records_at_oid(commit_oid.as_deref())?;
        out.sort_by(|a, b| {
            let seq_a = a.metadata.get("seq").and_then(|s| s.parse::<u64>().ok());
            let seq_b = b.metadata.get("seq").and_then(|s| s.parse::<u64>().ok());
            seq_a
                .cmp(&seq_b)
                .then_with(|| a.recorded_at_secs.cmp(&b.recorded_at_secs))
                .then_with(|| a.event_id.cmp(&b.event_id))
        });
        Ok(out)
    }

    /// List governed-transition trace events from `refs/decapod/governance/traces`,
    /// propagating any configured remote refresh failure fail-closed (#2589).
    pub fn list_transition_trace_events(&self) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        if self.remote.is_some() {
            self.fetch_control_refs()?;
        }
        self.list_transition_trace_events_local()
    }

    /// Record a binding requirement version event (`Draft` | `Effective` | `Superseded` | `Revoked`)
    /// in `refs/decapod/governance/requirements` (`DatagramPlane::ControlPlane`) (#2479, #2781).
    pub fn record_requirement_version(
        &self,
        record: &RequirementVersionRecord,
    ) -> Result<String, DecapodError> {
        if record.rule_id.trim().is_empty() || record.version_id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "requirement rule_id and version_id must be non-empty".to_string(),
            ));
        }
        let payload_json = serde_json::to_string(record)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let mut metadata = BTreeMap::new();
        metadata.insert("rule_id".to_string(), record.rule_id.clone());
        metadata.insert("version_id".to_string(), record.version_id.clone());
        let event_id = format!(
            "req:{}:{}:{}",
            record.rule_id,
            record.version_id,
            crate::core::ulid::new_ulid()
        );
        let audit = GovernanceAuditRecord {
            stream: "requirements".to_string(),
            event_id: event_id.clone(),
            actor: record.actor.clone(),
            op: format!(
                "requirement.{}",
                match record.status {
                    RequirementVersionStatus::Draft => "draft",
                    RequirementVersionStatus::Effective => "effective",
                    RequirementVersionStatus::Superseded => "superseded",
                    RequirementVersionStatus::Revoked => "revoked",
                }
            ),
            subject_id: Some(record.rule_id.clone()),
            recorded_at_secs: record.recorded_at_secs,
            payload_json,
            metadata,
        };
        let _ = self.append_control_record(&audit)?;
        if self.remote.is_some() {
            self.push_governance_stream("requirements")?;
        }
        Ok(event_id)
    }

    /// List all binding requirement version records from the local pinned ref without fetching.
    pub(crate) fn list_requirement_versions_local(
        &self,
    ) -> Result<Vec<RequirementVersionRecord>, DecapodError> {
        let commit_oid = self.resolve_governance_ref_oid("requirements")?;
        let records = self.list_control_records_at_oid(commit_oid.as_deref())?;
        let mut out: Vec<(String, RequirementVersionRecord)> = Vec::new();
        for rec in records {
            if let Ok(parsed) = serde_json::from_str::<RequirementVersionRecord>(&rec.payload_json)
            {
                let order_token = rec
                    .event_id
                    .rsplit(':')
                    .next()
                    .unwrap_or(&rec.event_id)
                    .to_string();
                out.push((order_token, parsed));
            }
        }
        // Deterministic chronological order (oldest first) so effective replacements apply cleanly,
        // including multiple transitions recorded within the same second.
        out.sort_by(|(tok_a, a), (tok_b, b)| {
            a.recorded_at_secs
                .cmp(&b.recorded_at_secs)
                .then_with(|| tok_a.cmp(tok_b))
                .then_with(|| a.rule_id.cmp(&b.rule_id))
                .then_with(|| a.version_id.cmp(&b.version_id))
        });
        Ok(out.into_iter().map(|(_, rec)| rec).collect())
    }

    /// Resolve the currently effective version for `rule_id` from local pinned governance state.
    ///
    /// - `Draft` versions never alter the effective version.
    /// - `Effective` versions replace any earlier effective version (even if wording repeats).
    /// - `Revoked` versions clear the effective version if they target the currently effective one.
    pub(crate) fn effective_requirement_version_local(
        &self,
        rule_id: &str,
    ) -> Result<Option<RequirementVersionRecord>, DecapodError> {
        let versions = self.list_requirement_versions_local()?;
        let mut current: Option<RequirementVersionRecord> = None;
        for ver in versions.into_iter().filter(|v| v.rule_id == rule_id) {
            match ver.status {
                RequirementVersionStatus::Draft => {}
                RequirementVersionStatus::Effective => {
                    current = Some(ver);
                }
                RequirementVersionStatus::Superseded => {
                    if current
                        .as_ref()
                        .is_some_and(|cur| cur.version_id == ver.version_id)
                    {
                        current = None;
                    }
                }
                RequirementVersionStatus::Revoked => {
                    if current
                        .as_ref()
                        .is_some_and(|cur| cur.version_id == ver.version_id)
                    {
                        current = None;
                    }
                }
            }
        }
        Ok(current)
    }

    /// Resolve the currently effective version for `rule_id`, syncing remote if configured.
    pub fn effective_requirement_version(
        &self,
        rule_id: &str,
    ) -> Result<Option<RequirementVersionRecord>, DecapodError> {
        if self.remote.is_some() {
            self.fetch_control_refs()?;
        }
        self.effective_requirement_version_local(rule_id)
    }

    fn list_control_records_at_oid(
        &self,
        commit_oid: Option<&str>,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        let Some(commit_oid) = commit_oid else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for seg_path in self
            .list_tree_paths(commit_oid, "note-data/active/writers")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
        {
            if let Some(seg_bytes) = self.read_blob_pooled(commit_oid, &seg_path)? {
                for rec in decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)? {
                    if rec.plane != DatagramPlane::ControlPlane {
                        continue;
                    }
                    if let Some(ref sha) = rec.overflow_sha256 {
                        let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                        if let Some(blob) = self.read_blob_pooled(commit_oid, &aux_rel)?
                            && let Ok(parsed) =
                                serde_json::from_slice::<GovernanceAuditRecord>(&blob)
                        {
                            out.push(parsed);
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            a.recorded_at_secs
                .cmp(&b.recorded_at_secs)
                .then_with(|| a.event_id.cmp(&b.event_id))
        });
        Ok(out)
    }

    /// Read one coherent active frontier snapshot plus lease-overlaid active tasks using
    /// at most one remote control-ref fetch (prevents N+1 SSH fetch storms in `todo fleet`).
    pub fn load_active_frontier_snapshot(
        &self,
    ) -> Result<(ActiveFrontierState, Vec<FrontierTask>), DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let frontier = self.load_frontier_raw()?;
        let mut overlaid = frontier.clone();
        let lease_refs = self.list_refs_with_oids(REF_LEASES_PREFIX)?;
        if !lease_refs.is_empty() {
            for (_, oid) in lease_refs {
                if let Some(bytes) = self.read_blob_pooled(&oid, "lease.json")?
                    && let Ok(lease) = serde_json::from_slice::<LeaseRefState>(&bytes)
                    && let Some(task) = overlaid.tasks.get_mut(&lease.task_id)
                {
                    task.assigned_to = Some(lease.agent_id);
                    task.lease_generation = lease.lease_generation;
                    task.lease_expires_at = Some(lease.lease_expires_at);
                    task.lease_authority = Some(lease.authority);
                    task.resource_locks = lease.resource_locks;
                    task.revision = task.revision.max(lease.revision);
                    if task.status == "open" {
                        task.status = "in_progress".to_string();
                    }
                }
            }
        }
        Ok((frontier, overlaid.tasks.into_values().collect()))
    }

    /// Strictly read-only, zero-network, zero-write exact task lookup from the local
    /// `<repo>.decapod` sidecar frontier and lease refs (#2881).
    ///
    /// Returns `(frontier_oid, task_if_active, is_terminal_in_frontier)` without ever
    /// fetching remote refs or mutating the sidecar repository.
    pub fn get_task_readonly_offline(
        &self,
        task_id: &str,
    ) -> Result<(Option<String>, Option<FrontierTask>, bool), DecapodError> {
        for _ in 0..3 {
            let (frontier_oid, frontier) = self.load_frontier_with_oid()?;
            let is_terminal =
                frontier.completed_ids.contains(task_id) || frontier.archived_ids.contains(task_id);
            match self.task_from_frontier_checked(frontier_oid.as_deref(), &frontier, task_id) {
                Ok(found) => return Ok((frontier_oid, found, is_terminal)),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("WORK_CLAIM_OBSERVATION_CHANGED:") =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(DecapodError::ValidationError(
            "WORK_CLAIM_OBSERVATION_CHANGED: sidecar frontier or lease changed repeatedly during read-only task observation"
                .to_string(),
        ))
    }

    /// Strictly read-only, zero-network, zero-write bounded active frontier listing (#2881).
    ///
    /// Returns `(frontier_oid, tasks_capped_to_limit, truncated)` sorted by `id ASC`.
    pub fn list_active_readonly_offline(
        &self,
        limit: usize,
    ) -> Result<(Option<String>, Vec<FrontierTask>, bool), DecapodError> {
        let capped = limit.clamp(1, 1024);
        let (frontier_oid, mut frontier) = self.load_frontier_with_oid()?;
        let lease_refs = self.list_refs_with_oids(REF_LEASES_PREFIX)?;
        for (_, oid) in lease_refs {
            if let Some(bytes) = self.read_blob_pooled(&oid, "lease.json")?
                && let Ok(lease) = serde_json::from_slice::<LeaseRefState>(&bytes)
                && let Some(task) = frontier.tasks.get_mut(&lease.task_id)
            {
                task.assigned_to = Some(lease.agent_id);
                task.lease_generation = lease.lease_generation;
                task.lease_expires_at = Some(lease.lease_expires_at);
                task.lease_authority = Some(lease.authority);
                task.resource_locks = lease.resource_locks;
                task.revision = task.revision.max(lease.revision);
                if task.status == "open" {
                    task.status = "in_progress".to_string();
                }
            }
        }
        let truncated = frontier.tasks.len() > capped;
        let tasks: Vec<FrontierTask> = frontier.tasks.into_values().take(capped).collect();
        Ok((frontier_oid, tasks, truncated))
    }

    /// List all live task lease refs (`refs/decapod/leases/*`).
    pub fn list_active_leases(&self) -> Result<Vec<LeaseRefState>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let map = self.load_all_live_leases()?;
        Ok(map.into_values().map(|(_, l)| l).collect())
    }

    /// List all unreconciled offline provisional lease refs (`refs/decapod/provisional/leases/*`).
    pub fn list_provisional_leases(&self) -> Result<Vec<LeaseRefState>, DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (ref_name, _) in self.list_refs_with_oids(REF_PROVISIONAL_LEASES_PREFIX)? {
            if let Some((_, lease)) = self.read_lease_ref(&ref_name)? {
                out.push(lease);
            }
        }
        Ok(out)
    }

    /// List all active resource locks (`refs/decapod/resources/*`).
    pub fn list_resource_locks(&self) -> Result<Vec<ResourceLockState>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let mut out = Vec::new();
        for (_, oid) in self.list_refs_with_oids(REF_RESOURCES_PREFIX)? {
            if let Some(bytes) = self.read_blob_pooled(&oid, "resource.json")?
                && let Ok(lock) = serde_json::from_slice::<ResourceLockState>(&bytes)
            {
                out.push(lock);
            }
        }
        Ok(out)
    }

    /// Record agent presence on a disjoint per-agent ref (`refs/decapod/presence/<agent-id>`).
    ///
    /// Debounces remote pushes against `sync_interval_secs` when the agent's status is unchanged
    /// so routine CLI reads/status do not spam GitHub SSH pushes.
    pub fn record_presence(
        &self,
        agent_id: &str,
        status: &str,
        now_secs: u64,
    ) -> Result<PresenceRecord, DecapodError> {
        let agent = agent_id.trim();
        if agent.is_empty() {
            return Err(DecapodError::ValidationError(
                "record_presence requires non-empty agent_id".to_string(),
            ));
        }
        let slug = sanitize_ref_segment(agent);
        let pref = format!("{REF_PRESENCE_PREFIX}/{slug}");
        let ts = format!("{now_secs}Z");
        let prev: Option<PresenceRecord> = self
            .resolve_ref_fast(&pref)?
            .and_then(|oid| self.read_blob_pooled(&oid, "presence.json").ok().flatten())
            .and_then(|bytes| serde_json::from_slice::<PresenceRecord>(&bytes).ok());

        let should_push = if self.remote.is_none() || self.is_cloud_memoria() {
            false
        } else if self.sync_interval_secs == 0 {
            true
        } else if let Some(ref p) = prev {
            if p.status != status {
                true
            } else if let Some(pushed_at) = p.last_pushed_at_secs {
                now_secs.saturating_sub(pushed_at) >= self.sync_interval_secs
            } else {
                true
            }
        } else {
            true
        };

        let rec = PresenceRecord {
            agent_id: agent.to_string(),
            last_seen: ts.clone(),
            status: status.to_string(),
            updated_at: ts,
            recorded_at_secs: now_secs,
            last_pushed_at_secs: if should_push {
                Some(now_secs)
            } else {
                prev.and_then(|p| p.last_pushed_at_secs)
            },
        };
        let bytes =
            serde_json::to_vec(&rec).map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let _ = self.commit_files_to_ref_internal(
            &format!("pres-{slug}"),
            &pref,
            &[("presence.json".to_string(), bytes)],
            Vec::new(),
            &format!("presence: {agent} ({status})"),
        )?;
        if should_push {
            let _ = self.push_ref_best_effort(&pref);
        }
        self.record_machine_activity_best_effort();
        Ok(rec)
    }

    /// Fetch disjoint per-machine descriptors (`refs/decapod/machines/*`) from
    /// remote WITHOUT `--prune` so locally registered offline machines are never
    /// discarded before syncing.
    pub fn sync_machine_refs(&self) -> Result<(), DecapodError> {
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, false)?;
        let _ = git_in_dir(
            &self.repo_root,
            &[
                "fetch",
                "--no-tags",
                remote.as_str(),
                "+refs/decapod/machines/*:refs/decapod/machines/*",
            ],
            &[],
        );
        Ok(())
    }

    /// Record or heartbeat the current host on its disjoint ref
    /// `refs/decapod/machines/<machine_id>`, debounced host-locally under
    /// `<project>.decapod/.local/machine-heartbeat.json` (`#2775`).
    pub fn record_machine_activity_debounced(
        &self,
        debounce_secs: u64,
        now_secs: u64,
    ) -> Result<Option<MachineDescriptor>, DecapodError> {
        let local_dir = self.repo_root.join(".local");
        let fallback_path = local_dir.join("host-fallback-id");
        let identity =
            crate::core::host_identity::resolve_host_identity(Some(&fallback_path), None)
                .map_err(DecapodError::ValidationError)?;
        let mref = format!(
            "{REF_MACHINES_PREFIX}/{}",
            sanitize_ref_segment(&identity.machine_id)
        );
        let heartbeat_path = local_dir.join("machine-heartbeat.json");

        // Check host-local debounce watermark before touching Git refs.
        if debounce_secs > 0
            && let Ok(raw) = fs::read(&heartbeat_path)
            && let Ok(hb) = serde_json::from_slice::<LocalMachineHeartbeat>(&raw)
            && hb.machine_id == identity.machine_id
            && now_secs.saturating_sub(hb.last_recorded_secs) < debounce_secs
            && resolve_ref_opt(&self.repo_root, &mref)
                .ok()
                .flatten()
                .is_some()
        {
            return Ok(None);
        }

        let existing = self.read_machine_descriptor(&mref)?;
        let first_seen_secs = existing
            .as_ref()
            .map(|e| e.first_seen_secs)
            .unwrap_or(now_secs);
        let desc = MachineDescriptor {
            schema_version: MACHINE_DESCRIPTOR_SCHEMA.to_string(),
            machine_id: identity.machine_id.clone(),
            os_arch: identity.os_arch,
            client_version: env!("CARGO_PKG_VERSION").to_string(),
            identity_source: identity.source.as_str().to_string(),
            first_seen_secs,
            last_seen_secs: now_secs,
            status: MachineStatus::Active,
            retired_at_secs: None,
            retired_by: None,
        };
        let bytes =
            serde_json::to_vec(&desc).map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        {
            let _ref_lock = acquire_local_sidecar_ref_lock(
                &self.repo_root,
                &format!("machine-{}", sanitize_ref_segment(&identity.machine_id)),
            )?;
            let _ = commit_files_to_writer_ref(
                &self.repo_root,
                &mref,
                &[("machine.json".to_string(), bytes)],
                &format!("machine: active {}", &identity.machine_id[..12]),
            )
            .map_err(DecapodError::ValidationError)?;
        }
        if self.remote.is_some() {
            let _ = self.push_ref_best_effort(&mref);
        }
        let _ = fs::create_dir_all(&local_dir);
        if let Ok(hb_bytes) = serde_json::to_vec(&LocalMachineHeartbeat {
            machine_id: identity.machine_id,
            last_recorded_secs: now_secs,
        }) {
            let tmp = heartbeat_path.with_extension(format!("tmp-{}", std::process::id()));
            if fs::write(&tmp, hb_bytes).is_ok() {
                let _ = fs::rename(&tmp, &heartbeat_path);
            }
        }
        Ok(Some(desc))
    }

    fn record_machine_activity_best_effort(&self) {
        if std::env::var("DECAPOD_DISABLE_MACHINE_REGISTRATION").as_deref() == Ok("1") {
            return;
        }
        let _ = self.record_machine_activity_debounced(
            DEFAULT_MACHINE_HEARTBEAT_DEBOUNCE_SECS,
            now_unix_secs(),
        );
    }

    fn read_machine_descriptor(
        &self,
        ref_name: &str,
    ) -> Result<Option<MachineDescriptor>, DecapodError> {
        let Some(oid) =
            resolve_ref_opt(&self.repo_root, ref_name).map_err(DecapodError::ValidationError)?
        else {
            return Ok(None);
        };
        let mut reader =
            GitBatchReader::open(&self.repo_root).map_err(DecapodError::ValidationError)?;
        let Some(bytes) = reader
            .read_blob(&oid, "machine.json")
            .map_err(DecapodError::ValidationError)?
        else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// List all per-repository machine descriptors across `refs/decapod/machines/*`.
    pub fn list_machine_descriptors(&self) -> Result<Vec<MachineDescriptor>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.sync_machine_refs();
        }
        let mut reader =
            GitBatchReader::open(&self.repo_root).map_err(DecapodError::ValidationError)?;
        let mut out = Vec::new();
        for (_, oid) in self.list_refs_with_oids(REF_MACHINES_PREFIX)? {
            if let Some(bytes) = reader
                .read_blob(&oid, "machine.json")
                .map_err(DecapodError::ValidationError)?
                && let Ok(desc) = serde_json::from_slice::<MachineDescriptor>(&bytes)
            {
                out.push(desc);
            }
        }
        out.sort_by(|a, b| {
            b.last_seen_secs
                .cmp(&a.last_seen_secs)
                .then_with(|| a.machine_id.cmp(&b.machine_id))
        });
        Ok(out)
    }

    /// Retire a machine descriptor monotonically by committing `status = retired`
    /// onto `refs/decapod/machines/<machine_id>` and syncing best-effort to remote.
    pub fn retire_machine(
        &self,
        machine_id: &str,
        retired_by: &str,
        now_secs: u64,
    ) -> Result<MachineDescriptor, DecapodError> {
        let id = machine_id.trim();
        if id.is_empty() {
            return Err(DecapodError::ValidationError(
                "retire_machine requires non-empty machine_id".to_string(),
            ));
        }
        if self.remote.is_some() {
            let _ = self.sync_machine_refs();
        }
        let mref = format!("{REF_MACHINES_PREFIX}/{}", sanitize_ref_segment(id));
        let mut desc = self.read_machine_descriptor(&mref)?.ok_or_else(|| {
            DecapodError::NotFound(format!("machine descriptor '{id}' not found in sidecar"))
        })?;
        desc.status = MachineStatus::Retired;
        desc.retired_at_secs = Some(now_secs);
        desc.retired_by = Some(retired_by.trim().to_string());
        let bytes =
            serde_json::to_vec(&desc).map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        {
            let _ref_lock = acquire_local_sidecar_ref_lock(
                &self.repo_root,
                &format!("machine-{}", sanitize_ref_segment(id)),
            )?;
            let _ = commit_files_to_writer_ref(
                &self.repo_root,
                &mref,
                &[("machine.json".to_string(), bytes)],
                &format!("machine: retire {}", &id[..id.len().min(12)]),
            )
            .map_err(DecapodError::ValidationError)?;
        }
        if self.remote.is_some() {
            let _ = self.push_ref_best_effort(&mref);
        }
        // Clear host-local heartbeat if retiring current machine so future writes re-evaluate cleanly.
        let hb_path = self.repo_root.join(".local").join("machine-heartbeat.json");
        if let Ok(raw) = fs::read(&hb_path)
            && let Ok(hb) = serde_json::from_slice::<LocalMachineHeartbeat>(&raw)
            && hb.machine_id == id
        {
            let _ = fs::remove_file(&hb_path);
        }
        Ok(desc)
    }

    /// List recorded agent presence across all disjoint `refs/decapod/presence/*` refs.
    pub fn list_presence(
        &self,
        agent_filter: Option<&str>,
    ) -> Result<Vec<PresenceRecord>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let mut out = Vec::new();
        for (_, oid) in self.list_refs_with_oids(REF_PRESENCE_PREFIX)? {
            if let Some(bytes) = self.read_blob_pooled(&oid, "presence.json")?
                && let Ok(rec) = serde_json::from_slice::<PresenceRecord>(&bytes)
                && agent_filter.is_none_or(|f| f == rec.agent_id)
            {
                out.push(rec);
            }
        }
        out.sort_by(|a, b| {
            b.recorded_at_secs
                .cmp(&a.recorded_at_secs)
                .then_with(|| a.agent_id.cmp(&b.agent_id))
        });
        Ok(out)
    }

    /// Register a host machine on a disjoint per-machine ref (`refs/decapod/machines/<machine-id>`).
    pub fn register_machine(
        &self,
        machine_id: &str,
        hostname: &str,
        now_secs: u64,
    ) -> Result<MachineRegistrationRecord, DecapodError> {
        let mid = machine_id.trim();
        if mid.is_empty() {
            return Err(DecapodError::ValidationError(
                "register_machine requires non-empty machine_id".to_string(),
            ));
        }
        let slug = sanitize_ref_segment(mid);
        let mref = format!("{REF_MACHINES_PREFIX}/{slug}");
        let host = if hostname.trim().is_empty() {
            mid.to_string()
        } else {
            hostname.trim().to_string()
        };

        let (rec, should_push) = {
            let _ref_lock =
                acquire_local_sidecar_ref_lock(&self.repo_root, &format!("machine-{slug}"))?;
            let prev: Option<MachineRegistrationRecord> = self
                .resolve_ref_fast(&mref)?
                .and_then(|oid| self.read_blob_pooled(&oid, "machine.json").ok().flatten())
                .and_then(|bytes| serde_json::from_slice::<MachineRegistrationRecord>(&bytes).ok());

            let should_push = if self.remote.is_none() {
                false
            } else if self.sync_interval_secs == 0 {
                true
            } else if let Some(ref p) = prev {
                if p.hostname != host {
                    true
                } else if let Some(pushed_at) = p.last_pushed_at_secs {
                    now_secs.saturating_sub(pushed_at) >= self.sync_interval_secs
                } else {
                    true
                }
            } else {
                true
            };

            let rec = MachineRegistrationRecord {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                machine_id: mid.to_string(),
                hostname: host,
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                last_seen_secs: now_secs,
                last_pushed_at_secs: if should_push {
                    Some(now_secs)
                } else {
                    prev.and_then(|p| p.last_pushed_at_secs)
                },
            };
            let bytes = serde_json::to_vec(&rec)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let _ = commit_files_to_writer_ref(
                &self.repo_root,
                &mref,
                &[("machine.json".to_string(), bytes)],
                &format!("machine.register: {mid}"),
            )
            .map_err(DecapodError::ValidationError)?;
            (rec, should_push)
        };
        if should_push {
            let _ = self.push_ref_best_effort(&mref);
        }
        Ok(rec)
    }

    /// Best-effort self-registration of the current host on sidecar writes (debounced locally).
    fn register_current_machine_best_effort(&self) {
        let host = std::env::var("DECAPOD_MACHINE_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("HOSTNAME")
                    .or_else(|_| std::env::var("COMPUTERNAME"))
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| format!("host-{}-{}", std::env::consts::OS, std::env::consts::ARCH));
        let now = now_unix_secs();
        let slug = sanitize_ref_segment(&host);
        let mref = format!("{REF_MACHINES_PREFIX}/{slug}");
        if let Ok(Some(oid)) = self.resolve_ref_fast(&mref)
            && let Ok(Some(bytes)) = self.read_blob_pooled(&oid, "machine.json")
            && let Ok(prev) = serde_json::from_slice::<MachineRegistrationRecord>(&bytes)
            && now.saturating_sub(prev.last_seen_secs) < self.sync_interval_secs.max(60)
        {
            return;
        }
        let _ = self.register_machine(&host, &host, now);
    }

    /// List all registered machines across disjoint `refs/decapod/machines/*` refs.
    pub fn list_machines(&self) -> Result<Vec<MachineRegistrationRecord>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.sync_control_refs(false);
        }
        let mut reader =
            GitBatchReader::open(&self.repo_root).map_err(DecapodError::ValidationError)?;
        let mut out = Vec::new();
        for (_, oid) in self.list_refs_with_oids(REF_MACHINES_PREFIX)? {
            if let Some(bytes) = reader
                .read_blob(&oid, "machine.json")
                .map_err(DecapodError::ValidationError)?
                && let Ok(rec) = serde_json::from_slice::<MachineRegistrationRecord>(&bytes)
            {
                out.push(rec);
            }
        }
        out.sort_by(|a, b| {
            b.last_seen_secs
                .cmp(&a.last_seen_secs)
                .then_with(|| a.machine_id.cmp(&b.machine_id))
        });
        Ok(out)
    }

    /// Mirror bounded task-level provenance flow taints onto `refs/decapod/taints/<task-scope-hash>`
    /// using monotonic union-merge so cross-machine handoffs cannot strip sensitive taint labels.
    pub fn mirror_task_flow_taint(
        &self,
        record: &MirroredTaskFlowTaint,
    ) -> Result<MirroredTaskFlowTaint, DecapodError> {
        let scope = record.task_scope_hash.trim();
        if scope.is_empty() {
            return Err(DecapodError::ValidationError(
                "mirror_task_flow_taint requires non-empty task_scope_hash".to_string(),
            ));
        }
        let slug = sanitize_ref_segment(scope);
        let tref = format!("{REF_TAINTS_PREFIX}/{slug}");
        let merged = {
            let _ref_lock =
                acquire_local_sidecar_ref_lock(&self.repo_root, &format!("taint-{slug}"))?;
            let existing: Option<MirroredTaskFlowTaint> = self
                .resolve_ref_fast(&tref)?
                .and_then(|oid| self.read_blob_pooled(&oid, "taint.json").ok().flatten())
                .and_then(|bytes| serde_json::from_slice::<MirroredTaskFlowTaint>(&bytes).ok());

            let mut out = existing.unwrap_or_else(|| MirroredTaskFlowTaint {
                schema_version: record.schema_version.clone(),
                task_scope_hash: scope.to_string(),
                org_id: record.org_id.clone(),
                repo_id: record.repo_id.clone(),
                labels: BTreeSet::new(),
                source_operation_ids: Vec::new(),
                updated_at_epoch: record.updated_at_epoch,
                plane: AuthorityPlane::ControlPlane,
            });
            for lbl in &record.labels {
                out.labels.insert(lbl.clone());
            }
            for op_id in &record.source_operation_ids {
                if !out.source_operation_ids.contains(op_id) {
                    out.source_operation_ids.push(op_id.clone());
                }
            }
            out.updated_at_epoch = out.updated_at_epoch.max(record.updated_at_epoch);
            out.plane = AuthorityPlane::ControlPlane;
            let bytes = serde_json::to_vec(&out)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let _ = commit_files_to_writer_ref(
                &self.repo_root,
                &tref,
                &[("taint.json".to_string(), bytes)],
                &format!("taint.mirror: {slug}"),
            )
            .map_err(DecapodError::ValidationError)?;
            out
        };
        if self.remote.is_some() {
            let _ = self.push_ref_best_effort(&tref);
        }
        self.register_current_machine_best_effort();
        Ok(merged)
    }

    /// Read cross-machine mirrored task flow taint from `refs/decapod/taints/<task-scope-hash>`.
    pub fn read_mirrored_task_flow_taint(
        &self,
        task_scope_hash: &str,
    ) -> Result<Option<MirroredTaskFlowTaint>, DecapodError> {
        let scope = task_scope_hash.trim();
        if scope.is_empty() {
            return Ok(None);
        }
        if self.remote.is_some() {
            let _ = self.sync_control_refs(false);
        }
        let slug = sanitize_ref_segment(scope);
        let tref = format!("{REF_TAINTS_PREFIX}/{slug}");
        let Some(oid) = self.resolve_ref_fast(&tref)? else {
            return Ok(None);
        };
        let Some(bytes) = self.read_blob_pooled(&oid, "taint.json")? else {
            return Ok(None);
        };
        let parsed = serde_json::from_slice::<MirroredTaskFlowTaint>(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt mirrored taint.json: {e}"))
        })?;
        Ok(Some(parsed))
    }

    /// Fetch all disjoint agent/external writer refs (`refs/decapod/writers/*`) from remote.
    pub fn fetch_writer_refs(&self) -> Result<(), DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(());
        }
        let Some(ref remote) = self.remote else {
            return Ok(());
        };
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, false)?;
        fetch_targeted_refs(
            &self.repo_root,
            remote,
            &["+refs/decapod/writers/*:refs/decapod/writers/*"],
            false,
        )
        .map_err(DecapodError::ValidationError)
    }

    /// Push a single agent's disjoint writer ref to remote (zero cross-agent contention).
    pub fn push_writer_ref(&self, writer_id: &str) -> Result<usize, DecapodError> {
        if self.is_cloud_memoria() {
            return Ok(0);
        }
        let Some(ref remote) = self.remote else {
            return Ok(0);
        };
        let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, true)?;
        let wref = writer_ref_name(REF_WRITERS_PREFIX, &sanitize_ref_segment(writer_id))
            .map_err(DecapodError::ValidationError)?;
        push_writer_ref_with_retry(&self.repo_root, remote, &wref, 5)
            .map_err(DecapodError::ValidationError)
    }

    /// Inspect live counts and disk usage of this state repository.
    pub fn status(&self) -> Result<SidecarStatusReport, DecapodError> {
        let frontier = self.load_frontier_raw()?;
        let leases = self.list_refs_under(REF_LEASES_PREFIX)?;
        let provisional = if self.is_cloud_memoria() {
            Vec::new()
        } else {
            self.list_refs_under(REF_PROVISIONAL_LEASES_PREFIX)?
        };
        let resources = self.list_refs_under(REF_RESOURCES_PREFIX)?;
        let writers = self.list_refs_under(REF_WRITERS_PREFIX)?;
        let governance = self.list_refs_under(REF_GOVERNANCE_PREFIX)?;
        let approvals = self.list_approvals()?;
        let (is_bare, remote_name, remote_url, disk_bytes) = if let Some(driver) = &self.cloud {
            (
                true,
                Some("memoria-cloud".to_string()),
                Some(format!("memoria-cloud://{}", driver.project_id())),
                0u64,
            )
        } else {
            let remote_url = self.remote.as_deref().and_then(|r| {
                git_in_dir(&self.repo_root, &["remote", "get-url", r], &[])
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).trim().to_string())
                    .filter(|s| !s.is_empty())
            });
            (
                is_bare_git_repository(&self.repo_root),
                self.remote.clone(),
                remote_url,
                dir_size_bytes(&self.repo_root),
            )
        };
        let frontier_serialized_bytes = serde_json::to_vec(&frontier).map(|v| v.len()).unwrap_or(0);
        Ok(SidecarStatusReport {
            schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
            state_repo_path: self.repo_root.clone(),
            is_bare,
            remote_name,
            remote_url,
            active_tasks: frontier.tasks.len(),
            active_leases: leases.len(),
            provisional_leases: provisional.len(),
            resource_locks: resources.len(),
            writer_refs: writers.len(),
            governance_streams: governance.len(),
            completed_tasks_tracked: frontier.completed_ids.len(),
            archived_task_count: frontier.archived_task_count,
            actual_closed_task_count: frontier.actual_closed_task_count,
            seeded_archive_count: frontier.seeded_archive_count,
            migrated_terminal_count: frontier.migrated_terminal_count,
            frontier_serialized_bytes,
            policy_approvals: approvals.len(),
            disk_bytes,
        })
    }

    // ------------------------------------------------------------------------
    // Plane 2: Knowledge Plane (Disjoint Per-Agent & External Memoria Writers)
    // ------------------------------------------------------------------------

    /// Capture an advisory engineering/project note onto the writer's disjoint Git ref
    /// (`refs/decapod/writers/<writer-id>`) using `memoria-core` Glacier v2 encoding +
    /// SHA-256 verified overflow blobs for bodies exceeding 240 bytes.
    ///
    /// Hard authority invariant: ALWAYS stamps `DatagramPlane::AdvisoryMemory`.
    pub fn capture_advisory_and_sync(
        &self,
        input: &AdvisoryKnowledgeInput,
        push_to_remote: bool,
    ) -> Result<(String, String), DecapodError> {
        self.capture_advisory_with_metadata(
            input,
            &AdvisoryKnowledgeMetadata::default(),
            push_to_remote,
        )
    }

    /// Capture an advisory engineering/project note with rich Decapod knowledge metadata
    /// (`id`, `scope`, `merge_key`, `supersedes_id`, `status`, `ttl_policy`, `expires_ts`,
    /// `claim_id`) onto the writer's disjoint Git ref (`refs/decapod/writers/<writer-id>`).
    ///
    /// Hard authority invariant: ALWAYS stamps `DatagramPlane::AdvisoryMemory`.
    pub fn capture_advisory_with_metadata(
        &self,
        input: &AdvisoryKnowledgeInput,
        meta_ext: &AdvisoryKnowledgeMetadata,
        push_to_remote: bool,
    ) -> Result<(String, String), DecapodError> {
        let writer_slug = sanitize_ref_segment(&input.writer_id);
        let wref = writer_ref_name(REF_WRITERS_PREFIX, &writer_slug)
            .map_err(DecapodError::ValidationError)?;

        let record_id = RecordId::generate(&writer_slug);
        let combined = if input.title.trim().is_empty() {
            input.body.trim().to_string()
        } else if input.body.trim().is_empty() {
            input.title.trim().to_string()
        } else {
            format!("{}: {}", input.title.trim(), input.body.trim())
        };
        if combined.is_empty() {
            return Err(DecapodError::ValidationError(
                "advisory knowledge entry must have non-empty title or body".to_string(),
            ));
        }

        // Preserve Memoria's canonical 256-byte datagram contract: keep inline payload <= 240B
        // and store full structured JSON envelope in SHA-256 content-addressed aux overflow blob.
        let summary_payload = truncate_utf8(&combined, MAX_DATAGRAM_PAYLOAD_BYTES);
        let envelope = serde_json::json!({
            "schema_version": "decapod.advisory-knowledge.v1",
            "plane": "advisory_memory",
            "id": meta_ext.id,
            "writer_id": input.writer_id,
            "title": input.title,
            "body": input.body,
            "source": input.source,
            "scope": meta_ext.scope,
            "merge_key": meta_ext.merge_key,
            "supersedes_id": meta_ext.supersedes_id,
            "status": meta_ext.status,
            "ttl_policy": meta_ext.ttl_policy,
            "expires_ts": meta_ext.expires_ts,
            "claim_id": meta_ext.claim_id,
            "tags": input.tags,
            "edges": input.edges,
            "event_time_secs": input.event_time_secs,
        });
        let overflow_bytes = serde_json::to_vec(&envelope)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let overflow_sha = sha256_hex(&overflow_bytes);

        let mut meta = Metadata::default();
        meta.set(NodeKind::Note);
        meta.set(Sensitivity::Internal);

        let rec = GlacierV2Record {
            record_id,
            legacy_id: None,
            plane: DatagramPlane::AdvisoryMemory,
            metadata_bits: meta.bits(),
            metadata_present: meta.presence(),
            time_unix: input.event_time_secs,
            source_id: fnv1a32(&input.source),
            labels: input.tags.iter().map(|t| fnv1a32(t)).collect(),
            payload: summary_payload,
            provenance: input.source.clone(),
            bitemporal: Some(GlacierBitemporal {
                valid_from_unix: Some(input.event_time_secs),
                valid_until_unix: None,
                recorded_at_unix: now_unix_secs(),
                status: GlacierBitemporalStatus::Active,
                superseded_by: None,
            }),
            overflow_sha256: Some(overflow_sha.clone()),
            overflow_len: overflow_bytes.len() as u64,
            redacted: false,
        };
        rec.validate().map_err(DecapodError::ValidationError)?;

        let seg_rel = format!(
            "note-data/active/writers/{}/{}.seg",
            writer_slug,
            record_id.to_hex()
        );
        let aux_rel = format!("note-data/aux/{}/{overflow_sha}.blob", &overflow_sha[..2]);
        let index_row = crate::core::memoria_cloud::build_glacier_lookup_row(
            &rec,
            &input.writer_id,
            &seg_rel,
            meta_ext.id.as_deref(),
            Some(&meta_ext.scope),
            meta_ext.merge_key.as_deref(),
            meta_ext.supersedes_id.as_deref(),
            &input.title,
            &input.body,
        )?;
        let seg_bytes = encode_v2_records(&[rec]);

        let commit_oid = self.commit_files_to_ref_internal(
            &format!("writer-{writer_slug}"),
            &wref,
            &[(seg_rel, seg_bytes), (aux_rel, overflow_bytes)],
            vec![index_row],
            &format!(
                "advisory: {} ({})",
                truncate_utf8(&input.title, 60),
                record_id.to_hex()
            ),
        )?;

        if push_to_remote && self.remote.is_some() {
            let _ = self.push_writer_ref(&writer_slug)?;
        }

        self.record_machine_activity_best_effort();
        Ok((record_id.to_hex(), commit_oid))
    }

    /// Capture a note from an external non-coding Memoria agent (e.g. voice/chat/notes agent)
    /// directly into `<repo>.decapod` with ZERO project codebase access.
    pub fn capture_external_memoria_note(
        &self,
        external_agent_id: &str,
        title: &str,
        body: &str,
        tags: &[String],
        push_to_remote: bool,
    ) -> Result<(String, String), DecapodError> {
        let input = AdvisoryKnowledgeInput {
            writer_id: format!("external-{external_agent_id}"),
            title: title.to_string(),
            body: body.to_string(),
            source: format!("memoria:external:{external_agent_id}"),
            tags: tags.to_vec(),
            edges: Vec::new(),
            event_time_secs: now_unix_secs(),
        };
        self.capture_advisory_and_sync(&input, push_to_remote)
    }

    /// List all advisory knowledge entries across all disjoint writer refs, collapsing
    /// multiple revisions sharing the same logical `entry_id` to the newest record.
    pub fn list_advisory_entries(&self) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_writer_refs();
        }
        self.list_advisory_entries_local()
    }

    /// List all advisory knowledge entries from the local sidecar writer refs
    /// (`refs/decapod/writers/*`) without issuing a remote fetch.
    pub fn list_advisory_entries_local(&self) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError> {
        let writers = self.list_refs_with_oids(REF_WRITERS_PREFIX)?;
        if writers.is_empty() {
            return Ok(Vec::new());
        }

        let mut raw_hits = Vec::new();
        let mut seen_record_ids: HashSet<RecordId> = HashSet::new();

        for (wref, commit_oid) in writers {
            let writer_id = wref
                .strip_prefix(&format!("{REF_WRITERS_PREFIX}/"))
                .unwrap_or(&wref)
                .to_string();
            for seg_path in self
                .list_tree_paths(&commit_oid, "note-data/active/writers")?
                .into_iter()
                .filter(|p| p.ends_with(".seg"))
            {
                let Some(seg_bytes) = self.read_blob_pooled(&commit_oid, &seg_path)? else {
                    continue;
                };
                for rec in decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)? {
                    if rec.redacted || rec.plane != DatagramPlane::AdvisoryMemory {
                        continue;
                    }
                    if !seen_record_ids.insert(rec.record_id) {
                        continue;
                    }
                    let hit = decode_advisory_hit(self, &wref, &commit_oid, &writer_id, &rec)?;
                    raw_hits.push(hit);
                }
            }
        }

        // Collapse multiple versions sharing the same explicit `entry_id` to the latest record.
        raw_hits.sort_by(|a, b| {
            a.recorded_at_secs
                .cmp(&b.recorded_at_secs)
                .then_with(|| a.record_id.cmp(&b.record_id))
        });
        let mut by_key: BTreeMap<String, AdvisoryKnowledgeHit> = BTreeMap::new();
        for hit in raw_hits {
            let key = hit
                .entry_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hit.record_id.clone());
            by_key.insert(key, hit);
        }
        let mut out: Vec<AdvisoryKnowledgeHit> = by_key.into_values().collect();
        out.sort_by(|a, b| {
            b.recorded_at_secs
                .cmp(&a.recorded_at_secs)
                .then_with(|| a.record_id.cmp(&b.record_id))
        });
        Ok(out)
    }

    /// Retrieve a single advisory knowledge entry by logical `id` (or `record_id` hex).
    pub fn get_advisory_entry(
        &self,
        id: &str,
    ) -> Result<Option<AdvisoryKnowledgeHit>, DecapodError> {
        let target = id.trim();
        if target.is_empty() {
            return Ok(None);
        }
        let entries = self.list_advisory_entries()?;
        Ok(entries
            .into_iter()
            .find(|h| h.entry_id.as_deref() == Some(target) || h.record_id == target))
    }

    /// Edit mutable metadata on an active frontier task with optional revision CAS check.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_task(
        &self,
        task_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        owner: Option<&str>,
        category: Option<&str>,
        expected_revision: Option<u64>,
        now_secs: u64,
    ) -> Result<FrontierTask, DecapodError> {
        self.mutate_frontier_cas(&format!("todo.edit {task_id}"), |frontier| {
            let Some(task) = frontier.tasks.get_mut(task_id) else {
                return Err(DecapodError::NotFound(format!(
                    "task '{task_id}' not found in active frontier"
                )));
            };
            if let Some(exp) = expected_revision
                && task.revision != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    task.revision,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            if let Some(t) = title {
                task.title = t.to_string();
            }
            if let Some(d) = description {
                task.description = d.to_string();
            }
            if let Some(o) = owner {
                task.owner = o.to_string();
            }
            if let Some(c) = category {
                task.category = c.to_string();
            }
            task.revision += 1;
            task.updated_at = now_secs;
            let updated = task.clone();
            frontier.expired_lease_continuity.remove(task_id);
            Ok(updated)
        })
    }

    /// Archive an active task: removes it from hot frontier, records an archived
    /// completion receipt in `refs/decapod/governance/tasks`, and deletes any lease/locks.
    pub fn archive_task(
        &self,
        task_id: &str,
        actor: &str,
        expected_revision: Option<u64>,
        now_secs: u64,
    ) -> Result<TaskCompletionReceipt, DecapodError> {
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write()?;
            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            let Some(task) = frontier.tasks.get(task_id).cloned() else {
                return Err(DecapodError::NotFound(format!(
                    "task '{task_id}' not found in active frontier"
                )));
            };
            let lease_ref = task_lease_ref(task_id);
            let existing_lease = self.read_lease_ref(&lease_ref)?;
            let current_rev = existing_lease
                .as_ref()
                .map(|(_, l)| task.revision.max(l.revision))
                .unwrap_or(task.revision);
            if let Some(exp) = expected_revision
                && current_rev != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    current_rev,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            if let Some((_, ref lease)) = existing_lease
                && lease.lease_expires_at > now_secs
                && lease.agent_id != actor
                && !actor.is_empty()
                && actor != "decapod"
            {
                return Err(DecapodError::ValidationError(format!(
                    "TASK_LEASE_HELD: task '{task_id}' is actively leased by '{}'",
                    lease.agent_id
                )));
            }

            frontier.tasks.remove(task_id);
            frontier.expired_lease_continuity.remove(task_id);
            frontier.completed_ids.remove(task_id);
            if frontier_references_task(&frontier, task_id) {
                frontier.archived_ids.insert(task_id.to_string());
            } else {
                frontier.archived_ids.remove(task_id);
            }
            frontier.archived_task_count += 1;
            frontier.actual_closed_task_count += 1;
            self.prune_unreferenced_cold_completed_ids(&mut frontier, &task.depends_on);
            let frontier_bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_frontier_oid = self.create_unattached_commit(
                frontier_oid.as_deref(),
                &[("frontier/active.json".to_string(), frontier_bytes)],
                &format!("todo.archive {task_id} by {actor}"),
            )?;

            let lease_gen = existing_lease
                .as_ref()
                .map(|(_, l)| l.lease_generation)
                .unwrap_or(task.lease_generation);
            let final_revision = current_rev + 1;
            let archive_provenance = TaskCompletionProvenance {
                verification_status: Some("ARCHIVED".to_string()),
                ..TaskCompletionProvenance::default()
            };
            let (archive_ref, archive_base, new_archive_oid, receipt) = self
                .build_task_archive_commit(
                    &task,
                    "archived",
                    actor,
                    lease_gen,
                    final_revision,
                    "archived",
                    &archive_provenance,
                    now_secs,
                    None,
                )?;

            let mut ops = vec![
                RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                },
                RefCasOp::Update {
                    ref_name: archive_ref,
                    new_oid: new_archive_oid,
                    expected_old_oid: archive_base,
                },
            ];
            if let Some((lease_oid, lease)) = existing_lease {
                ops.push(RefCasOp::Delete {
                    ref_name: lease_ref,
                    expected_old_oid: lease_oid,
                });
                for res_key in &lease.resource_locks {
                    let res_ref = resource_lock_ref(res_key);
                    if let Some((res_oid, rstate)) = self.read_resource_ref(&res_ref)?
                        && rstate.task_id == task_id
                    {
                        ops.push(RefCasOp::Delete {
                            ref_name: res_ref,
                            expected_old_oid: res_oid,
                        });
                    }
                }
            }
            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => return Ok(receipt),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 17 + (attempt as u64) * 13) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries archiving task".to_string(),
        ))
    }

    /// Record an audit-only comment on a task in Plane 2 `ControlPlane` (`task_comments`).
    pub fn comment_task(
        &self,
        task_id: &str,
        actor: &str,
        comment: &str,
        expected_revision: Option<u64>,
        now_secs: u64,
    ) -> Result<u64, DecapodError> {
        if comment.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "comment must not be empty".to_string(),
            ));
        }
        let rev = if let Some(task) = self.get_task(task_id)? {
            if let Some(exp) = expected_revision
                && task.revision != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    task.revision,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            task.revision
        } else if let Some(done) = self.get_completed_task(task_id)? {
            if let Some(exp) = expected_revision
                && done.final_revision != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    done.final_revision,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            done.final_revision
        } else {
            return Err(DecapodError::NotFound(format!(
                "task '{task_id}' not found"
            )));
        };

        let ts = format!("{now_secs}Z");
        let rec = TaskCommentRecord {
            task_id: task_id.to_string(),
            ts,
            actor: actor.to_string(),
            comment: comment.to_string(),
            kind: "comment".to_string(),
        };
        let payload_json = serde_json::to_string(&rec)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let audit = GovernanceAuditRecord {
            stream: "task_comments".to_string(),
            event_id: crate::core::ulid::new_ulid(),
            actor: actor.to_string(),
            op: "task.comment".to_string(),
            subject_id: Some(task_id.to_string()),
            recorded_at_secs: now_secs,
            payload_json,
            metadata: BTreeMap::new(),
        };
        let _ = self.append_control_record(&audit)?;
        Ok(rev)
    }

    /// List all comments recorded for `task_id` in chronological order.
    pub fn list_task_comments(
        &self,
        task_id: &str,
    ) -> Result<Vec<TaskCommentRecord>, DecapodError> {
        let records = self.list_control_records("task_comments", 1000)?;
        let mut comments = Vec::new();
        for rec in records {
            if rec.subject_id.as_deref() == Some(task_id)
                && let Ok(parsed) = serde_json::from_str::<TaskCommentRecord>(&rec.payload_json)
            {
                comments.push(parsed);
            }
        }
        comments.sort_by(|a, b| a.ts.cmp(&b.ts));
        Ok(comments)
    }

    /// Renew an active lease held by `agent_id`.
    ///
    /// When `heartbeat_only` is `true`, keeps `lease_generation` constant and never
    /// shortens `lease_expires_at`. When `false`, atomically bumps `lease_generation`
    /// and `revision` while extending the lease TTL.
    pub fn renew_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        lease_secs: u64,
        heartbeat_only: bool,
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError> {
        let _ = self.sync_control_refs_for_write()?;
        let lease_ref = task_lease_ref(task_id);
        let Some((cur_oid, mut stored)) = self.read_stored_lease(&lease_ref)? else {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_NOT_FOUND: no active lease for task '{task_id}'"
            )));
        };
        let cur = &mut stored.lease;
        if cur.agent_id != agent_id {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_FENCING_MISMATCH: task '{task_id}' is leased by '{}', not '{agent_id}'",
                cur.agent_id
            )));
        }
        if cur.lease_expires_at <= now_secs {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_EXPIRED: lease for task '{task_id}' expired at {}",
                cur.lease_expires_at
            )));
        }

        let target_expiry = now_secs.saturating_add(lease_secs.max(1));
        if heartbeat_only {
            stored.extend(target_expiry);
        } else {
            stored.heartbeat_anchor = None;
            cur.lease_generation += 1;
            cur.revision += 1;
            cur.lease_expires_at = target_expiry;
        }
        let lease_bytes = serde_json::to_vec(&stored)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let cur = stored.lease;
        let new_lease_oid = self.create_unattached_commit(
            Some(&cur_oid),
            &[("lease.json".to_string(), lease_bytes)],
            &format!(
                "lease.{} {task_id} gen={}",
                if heartbeat_only { "heartbeat" } else { "renew" },
                cur.lease_generation
            ),
        )?;

        let mut ops = vec![RefCasOp::Update {
            ref_name: lease_ref.clone(),
            new_oid: new_lease_oid,
            expected_old_oid: Some(cur_oid),
        }];
        for res_key in &cur.resource_locks {
            let res_ref = resource_lock_ref(res_key);
            if let Some((res_oid, mut rstate)) = self.read_resource_ref(&res_ref)? {
                rstate.lease_generation = cur.lease_generation;
                rstate.lease_expires_at = cur.lease_expires_at;
                let rbytes = serde_json::to_vec(&rstate)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                let new_res_oid = self.create_unattached_commit(
                    Some(&res_oid),
                    &[("resource.json".to_string(), rbytes)],
                    &format!("resource.renew {res_key}"),
                )?;
                ops.push(RefCasOp::Update {
                    ref_name: res_ref,
                    new_oid: new_res_oid,
                    expected_old_oid: Some(res_oid),
                });
            }
        }
        let authority = self.execute_multi_ref_cas(&ops)?;
        Ok(LeaseReceipt {
            task_id: cur.task_id,
            agent_id: cur.agent_id,
            lease_generation: cur.lease_generation,
            revision: cur.revision,
            lease_expires_at: cur.lease_expires_at,
            authority,
            resource_locks: cur.resource_locks,
            lease_ref,
        })
    }

    /// Yield an active exclusive lease voluntarily while preserving monotonic `lease_generation`.
    pub fn yield_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        reason: &str,
        now_secs: u64,
    ) -> Result<u64, DecapodError> {
        let _ = self.sync_control_refs_for_write()?;
        let lease_ref = task_lease_ref(task_id);
        let Some((_, cur)) = self.read_lease_ref(&lease_ref)? else {
            return Err(DecapodError::NotFound(format!(
                "no active lease found for task '{task_id}'"
            )));
        };
        if cur.agent_id != agent_id {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_FENCING_MISMATCH: task '{task_id}' is leased by '{}', not '{agent_id}'",
                cur.agent_id
            )));
        }
        let lease_gen = cur.lease_generation;
        self.release_lease(task_id, agent_id, lease_gen, now_secs)?;
        let audit = GovernanceAuditRecord {
            stream: "task_lifecycle".to_string(),
            event_id: crate::core::ulid::new_ulid(),
            actor: agent_id.to_string(),
            op: "task.yield".to_string(),
            subject_id: Some(task_id.to_string()),
            recorded_at_secs: now_secs,
            payload_json: serde_json::json!({
                "task_id": task_id,
                "agent_id": agent_id,
                "lease_generation": lease_gen,
                "reason": reason,
            })
            .to_string(),
            metadata: BTreeMap::new(),
        };
        let _ = self.append_control_record(&audit);
        Ok(lease_gen)
    }

    /// Release an active task lease by actor (enforcing holder identity on non-expired leases
    /// and persisting `lease_generation` into the hot frontier).
    pub fn release_task_by_actor(
        &self,
        task_id: &str,
        actor: &str,
        now_secs: u64,
    ) -> Result<u64, DecapodError> {
        let sync_ok = self.sync_control_refs_for_write().is_ok();
        let lease_ref = task_lease_ref(task_id);
        match self.read_lease_ref(&lease_ref)? {
            Some((_, cur)) => {
                if cur.agent_id != actor && cur.lease_expires_at > now_secs {
                    return Err(DecapodError::ValidationError(format!(
                        "TASK_LEASE_HELD: task '{task_id}' is actively leased by '{}' (gen={})",
                        cur.agent_id, cur.lease_generation
                    )));
                }
                let holder = cur.agent_id.clone();
                let lease_gen = cur.lease_generation;
                self.release_lease(task_id, &holder, lease_gen, now_secs)?;
                Ok(lease_gen)
            }
            None => {
                let frontier = self.load_frontier_raw()?;
                let Some(task) = frontier.tasks.get(task_id) else {
                    return Err(DecapodError::NotFound(format!(
                        "task '{task_id}' not found in active frontier"
                    )));
                };
                let lease_gen = task.lease_generation;
                if frontier.expired_lease_continuity.contains_key(task_id) {
                    let _ = self.mutate_frontier_cas(
                        &format!("lease.release.clear-expiry {task_id} by {actor}"),
                        |f| {
                            f.expired_lease_continuity.remove(task_id);
                            Ok(())
                        },
                    )?;
                }
                if sync_ok && self.remote.is_some() {
                    let prov_ref = format!(
                        "{REF_PROVISIONAL_LEASES_PREFIX}/{}",
                        sanitize_ref_segment(task_id)
                    );
                    if let Ok(Some((_, prov))) = self.read_lease_ref(&prov_ref)
                        && (prov.agent_id == actor || prov.lease_expires_at <= now_secs)
                    {
                        self.clear_provisional_lease_if_present(task_id);
                    }
                }
                Ok(lease_gen)
            }
        }
    }

    /// Atomically hand off an active exclusive lease from `acting_agent` to `to_agent`
    /// with a monotonic `lease_generation` bump and audit record.
    #[allow(clippy::too_many_arguments)]
    pub fn handoff_task(
        &self,
        task_id: &str,
        from_expected: Option<&str>,
        acting_agent: &str,
        to_agent: &str,
        summary: &str,
        lease_secs: u64,
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError> {
        if to_agent.trim().is_empty() || to_agent.eq_ignore_ascii_case("unknown") {
            return Err(DecapodError::ValidationError(
                "handoff requires a non-empty receiving agent".to_string(),
            ));
        }
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write()?;
            let lease_ref = task_lease_ref(task_id);
            let Some((cur_oid, mut cur)) = self.read_lease_ref(&lease_ref)? else {
                return Err(DecapodError::ValidationError(format!(
                    "TASK_EXCLUSIVE_CUSTODY_REQUIRED: no active lease for task '{task_id}'"
                )));
            };
            if let Some(expected_from) = from_expected
                && cur.agent_id != expected_from
            {
                return Err(DecapodError::ValidationError(format!(
                    "HANDOFF_OWNER_MISMATCH: expected current owner '{expected_from}', found '{}'",
                    cur.agent_id
                )));
            }
            if cur.agent_id != acting_agent {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_FENCING_MISMATCH: task '{task_id}' is leased by '{}', not '{acting_agent}'",
                    cur.agent_id
                )));
            }
            if cur.lease_expires_at <= now_secs {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_EXPIRED: lease for '{task_id}' expired at {}",
                    cur.lease_expires_at
                )));
            }

            let prev_agent = cur.agent_id.clone();
            cur.agent_id = to_agent.to_string();
            cur.lease_generation += 1;
            cur.revision += 1;
            cur.acquired_at = now_secs;
            cur.lease_expires_at = now_secs.saturating_add(lease_secs.max(1));

            let lease_bytes = serde_json::to_vec(&cur)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_lease_oid = self.create_unattached_commit(
                Some(&cur_oid),
                &[("lease.json".to_string(), lease_bytes)],
                &format!(
                    "lease.handoff {task_id} {prev_agent} -> {to_agent} gen={}",
                    cur.lease_generation
                ),
            )?;

            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            frontier.expired_lease_continuity.remove(task_id);
            if let Some(task) = frontier.tasks.get_mut(task_id) {
                task.assigned_to = Some(to_agent.to_string());
                task.lease_generation = cur.lease_generation;
                task.lease_expires_at = Some(cur.lease_expires_at);
                task.revision = task.revision.max(cur.revision);
                task.updated_at = now_secs;
            }
            let frontier_bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_frontier_oid = self.create_unattached_commit(
                frontier_oid.as_deref(),
                &[("frontier/active.json".to_string(), frontier_bytes)],
                &format!("todo.handoff {task_id} -> {to_agent}"),
            )?;

            let mut ops = vec![
                RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                },
                RefCasOp::Update {
                    ref_name: lease_ref.clone(),
                    new_oid: new_lease_oid,
                    expected_old_oid: Some(cur_oid),
                },
            ];
            for res_key in &cur.resource_locks {
                let res_ref = resource_lock_ref(res_key);
                if let Some((res_oid, mut rstate)) = self.read_resource_ref(&res_ref)? {
                    rstate.agent_id = to_agent.to_string();
                    rstate.lease_generation = cur.lease_generation;
                    rstate.lease_expires_at = cur.lease_expires_at;
                    let rbytes = serde_json::to_vec(&rstate)
                        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                    let new_res_oid = self.create_unattached_commit(
                        Some(&res_oid),
                        &[("resource.json".to_string(), rbytes)],
                        &format!("resource.handoff {res_key} -> {to_agent}"),
                    )?;
                    ops.push(RefCasOp::Update {
                        ref_name: res_ref,
                        new_oid: new_res_oid,
                        expected_old_oid: Some(res_oid),
                    });
                }
            }
            match self.execute_multi_ref_cas(&ops) {
                Ok(authority) => {
                    let audit = GovernanceAuditRecord {
                        stream: "task_lifecycle".to_string(),
                        event_id: crate::core::ulid::new_ulid(),
                        actor: acting_agent.to_string(),
                        op: "task.handoff".to_string(),
                        subject_id: Some(task_id.to_string()),
                        recorded_at_secs: now_secs,
                        payload_json: serde_json::json!({
                            "task_id": task_id,
                            "from": prev_agent,
                            "to": to_agent,
                            "summary": summary,
                            "lease_generation": cur.lease_generation,
                        })
                        .to_string(),
                        metadata: BTreeMap::new(),
                    };
                    let _ = self.append_control_record(&audit);
                    return Ok(LeaseReceipt {
                        task_id: cur.task_id,
                        agent_id: cur.agent_id,
                        lease_generation: cur.lease_generation,
                        revision: cur.revision,
                        lease_expires_at: cur.lease_expires_at,
                        authority,
                        resource_locks: cur.resource_locks,
                        lease_ref,
                    });
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 17 + (attempt as u64) * 11) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries during task handoff".to_string(),
        ))
    }

    /// Check basic sidecar prerequisite completion invariants:
    /// - A prerequisite archived unfinished (`archived_ids` or receipt `is_archived()`) NEVER satisfies completion.
    /// - A prerequisite that was only claimed complete (`receipt.is_claimed_only()`) NEVER satisfies completion.
    /// - Unreferenced closed prerequisites pruned from hot `frontier.completed_ids` (#2652) are resolved
    ///   through pinned `receipts` (O(|depends_on|)) or exact cold lookup (#2811).
    fn check_frontier_dependencies_for_completion(
        &self,
        frontier: &ActiveFrontierState,
        receipts: &BTreeMap<String, TaskCompletionReceipt>,
        task_id: &str,
        depends_on: &[String],
    ) -> Result<(), DecapodError> {
        if depends_on.is_empty() {
            return Ok(());
        }
        for dep in depends_on {
            if frontier.archived_ids.contains(dep) {
                return Err(DecapodError::ValidationError(format!(
                    "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete because dependency '{dep}' was archived unfinished"
                )));
            }
            if frontier.tasks.contains_key(dep) {
                return Err(DecapodError::ValidationError(format!(
                    "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete while dependency '{dep}' is not done"
                )));
            }
            if let Some(receipt) = receipts.get(dep) {
                if receipt.is_archived() {
                    return Err(DecapodError::ValidationError(format!(
                        "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete because dependency '{dep}' was archived unfinished"
                    )));
                }
                if receipt.migrated_no_proof || receipt.is_claimed_only() {
                    return Err(DecapodError::ValidationError(format!(
                        "VALIDATION_HISTORY_DEPENDENCIES_BLOCKED: task '{task_id}' cannot complete because dependency '{dep}' lacks verified proof"
                    )));
                }
                continue;
            }
            self.ensure_dependency_satisfied_for_completion(frontier, task_id, dep)?;
        }
        Ok(())
    }

    /// CLI completion entry point: enforces revision CAS, dependencies, provisional lease
    /// reconciliation, and lease fencing (completing via `complete_task_with_provenance`
    /// when leased, or directly archiving an unclaimed active task if no active lease exists).
    pub fn complete_task_for_cli(
        &self,
        task_id: &str,
        actor: &str,
        proof_digest: &str,
        expected_revision: Option<u64>,
        now_secs: u64,
    ) -> Result<TaskCompletionReceipt, DecapodError> {
        let is_claimed =
            proof_digest.trim().is_empty() || proof_digest.trim().starts_with("cli:claimed");
        let provenance = TaskCompletionProvenance {
            verification_status: Some(if is_claimed { "CLAIMED" } else { "VERIFIED" }.to_string()),
            ..TaskCompletionProvenance::default()
        };
        self.complete_task_with_provenance(
            task_id,
            actor,
            proof_digest,
            &provenance,
            expected_revision,
            now_secs,
            |_frontier, _receipts, _lease| Ok(()),
        )
    }

    /// Read the active per-task lease ref state (`refs/decapod/leases/<task>`) without
    /// mutating frontier state.
    pub(crate) fn read_task_lease_state(
        &self,
        task_id: &str,
    ) -> Result<Option<LeaseRefState>, DecapodError> {
        let lease_ref = task_lease_ref(task_id);
        Ok(self.read_lease_ref(&lease_ref)?.map(|(_, state)| state))
    }

    /// Atomically expire an active lease during automatic `session.expired` cleanup,
    /// persisting `ExpiredLeaseContinuity` in `refs/decapod/frontier/active` and deleting
    /// the task + resource lock refs in ONE multi-ref CAS transaction (#2926).
    ///
    /// Rejects non-`session.expired` reasons so explicit releases/yields cannot mint
    /// automatic-expiry continuity evidence.
    pub(crate) fn expire_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        reason: &str,
        now_secs: u64,
    ) -> Result<(), DecapodError> {
        if reason != "session.expired" {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_EXPIRY_REASON_INVALID: automatic expiry continuity requires reason='session.expired', got '{reason}'"
            )));
        }
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write()?;
            let lease_ref = task_lease_ref(task_id);
            let Some((cur_oid, cur)) = self.read_lease_ref(&lease_ref)? else {
                return Err(DecapodError::NotFound(format!(
                    "no active lease found for task '{task_id}'"
                )));
            };
            if cur.agent_id != agent_id || cur.lease_generation != expected_generation {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_FENCING_MISMATCH: expiry cleanup rejected for '{task_id}'"
                )));
            }

            let (frontier_oid, mut frontier) = self.load_frontier_with_oid()?;
            let mut ops = Vec::new();
            let expired_evidence = if let Some(task) = frontier.tasks.get_mut(task_id) {
                let prior_frontier_revision = task.revision;
                let prior_contract_digest = frontier_task_contract_digest(task);
                task.lease_generation = task.lease_generation.max(cur.lease_generation);
                task.assigned_to = None;
                task.lease_expires_at = None;
                task.lease_authority = None;
                task.resource_locks.clear();
                let post_expiry_frontier_revision = task.revision.max(cur.revision) + 1;
                task.revision = post_expiry_frontier_revision;
                if task.status == "in_progress" {
                    task.status = "open".to_string();
                }
                task.updated_at = now_secs;
                if cur.authority != LeaseAuthority::LocalProvisionalOffline
                    && cur.lease_generation > 0
                    && !cur.agent_id.trim().is_empty()
                {
                    Some(ExpiredLeaseContinuity {
                        reason: reason.to_string(),
                        prior_assignee: cur.agent_id.clone(),
                        prior_lease_generation: cur.lease_generation,
                        prior_lease_revision: cur.revision,
                        prior_frontier_revision,
                        post_expiry_frontier_revision,
                        prior_lease_expires_at: cur.lease_expires_at,
                        prior_lease_authority: cur.authority,
                        prior_contract_digest,
                        expired_at: now_secs,
                    })
                } else {
                    None
                }
            } else {
                None
            };
            if frontier.tasks.contains_key(task_id) {
                if let Some(ev) = expired_evidence {
                    frontier
                        .expired_lease_continuity
                        .insert(task_id.to_string(), ev);
                } else {
                    frontier.expired_lease_continuity.remove(task_id);
                }
                let frontier_bytes = serde_json::to_vec(&frontier)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                let new_frontier_oid = self.create_unattached_commit(
                    frontier_oid.as_deref(),
                    &[("frontier/active.json".to_string(), frontier_bytes)],
                    &format!("lease.expire {task_id} gen={expected_generation} reason={reason}"),
                )?;
                ops.push(RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                });
            }
            ops.push(RefCasOp::Delete {
                ref_name: lease_ref,
                expected_old_oid: cur_oid,
            });
            for res_key in &cur.resource_locks {
                let res_ref = resource_lock_ref(res_key);
                if let Some((res_oid, rstate)) = self.read_resource_ref(&res_ref)?
                    && rstate.task_id == task_id
                    && rstate.agent_id == agent_id
                {
                    ops.push(RefCasOp::Delete {
                        ref_name: res_ref,
                        expected_old_oid: res_oid,
                    });
                }
            }
            match self.execute_multi_ref_cas(&ops) {
                Ok(authority) => {
                    if authority == LeaseAuthority::RemoteCasAuthoritative {
                        self.clear_provisional_lease_if_present(task_id);
                    }
                    return Ok(());
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 13 + (attempt as u64) * 19) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries during atomic lease expiry".to_string(),
        ))
    }

    /// Governed atomic task completion supporting both leased and permitted unleased paths.
    ///
    /// Executes `verify_prerequisites` inside the atomic CAS retry loop against the exact
    /// frontier, governance receipts, and active lease state being committed so any
    /// concurrent change between checking and publishing rejects stale or incomplete grounds
    /// without mutating the task, its lease, other tasks, or existing receipts (#2781, #2926).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn complete_task_with_provenance<F>(
        &self,
        task_id: &str,
        actor: &str,
        proof_digest: &str,
        provenance: &TaskCompletionProvenance,
        expected_revision: Option<u64>,
        now_secs: u64,
        verify_prerequisites: F,
    ) -> Result<TaskCompletionReceipt, DecapodError>
    where
        F: Fn(
            &ActiveFrontierState,
            &BTreeMap<String, TaskCompletionReceipt>,
            Option<&LeaseRefState>,
        ) -> Result<(), DecapodError>,
    {
        let effective_proof = if proof_digest.trim().is_empty() {
            "cli:claimed-pending-proof"
        } else {
            proof_digest.trim()
        };

        if !self.is_cloud_memoria() {
            let prov_ref = format!(
                "{REF_PROVISIONAL_LEASES_PREFIX}/{}",
                sanitize_ref_segment(task_id)
            );
            if self.resolve_ref_fast(&prov_ref)?.is_some() {
                return Err(DecapodError::ValidationError(format!(
                    "PROVISIONAL_LEASE_UNRECONCILED: task '{task_id}' holds only an offline local_provisional claim; run `decapod state reconcile-leases` to reconcile against remote CAS before completion"
                )));
            }
        }

        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            if self.remote.is_some() {
                self.sync_control_refs_for_write()?;
            }
            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_at_oid(frontier_oid.as_deref())?;
            let Some(task) = frontier.tasks.get(task_id).cloned() else {
                return Err(DecapodError::NotFound(format!(
                    "task '{task_id}' not found in active frontier"
                )));
            };
            let lease_ref = task_lease_ref(task_id);
            let existing_lease = self.read_lease_ref(&lease_ref)?;
            let current_rev = existing_lease
                .as_ref()
                .map(|(_, l)| task.revision.max(l.revision))
                .unwrap_or(task.revision);

            if let Some(exp) = expected_revision
                && current_rev != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    current_rev,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }

            let lease_gen = if let Some((_, ref lease)) = existing_lease {
                if lease.authority == LeaseAuthority::LocalProvisionalOffline {
                    return Err(DecapodError::ValidationError(format!(
                        "PROVISIONAL_LEASE_UNRECONCILED: task '{task_id}' lease is local_provisional"
                    )));
                }
                if lease.agent_id != actor && lease.lease_expires_at > now_secs {
                    return Err(DecapodError::ValidationError(format!(
                        "LEASE_FENCING_MISMATCH: expected holder='{actor}', found holder='{}' gen={}",
                        lease.agent_id, lease.lease_generation
                    )));
                }
                if lease.lease_expires_at <= now_secs
                    && provenance
                        .validated_commit_sha
                        .as_deref()
                        .is_none_or(|s| s.is_empty())
                {
                    return Err(DecapodError::ValidationError(format!(
                        "LEASE_EXPIRED: lease for '{task_id}' expired at {}",
                        lease.lease_expires_at
                    )));
                }
                lease.lease_generation
            } else {
                task.lease_generation
            };

            let tasks_oid = self.resolve_governance_ref_oid("tasks")?;
            let receipts =
                self.load_completed_tasks_for_ids_at_oid(tasks_oid.as_deref(), &task.depends_on)?;
            self.check_frontier_dependencies_for_completion(
                &frontier,
                &receipts,
                task_id,
                &task.depends_on,
            )?;
            verify_prerequisites(
                &frontier,
                &receipts,
                existing_lease.as_ref().map(|(_, l)| l),
            )?;

            frontier.tasks.remove(task_id);
            frontier.expired_lease_continuity.remove(task_id);
            frontier.archived_ids.remove(task_id);
            if frontier_references_task(&frontier, task_id) {
                frontier.completed_ids.insert(task_id.to_string());
            } else {
                frontier.completed_ids.remove(task_id);
            }
            frontier.archived_task_count += 1;
            frontier.actual_closed_task_count += 1;
            self.prune_unreferenced_cold_completed_ids(&mut frontier, &task.depends_on);
            let frontier_bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let frontier_files = vec![("frontier/active.json".to_string(), frontier_bytes)];
            let frontier_msg = format!("todo.done {task_id} by {actor} gen={lease_gen}");

            let final_revision = current_rev + 1;
            let prepared_archive = self.prepare_task_archive_spec(
                &task,
                "done",
                actor,
                lease_gen,
                final_revision,
                effective_proof,
                provenance,
                now_secs,
                None,
            )?;
            let commit_oids = self.create_unattached_commits_batch(&[
                (frontier_oid.as_deref(), &frontier_files, &frontier_msg),
                (
                    prepared_archive.archive_base.as_deref(),
                    &prepared_archive.files,
                    &prepared_archive.message,
                ),
            ])?;
            let new_frontier_oid = commit_oids[0].clone();
            let new_archive_oid = commit_oids[1].clone();
            let archive_ref = prepared_archive.archive_ref;
            let archive_base = prepared_archive.archive_base;
            let receipt = prepared_archive.receipt;

            let mut ops = vec![
                RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                },
                RefCasOp::Update {
                    ref_name: archive_ref,
                    new_oid: new_archive_oid,
                    expected_old_oid: archive_base,
                },
            ];
            if let Some((lease_oid, lease)) = existing_lease {
                ops.push(RefCasOp::Delete {
                    ref_name: lease_ref,
                    expected_old_oid: lease_oid,
                });
                for res_key in &lease.resource_locks {
                    let res_ref = resource_lock_ref(res_key);
                    if let Some((res_oid, rstate)) = self.read_resource_ref(&res_ref)?
                        && rstate.task_id == task_id
                        && rstate.agent_id == lease.agent_id
                    {
                        ops.push(RefCasOp::Delete {
                            ref_name: res_ref,
                            expected_old_oid: res_oid,
                        });
                    }
                }
            }

            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => return Ok(receipt),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 19 + (attempt as u64) * 13) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries completing task".to_string(),
        ))
    }

    /// Upgrade an already-`"done"` claimed-only task receipt with commit-bound verified
    /// proof without reopening the task or altering `completed_at` / `final_revision`.
    /// Rejects archived tasks with `TASK_ARCHIVED_REQUIRES_HISTORY` (#2781).
    pub(crate) fn repair_completed_task_proof(
        &self,
        task_id: &str,
        actor: &str,
        proof_digest: &str,
        provenance: &TaskCompletionProvenance,
        expected_revision: Option<u64>,
    ) -> Result<TaskCompletionReceipt, DecapodError> {
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            if self.remote.is_some() {
                self.sync_control_refs_for_write()?;
            }
            let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
            let archive_base = self.resolve_ref_fast(&archive_ref)?;
            let prev_manifest = archive_base
                .as_deref()
                .and_then(|oid| {
                    self.read_blob_pooled(oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)
                        .ok()
                        .flatten()
                })
                .and_then(|b| serde_json::from_slice::<TaskArchiveIndexManifest>(&b).ok());
            let index_stays_complete = archive_base.is_none()
                || prev_manifest.as_ref().is_some_and(|m| {
                    m.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION && m.complete
                });
            let receipts = self.load_completed_tasks_for_ids_at_oid(
                archive_base.as_deref(),
                &[task_id.to_string()],
            )?;
            let Some(existing) = receipts.get(task_id).cloned() else {
                return Err(DecapodError::NotFound(format!(
                    "completed task '{task_id}' not found in governance archive"
                )));
            };
            if existing.is_archived() {
                return Err(DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_STALE: TASK_ARCHIVED_REQUIRES_HISTORY: archived tasks require their existing completion history"
                        .to_string(),
                ));
            }
            if let Some(exp) = expected_revision
                && existing.final_revision != exp
            {
                return Err(DecapodError::revision_conflict(
                    task_id,
                    exp,
                    existing.final_revision,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            let mut updated = existing.clone();
            updated.proof_digest = proof_digest.to_string();
            updated.verification_status = provenance
                .verification_status
                .clone()
                .or_else(|| Some("VERIFIED".to_string()));
            updated.validated_commit_sha = provenance.validated_commit_sha.clone();
            updated.validation_record_id = provenance.validation_record_id.clone();
            updated.validation_record_digest = provenance.validation_record_digest.clone();
            updated.repository_identity = provenance.repository_identity.clone();
            updated.requirement_rule_id = provenance.requirement_rule_id.clone();
            updated.requirement_version_id = provenance.requirement_version_id.clone();
            if !updated.is_claimed_only() {
                updated.migrated_no_proof = false;
            }
            // A lost acknowledgement may replay an already verified completion.
            // Compare the whole binding after the revision check and before writing.
            if updated == existing {
                return Ok(existing);
            }
            updated.proof_revision = updated.proof_revision.saturating_add(1);

            let receipt_bytes = serde_json::to_vec(&updated)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let receipt_sha = sha256_hex(&receipt_bytes);
            let rec_id = RecordId::generate("governance-tasks");
            let rec_hex = rec_id.to_hex();
            let mut meta = Metadata::default();
            meta.set(NodeKind::Task);
            if is_restricted_task_receipt(&updated) {
                meta.set(Sensitivity::Restricted);
            } else {
                meta.set(Sensitivity::Internal);
            }
            let glacier_rec = GlacierV2Record {
                record_id: rec_id,
                legacy_id: None,
                plane: DatagramPlane::ControlPlane,
                metadata_bits: meta.bits(),
                metadata_present: meta.presence(),
                time_unix: updated.completed_at,
                source_id: fnv1a32(actor),
                labels: vec![fnv1a32("task.completed.verified")],
                payload: truncate_utf8(
                    &format!(
                        "done:{}:gen={}:proof={proof_digest}",
                        updated.task_id, updated.lease_generation
                    ),
                    MAX_DATAGRAM_PAYLOAD_BYTES,
                ),
                provenance: format!("decapod:control:todo.done.repair:{actor}"),
                bitemporal: Some(GlacierBitemporal {
                    valid_from_unix: Some(updated.completed_at),
                    valid_until_unix: None,
                    recorded_at_unix: now_unix_secs(),
                    status: GlacierBitemporalStatus::Active,
                    superseded_by: None,
                }),
                overflow_sha256: Some(receipt_sha.clone()),
                overflow_len: receipt_bytes.len() as u64,
                redacted: false,
            };
            let seg_bytes = encode_v2_records(&[glacier_rec]);
            let idx_entry = build_task_archive_index_entry(&updated, &receipt_sha, &rec_hex);
            let idx_bytes = serde_json::to_vec(&idx_entry)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let manifest = TaskArchiveIndexManifest {
                schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
                indexed_commit_count: prev_manifest
                    .as_ref()
                    .map(|m| m.indexed_commit_count + 1)
                    .unwrap_or(1),
                indexed_task_count: prev_manifest
                    .as_ref()
                    .map(|m| m.indexed_task_count.max(1))
                    .unwrap_or(1),
                complete: index_stays_complete,
                rebuilt_at_secs: now_unix_secs(),
                compacted_archive_count: prev_manifest
                    .as_ref()
                    .map(|m| m.compacted_archive_count)
                    .unwrap_or(0),
            };
            let manifest_bytes = serde_json::to_vec(&manifest)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let files = vec![
                (
                    format!("note-data/active/writers/governance/{rec_hex}.seg"),
                    seg_bytes,
                ),
                (
                    format!("note-data/aux/{}/{receipt_sha}.blob", &receipt_sha[..2]),
                    receipt_bytes,
                ),
                (task_archive_index_path(&updated.task_id), idx_bytes),
                (TASK_ARCHIVE_INDEX_MANIFEST_PATH.to_string(), manifest_bytes),
            ];
            let new_archive_oid = self.create_unattached_commit(
                archive_base.as_deref(),
                &files,
                &format!("governance.task.verify_repair {}", updated.task_id),
            )?;
            let ops = vec![RefCasOp::Update {
                ref_name: archive_ref,
                new_oid: new_archive_oid,
                expected_old_oid: archive_base,
            }];
            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => return Ok(updated),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 19 + (attempt as u64) * 13) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries repairing completed task proof".to_string(),
        ))
    }

    /// List recent completed/archived task receipts from Glacier `ControlPlane`
    /// (`refs/decapod/governance/tasks`) with independent bounded pagination (#2811).
    ///
    /// Inspects segment and compacted-archive headers first and reads overflow `.blob`
    /// receipts ONLY for the top `limit` deduplicated entries so list pagination never
    /// forces O(N) blob reads across deep history.
    pub fn list_completed_tasks(
        &self,
        limit: usize,
    ) -> Result<Vec<TaskCompletionReceipt>, DecapodError> {
        self.list_completed_tasks_with_sync(limit, false)
    }

    pub(crate) fn list_completed_tasks_with_sync(
        &self,
        limit: usize,
        force: bool,
    ) -> Result<Vec<TaskCompletionReceipt>, DecapodError> {
        if self.remote.is_some() {
            // An explicit completion query can follow another client's claim
            // immediately. A cached frontier fetch predates its receipt.
            if let Err(err) = self.sync_control_refs(force)
                && force
                && !is_remote_unreachable_error(&err.to_string())
                && !is_remote_access_denied_error(&err.to_string())
            {
                return Err(err);
            }
        }
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        let Some(commit_oid) = self.resolve_ref_fast(&target_ref)? else {
            return Ok(Vec::new());
        };
        let cap = limit.max(1);
        // Header-first dedupe: task_id -> (completed_at, recorded_at, record_id, overflow_sha)
        let mut header_by_id: BTreeMap<String, (u64, u64, RecordId, String)> = BTreeMap::new();
        let mut unparsed_blobs: Vec<String> = Vec::new();

        let mut collect_rec = |rec: GlacierV2Record| {
            if rec.plane != DatagramPlane::ControlPlane {
                return;
            }
            let Some(sha) = rec.overflow_sha256 else {
                return;
            };
            if let Some(tid) = parse_glacier_task_payload_id(&rec.payload) {
                let recorded_at = rec
                    .bitemporal
                    .as_ref()
                    .map(|b| b.recorded_at_unix)
                    .unwrap_or(rec.time_unix);
                let replace =
                    header_by_id
                        .get(&tid)
                        .is_none_or(|(prev_ts, prev_recorded_at, prev_id, _)| {
                            (rec.time_unix, recorded_at, rec.record_id)
                                >= (*prev_ts, *prev_recorded_at, *prev_id)
                        });
                if replace {
                    header_by_id.insert(tid, (rec.time_unix, recorded_at, rec.record_id, sha));
                }
            } else {
                unparsed_blobs.push(sha);
            }
        };

        for seg_path in self
            .list_tree_paths(&commit_oid, "note-data/active/writers")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
        {
            if let Some(seg_bytes) = self.read_blob_pooled(&commit_oid, &seg_path)? {
                for rec in decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)? {
                    collect_rec(rec);
                }
            }
        }
        // Also inspect sealed compacted `MMBA0002` archives if present (newest archive first)
        // when active segments do not alone satisfy or cover history.
        let mut archive_paths: Vec<String> = self
            .list_tree_paths(&commit_oid, "note-data/archives")?
            .into_iter()
            .filter(|p| p.ends_with(".mba"))
            .collect();
        archive_paths.sort();
        archive_paths.reverse();
        for arch_path in archive_paths {
            if let Some(arch_bytes) = self.read_blob_pooled(&commit_oid, &arch_path)? {
                for rec in decode_mmba_v2_records(&arch_bytes)? {
                    collect_rec(rec);
                }
            }
        }

        let mut ranked: Vec<(String, u64, String)> = header_by_id
            .into_iter()
            .map(|(tid, (ts, _, _, sha))| (tid, ts, sha))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut by_id: BTreeMap<String, TaskCompletionReceipt> = BTreeMap::new();
        for (_, _, sha) in ranked.into_iter().take(cap) {
            let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
            if let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)?
                && let Ok(parsed) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
            {
                let replace = by_id.get(&parsed.task_id).is_none_or(|prev| {
                    (
                        parsed.completed_at,
                        parsed.final_revision,
                        parsed.proof_revision,
                        parsed.has_commit_bound_proof(),
                    ) >= (
                        prev.completed_at,
                        prev.final_revision,
                        prev.proof_revision,
                        prev.has_commit_bound_proof(),
                    )
                });
                if replace {
                    by_id.insert(parsed.task_id.clone(), parsed);
                }
            }
        }
        for sha in unparsed_blobs.into_iter().take(cap) {
            let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
            if let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)?
                && let Ok(parsed) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
            {
                let replace = by_id.get(&parsed.task_id).is_none_or(|prev| {
                    (
                        parsed.completed_at,
                        parsed.final_revision,
                        parsed.proof_revision,
                        parsed.has_commit_bound_proof(),
                    ) >= (
                        prev.completed_at,
                        prev.final_revision,
                        prev.proof_revision,
                        prev.has_commit_bound_proof(),
                    )
                });
                if replace {
                    by_id.insert(parsed.task_id.clone(), parsed);
                }
            }
        }
        let mut out: Vec<TaskCompletionReceipt> = by_id.into_values().collect();
        out.sort_by(|a, b| {
            b.completed_at
                .cmp(&a.completed_at)
                .then_with(|| a.task_id.cmp(&b.task_id))
        });
        out.truncate(cap);
        Ok(out)
    }

    /// Strictly read-only, bounded O(1) exact cold archived task lookup by `task_id` (#2811).
    ///
    /// Uses the sharded exact-ID index (`note-data/index/tasks/<h0..2>/<h2..4>/<h>.json`)
    /// to resolve archived/completed/migrated tasks beyond any recent-history list window
    /// in strictly 2 blob reads without enumerating unrelated receipts. Falls back to a
    /// bounded scan when the acceleration index is missing or stale, distinguishing
    /// `Found`, `AuthoritativeMiss`, `IncompleteHistory`, and `UnavailableOrRestricted`
    /// while ensuring restricted records are never discoverable by probing IDs.
    pub fn resolve_archived_task_exact(
        &self,
        task_id: &str,
        scope: &ArchivedTaskReadScope,
    ) -> Result<ExactArchivedTaskResult, DecapodError> {
        let mut metrics = ExactTaskLookupMetrics {
            lookup_path: "indexed_exact".to_string(),
            ..Default::default()
        };
        if task_id.trim().is_empty() {
            return Ok(ExactArchivedTaskResult {
                task_id: task_id.to_string(),
                outcome: ExactArchivedTaskOutcome::UnavailableOrRestricted {
                    reason_code: "ARCHIVED_TASK_INVALID_ID".to_string(),
                },
                metrics,
            });
        }
        if let Some(expected_repo) = scope.expected_repo_name.as_deref() {
            let manifest = match self.read_manifest() {
                Ok(m) => m,
                Err(_) => {
                    return Ok(ExactArchivedTaskResult {
                        task_id: task_id.to_string(),
                        outcome: ExactArchivedTaskOutcome::UnavailableOrRestricted {
                            reason_code: "ARCHIVED_TASK_REPO_SCOPE_UNAVAILABLE".to_string(),
                        },
                        metrics,
                    });
                }
            };
            if manifest.project_repo_name != expected_repo {
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::UnavailableOrRestricted {
                        reason_code: "ARCHIVED_TASK_REPO_SCOPE_MISMATCH".to_string(),
                    },
                    metrics,
                });
            }
        }
        if self.remote.is_some() {
            let _ = self.sync_control_refs(false);
        }
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        let Some(commit_oid) = self.resolve_ref_fast(&target_ref)? else {
            metrics.lookup_path = "empty_archive".to_string();
            return Ok(ExactArchivedTaskResult {
                task_id: task_id.to_string(),
                outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                    archive_commit_oid: None,
                },
                metrics,
            });
        };

        // 1. O(1) sharded index lookup (1 blob read).
        let idx_path = task_archive_index_path(task_id);
        metrics.objects_read += 1;
        if let Some(idx_bytes) = self.read_blob_pooled(&commit_oid, &idx_path)? {
            metrics.bytes_read += idx_bytes.len() as u64;
            metrics.index_present = true;
            let entry: TaskArchiveIndexEntry = match serde_json::from_slice(&idx_bytes) {
                Ok(e) => e,
                Err(err) => {
                    metrics.lookup_path = "failed_recovery".to_string();
                    return Ok(ExactArchivedTaskResult {
                        task_id: task_id.to_string(),
                        outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                            reason_code: "TASK_ARCHIVE_INDEX_CORRUPT".to_string(),
                            diagnostic: format!("corrupt index entry at {idx_path}: {err}"),
                            recovery_hint: "Run SidecarStateRepo::rebuild_task_archive_index() to rebuild the exact task archive index.".to_string(),
                        },
                        metrics,
                    });
                }
            };
            if entry.schema_version != TASK_ARCHIVE_INDEX_SCHEMA_VERSION
                || entry.task_id != task_id
                || entry.receipt_sha256.len() < 4
            {
                metrics.lookup_path = "failed_recovery".to_string();
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_INDEX_IDENTITY_MISMATCH".to_string(),
                        diagnostic: format!(
                            "index entry identity mismatch for '{task_id}' (found '{}')",
                            entry.task_id
                        ),
                        recovery_hint: "Run SidecarStateRepo::rebuild_task_archive_index() to rebuild the exact task archive index.".to_string(),
                    },
                    metrics,
                });
            }
            if entry.restricted && !scope.allow_restricted {
                // Uniformly hide restricted records as AuthoritativeMiss with normalized
                // probe metrics so restricted IDs cannot be discovered by probing IDs.
                metrics.objects_read = 2;
                metrics.bytes_read = 0;
                metrics.index_complete = true;
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                        archive_commit_oid: Some(commit_oid),
                    },
                    metrics,
                });
            }
            let aux_rel = format!(
                "note-data/aux/{}/{}.blob",
                &entry.receipt_sha256[..2],
                entry.receipt_sha256
            );
            metrics.objects_read += 1;
            let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)? else {
                metrics.lookup_path = "failed_recovery".to_string();
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_RECEIPT_BLOB_MISSING".to_string(),
                        diagnostic: format!(
                            "indexed task '{task_id}' references missing receipt blob '{aux_rel}'"
                        ),
                        recovery_hint: "Fetch missing archive objects from the authoritative state remote or restore from backup before retrying.".to_string(),
                    },
                    metrics,
                });
            };
            metrics.bytes_read += blob.len() as u64;
            let actual_sha = sha256_hex(&blob);
            if actual_sha != entry.receipt_sha256 {
                metrics.lookup_path = "failed_recovery".to_string();
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_RECEIPT_DIGEST_MISMATCH".to_string(),
                        diagnostic: format!(
                            "receipt blob digest mismatch for '{task_id}': expected {}, observed {actual_sha}",
                            entry.receipt_sha256
                        ),
                        recovery_hint: "Verify state repository object integrity and rebuild from an uncorrupted mirror.".to_string(),
                    },
                    metrics,
                });
            }
            let receipt: TaskCompletionReceipt = match serde_json::from_slice(&blob) {
                Ok(r) => r,
                Err(err) => {
                    metrics.lookup_path = "failed_recovery".to_string();
                    return Ok(ExactArchivedTaskResult {
                        task_id: task_id.to_string(),
                        outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                            reason_code: "TASK_ARCHIVE_RECEIPT_CORRUPT".to_string(),
                            diagnostic: format!("corrupt receipt JSON for '{task_id}': {err}"),
                            recovery_hint: "Verify state repository integrity; partial or corrupt receipts cannot prove completion.".to_string(),
                        },
                        metrics,
                    });
                }
            };
            if receipt.task_id != task_id {
                metrics.lookup_path = "failed_recovery".to_string();
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_RECEIPT_IDENTITY_MISMATCH".to_string(),
                        diagnostic: format!(
                            "receipt payload task_id '{}' does not match requested '{task_id}'",
                            receipt.task_id
                        ),
                        recovery_hint: "Run SidecarStateRepo::rebuild_task_archive_index() to repair index bindings.".to_string(),
                    },
                    metrics,
                });
            }
            if is_restricted_task_receipt(&receipt) && !scope.allow_restricted {
                metrics.objects_read = 2;
                metrics.bytes_read = 0;
                metrics.index_complete = true;
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                        archive_commit_oid: Some(commit_oid),
                    },
                    metrics,
                });
            }
            metrics.index_complete = true;
            let disposition = classify_archived_task_disposition(&receipt);
            return Ok(ExactArchivedTaskResult {
                task_id: task_id.to_string(),
                outcome: ExactArchivedTaskOutcome::Found {
                    receipt: Box::new(receipt),
                    disposition,
                    archive_commit_oid: commit_oid,
                },
                metrics,
            });
        }

        // 2. Index entry absent -> check index manifest completeness (2nd blob read).
        metrics.objects_read += 1;
        if let Some(manifest_bytes) =
            self.read_blob_pooled(&commit_oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)?
        {
            metrics.bytes_read += manifest_bytes.len() as u64;
            metrics.index_present = true;
            if let Ok(manifest) =
                serde_json::from_slice::<TaskArchiveIndexManifest>(&manifest_bytes)
                && manifest.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION
                && manifest.complete
            {
                metrics.index_complete = true;
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                        archive_commit_oid: Some(commit_oid),
                    },
                    metrics,
                });
            }
        }

        // 3. Index missing, corrupt, or incomplete -> bounded read-only fallback scan!
        //    Inspects segment and compacted-archive headers first and reads overflow blobs
        //    ONLY for matching task IDs. Never exceeds `max_scan` and never fabricates an
        //    authoritative miss when truncated or corrupt.
        metrics.lookup_path = "bounded_fallback_scan".to_string();
        let max_scan = scope
            .max_unindexed_scan_segments
            .unwrap_or(DEFAULT_MAX_UNINDEXED_SCAN_SEGMENTS)
            .max(1);
        let seg_paths: Vec<String> = self
            .list_tree_paths(&commit_oid, "note-data/active/writers")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
            .collect();
        let arch_paths: Vec<String> = self
            .list_tree_paths(&commit_oid, "note-data/archives")?
            .into_iter()
            .filter(|p| p.ends_with(".mba"))
            .collect();

        let mut best: Option<(u64, String, TaskCompletionReceipt)> = None;
        let mut scanned_units = 0usize;

        for seg_path in &seg_paths {
            if scanned_units >= max_scan {
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_INDEX_MISSING_SCAN_BOUND_EXCEEDED".to_string(),
                        diagnostic: format!(
                            "acceleration index missing/stale and bounded fallback scan stopped at {max_scan} units ({} active segments, {} archives present)",
                            seg_paths.len(),
                            arch_paths.len()
                        ),
                        recovery_hint: "Run SidecarStateRepo::rebuild_task_archive_index() to restore O(1) exact lookups.".to_string(),
                    },
                    metrics,
                });
            }
            scanned_units += 1;
            metrics.segments_scanned += 1;
            metrics.objects_read += 1;
            let Some(seg_bytes) = self.read_blob_pooled(&commit_oid, seg_path)? else {
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_SEGMENT_MISSING".to_string(),
                        diagnostic: format!(
                            "missing segment '{seg_path}' during bounded fallback scan"
                        ),
                        recovery_hint:
                            "Fetch missing state objects and rebuild the task archive index."
                                .to_string(),
                    },
                    metrics,
                });
            };
            metrics.bytes_read += seg_bytes.len() as u64;
            let recs = match decode_v2_records(&seg_bytes) {
                Ok(r) => r,
                Err(err) => {
                    return Ok(ExactArchivedTaskResult {
                        task_id: task_id.to_string(),
                        outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                            reason_code: "TASK_ARCHIVE_SEGMENT_CORRUPT".to_string(),
                            diagnostic: format!("corrupt segment '{seg_path}': {err}"),
                            recovery_hint: "Restore uncorrupted history before concluding absence."
                                .to_string(),
                        },
                        metrics,
                    });
                }
            };
            for rec in recs {
                if rec.plane != DatagramPlane::ControlPlane {
                    continue;
                }
                if let Some(parsed_id) = parse_glacier_task_payload_id(&rec.payload)
                    && parsed_id != task_id
                {
                    continue;
                }
                if let Some(ref sha) = rec.overflow_sha256 {
                    let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                    metrics.objects_read += 1;
                    let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)? else {
                        return Ok(ExactArchivedTaskResult {
                            task_id: task_id.to_string(),
                            outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                                reason_code: "TASK_ARCHIVE_RECEIPT_BLOB_MISSING".to_string(),
                                diagnostic: format!("missing overflow blob '{aux_rel}'"),
                                recovery_hint: "Fetch missing archive blobs before retrying."
                                    .to_string(),
                            },
                            metrics,
                        });
                    };
                    metrics.bytes_read += blob.len() as u64;
                    if let Ok(parsed) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
                        && parsed.task_id == task_id
                    {
                        let rec_hex = rec.record_id.to_hex();
                        let replace = best.as_ref().is_none_or(|(prev_ts, prev_hex, _)| {
                            parsed.completed_at > *prev_ts
                                || (parsed.completed_at == *prev_ts && rec_hex >= *prev_hex)
                        });
                        if replace {
                            best = Some((parsed.completed_at, rec_hex, parsed));
                        }
                    }
                }
            }
        }

        for arch_path in &arch_paths {
            if scanned_units >= max_scan {
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_INDEX_MISSING_SCAN_BOUND_EXCEEDED".to_string(),
                        diagnostic: format!(
                            "acceleration index missing/stale and bounded fallback scan stopped at {max_scan} units"
                        ),
                        recovery_hint: "Run SidecarStateRepo::rebuild_task_archive_index() to restore O(1) exact lookups.".to_string(),
                    },
                    metrics,
                });
            }
            scanned_units += 1;
            metrics.archives_scanned += 1;
            metrics.objects_read += 1;
            let Some(arch_bytes) = self.read_blob_pooled(&commit_oid, arch_path)? else {
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code: "TASK_ARCHIVE_MMBA_MISSING".to_string(),
                        diagnostic: format!("missing sealed archive '{arch_path}'"),
                        recovery_hint: "Fetch missing archive objects and rebuild index."
                            .to_string(),
                    },
                    metrics,
                });
            };
            metrics.bytes_read += arch_bytes.len() as u64;
            let recs = match decode_mmba_v2_records(&arch_bytes) {
                Ok(r) => r,
                Err(err) => {
                    return Ok(ExactArchivedTaskResult {
                        task_id: task_id.to_string(),
                        outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                            reason_code: "TASK_ARCHIVE_MMBA_CORRUPT".to_string(),
                            diagnostic: format!("corrupt sealed archive '{arch_path}': {err}"),
                            recovery_hint:
                                "Restore uncorrupted archives before concluding absence."
                                    .to_string(),
                        },
                        metrics,
                    });
                }
            };
            for rec in recs {
                if rec.plane != DatagramPlane::ControlPlane {
                    continue;
                }
                if let Some(parsed_id) = parse_glacier_task_payload_id(&rec.payload)
                    && parsed_id != task_id
                {
                    continue;
                }
                if let Some(ref sha) = rec.overflow_sha256 {
                    let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                    metrics.objects_read += 1;
                    let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)? else {
                        return Ok(ExactArchivedTaskResult {
                            task_id: task_id.to_string(),
                            outcome: ExactArchivedTaskOutcome::IncompleteHistory {
                                reason_code: "TASK_ARCHIVE_RECEIPT_BLOB_MISSING".to_string(),
                                diagnostic: format!("missing overflow blob '{aux_rel}'"),
                                recovery_hint: "Fetch missing archive blobs before retrying."
                                    .to_string(),
                            },
                            metrics,
                        });
                    };
                    metrics.bytes_read += blob.len() as u64;
                    if let Ok(parsed) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
                        && parsed.task_id == task_id
                    {
                        let rec_hex = rec.record_id.to_hex();
                        let replace = best.as_ref().is_none_or(|(prev_ts, prev_hex, _)| {
                            parsed.completed_at > *prev_ts
                                || (parsed.completed_at == *prev_ts && rec_hex >= *prev_hex)
                        });
                        if replace {
                            best = Some((parsed.completed_at, rec_hex, parsed));
                        }
                    }
                }
            }
        }

        if let Some((_, _, receipt)) = best {
            if is_restricted_task_receipt(&receipt) && !scope.allow_restricted {
                metrics.bytes_read = 0;
                return Ok(ExactArchivedTaskResult {
                    task_id: task_id.to_string(),
                    outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                        archive_commit_oid: Some(commit_oid),
                    },
                    metrics,
                });
            }
            let disposition = classify_archived_task_disposition(&receipt);
            return Ok(ExactArchivedTaskResult {
                task_id: task_id.to_string(),
                outcome: ExactArchivedTaskOutcome::Found {
                    receipt: Box::new(receipt),
                    disposition,
                    archive_commit_oid: commit_oid,
                },
                metrics,
            });
        }

        Ok(ExactArchivedTaskResult {
            task_id: task_id.to_string(),
            outcome: ExactArchivedTaskOutcome::AuthoritativeMiss {
                archive_commit_oid: Some(commit_oid),
            },
            metrics,
        })
    }

    /// Retrieve a completed/archived task receipt by exact `task_id` beyond any recent window (#2811).
    pub fn get_completed_task(
        &self,
        task_id: &str,
    ) -> Result<Option<TaskCompletionReceipt>, DecapodError> {
        let res = self.resolve_archived_task_exact(
            task_id,
            &ArchivedTaskReadScope {
                expected_repo_name: None,
                allow_restricted: true,
                max_unindexed_scan_segments: None,
            },
        )?;
        match res.outcome {
            ExactArchivedTaskOutcome::Found { receipt, .. } => Ok(Some(*receipt)),
            ExactArchivedTaskOutcome::AuthoritativeMiss { .. }
            | ExactArchivedTaskOutcome::UnavailableOrRestricted { .. } => Ok(None),
            ExactArchivedTaskOutcome::IncompleteHistory {
                reason_code,
                diagnostic,
                recovery_hint,
            } => Err(DecapodError::ValidationError(format!(
                "{reason_code}: {diagnostic}. {recovery_hint}"
            ))),
        }
    }

    /// Check in O(1) whether `task_id` already exists in the cold task archive.
    fn has_cold_archived_task_exact(&self, task_id: &str) -> Result<bool, DecapodError> {
        let res = self.resolve_archived_task_exact(
            task_id,
            &ArchivedTaskReadScope {
                expected_repo_name: None,
                allow_restricted: true,
                max_unindexed_scan_segments: None,
            },
        )?;
        match res.outcome {
            ExactArchivedTaskOutcome::Found { .. } => Ok(true),
            ExactArchivedTaskOutcome::AuthoritativeMiss { .. }
            | ExactArchivedTaskOutcome::UnavailableOrRestricted { .. } => Ok(false),
            ExactArchivedTaskOutcome::IncompleteHistory {
                reason_code,
                diagnostic,
                recovery_hint,
            } => Err(DecapodError::ValidationError(format!(
                "{reason_code}: {diagnostic}. {recovery_hint}"
            ))),
        }
    }

    /// Verify a prerequisite task via exact cold archive resolution on the
    /// already-synchronized local mirror. Legacy frontiers may contain unfinished
    /// archives or bare migrated IDs in `completed_ids`, so membership in
    /// `frontier.completed_ids` alone never proves completion.
    fn ensure_dependency_satisfied_for_completion(
        &self,
        frontier: &ActiveFrontierState,
        task_id: &str,
        dep: &str,
    ) -> Result<(), DecapodError> {
        if frontier.tasks.contains_key(dep) {
            return Err(DecapodError::ValidationError(format!(
                "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete while dependency '{dep}' is still active"
            )));
        }
        let cold = self.clone().local_only().resolve_archived_task_exact(
            dep,
            &ArchivedTaskReadScope {
                expected_repo_name: None,
                allow_restricted: true,
                max_unindexed_scan_segments: None,
            },
        )?;
        match cold.outcome {
            ExactArchivedTaskOutcome::Found {
                disposition: ArchivedTaskDisposition::CompletedWithProof,
                ..
            } => Ok(()),
            ExactArchivedTaskOutcome::Found {
                disposition:
                    ArchivedTaskDisposition::CompletedClaimedOnly
                    | ArchivedTaskDisposition::MigratedTerminalNoProof,
                ..
            } => Err(DecapodError::ValidationError(format!(
                "VALIDATION_HISTORY_DEPENDENCIES_BLOCKED: task '{task_id}' cannot complete because dependency '{dep}' lacks verified proof"
            ))),
            ExactArchivedTaskOutcome::Found {
                disposition: ArchivedTaskDisposition::ArchivedUnfinished,
                ..
            } => Err(DecapodError::ValidationError(format!(
                "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete because dependency '{dep}' was archived unfinished"
            ))),
            ExactArchivedTaskOutcome::IncompleteHistory {
                reason_code,
                diagnostic,
                recovery_hint,
            } => Err(DecapodError::ValidationError(format!(
                "{reason_code}: cannot verify dependency '{dep}' for '{task_id}': {diagnostic}. {recovery_hint}"
            ))),
            _ => Err(DecapodError::ValidationError(format!(
                "UNRESOLVED_DEPENDENCY: task '{task_id}' cannot complete while dependency '{dep}' is not done"
            ))),
        }
    }

    /// Prune any completed or archived IDs from hot frontier sets that are no longer referenced
    /// by any active task in `frontier.tasks` AND are confirmed present in the cold exact index.
    fn prune_unreferenced_cold_completed_ids(
        &self,
        frontier: &mut ActiveFrontierState,
        candidates: &[String],
    ) {
        if candidates.is_empty()
            || (frontier.completed_ids.is_empty() && frontier.archived_ids.is_empty())
        {
            return;
        }
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        let Ok(Some(commit_oid)) = self.resolve_ref_fast(&target_ref) else {
            return;
        };
        for dep in candidates {
            if (frontier.completed_ids.contains(dep) || frontier.archived_ids.contains(dep))
                && !frontier_references_task(frontier, dep)
                && self
                    .read_blob_pooled(&commit_oid, &task_archive_index_path(dep))
                    .ok()
                    .flatten()
                    .is_some()
            {
                frontier.completed_ids.remove(dep);
                frontier.archived_ids.remove(dep);
            }
        }
    }

    /// Bounded explicit recovery: rebuild the sharded O(1) exact task archive index
    /// (`note-data/index/tasks/...` + `_manifest.json`) from all active `.seg` segments and
    /// compacted `MMBA0002` `.mba` archives under `refs/decapod/governance/tasks` (#2811).
    pub fn rebuild_task_archive_index(
        &self,
    ) -> Result<TaskArchiveIndexRebuildReport, DecapodError> {
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write();
            let Some(base_oid) = self.resolve_ref_fast(&target_ref)? else {
                return Err(DecapodError::NotFound(
                    "no archived task history ref found to index".to_string(),
                ));
            };
            let seg_paths: Vec<String> = self
                .list_tree_paths(&base_oid, "note-data/active/writers")?
                .into_iter()
                .filter(|p| p.ends_with(".seg"))
                .collect();
            let arch_paths: Vec<String> = self
                .list_tree_paths(&base_oid, "note-data/archives")?
                .into_iter()
                .filter(|p| p.ends_with(".mba"))
                .collect();

            type ReceiptRank = (u64, u64, u64, bool, u64, RecordId);
            let mut best_by_id: BTreeMap<String, (ReceiptRank, TaskArchiveIndexEntry)> =
                BTreeMap::new();
            let mut corrupt_entries_skipped = 0usize;

            let mut ingest_records = |recs: Vec<GlacierV2Record>,
                                      corrupt: &mut usize|
             -> Result<(), DecapodError> {
                for rec in recs {
                    if rec.plane != DatagramPlane::ControlPlane {
                        continue;
                    }
                    let Some(ref sha) = rec.overflow_sha256 else {
                        continue;
                    };
                    if sha.len() < 4 {
                        *corrupt += 1;
                        continue;
                    }
                    let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                    let Some(blob) = self.read_blob_pooled(&base_oid, &aux_rel)? else {
                        *corrupt += 1;
                        continue;
                    };
                    if sha256_hex(&blob) != *sha {
                        *corrupt += 1;
                        continue;
                    }
                    let Ok(receipt) = serde_json::from_slice::<TaskCompletionReceipt>(&blob) else {
                        *corrupt += 1;
                        continue;
                    };
                    let rec_hex = rec.record_id.to_hex();
                    let recorded_at = rec
                        .bitemporal
                        .as_ref()
                        .map(|b| b.recorded_at_unix)
                        .unwrap_or(rec.time_unix);
                    let rank = (
                        receipt.completed_at,
                        receipt.final_revision,
                        receipt.proof_revision,
                        receipt.has_commit_bound_proof(),
                        recorded_at,
                        rec.record_id,
                    );
                    let entry = build_task_archive_index_entry(&receipt, sha, &rec_hex);
                    let replace = best_by_id
                        .get(&receipt.task_id)
                        .is_none_or(|(prev_rank, _)| rank >= *prev_rank);
                    if replace {
                        best_by_id.insert(receipt.task_id.clone(), (rank, entry));
                    }
                }
                Ok(())
            };

            for seg_path in &seg_paths {
                let Some(seg_bytes) = self.read_blob_pooled(&base_oid, seg_path)? else {
                    corrupt_entries_skipped += 1;
                    continue;
                };
                match decode_v2_records(&seg_bytes) {
                    Ok(recs) => ingest_records(recs, &mut corrupt_entries_skipped)?,
                    Err(_) => corrupt_entries_skipped += 1,
                }
            }
            for arch_path in &arch_paths {
                let Some(arch_bytes) = self.read_blob_pooled(&base_oid, arch_path)? else {
                    corrupt_entries_skipped += 1;
                    continue;
                };
                match decode_mmba_v2_records(&arch_bytes) {
                    Ok(recs) => ingest_records(recs, &mut corrupt_entries_skipped)?,
                    Err(_) => corrupt_entries_skipped += 1,
                }
            }

            let complete = corrupt_entries_skipped == 0;
            let mut files: Vec<CommitFileEntry> = Vec::with_capacity(best_by_id.len() + 1);
            for (tid, (_, entry)) in &best_by_id {
                let bytes = serde_json::to_vec(entry)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                files.push((task_archive_index_path(tid), bytes));
            }
            let manifest = TaskArchiveIndexManifest {
                schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
                indexed_commit_count: (seg_paths.len() + arch_paths.len()) as u64,
                indexed_task_count: best_by_id.len() as u64,
                complete,
                rebuilt_at_secs: now_unix_secs(),
                compacted_archive_count: arch_paths.len() as u64,
            };
            files.push((
                TASK_ARCHIVE_INDEX_MANIFEST_PATH.to_string(),
                serde_json::to_vec(&manifest)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            ));

            let new_oid = self.create_unattached_commit(
                Some(&base_oid),
                &files,
                &format!(
                    "governance.tasks.rebuild_index ({} tasks, complete={complete})",
                    best_by_id.len()
                ),
            )?;
            let ops = vec![RefCasOp::Update {
                ref_name: target_ref.clone(),
                new_oid: new_oid.clone(),
                expected_old_oid: Some(base_oid),
            }];
            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => {
                    return Ok(TaskArchiveIndexRebuildReport {
                        archive_commit_oid: new_oid,
                        segments_scanned: seg_paths.len(),
                        archives_scanned: arch_paths.len(),
                        indexed_tasks: best_by_id.len(),
                        corrupt_entries_skipped,
                        complete,
                    });
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries rebuilding task archive index".to_string(),
        ))
    }

    /// Roll over / compact older active task writer segments in `refs/decapod/governance/tasks`
    /// into immutable sealed `MMBA0002` Glacier v2 archives while preserving 100% of
    /// `note-data/aux/*.blob` receipts and sharded `note-data/index/tasks/` O(1) lookup pointers
    /// (#2811, #2652).
    pub fn compact_completed_task_history(
        &self,
        keep_recent_segments: usize,
    ) -> Result<TaskHistoryCompactionReport, DecapodError> {
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write();
            let Some(base_oid) = self.resolve_ref_fast(&target_ref)? else {
                return Ok(TaskHistoryCompactionReport {
                    archive_commit_oid: String::new(),
                    segments_compacted: 0,
                    segments_retained_active: 0,
                    records_sealed: 0,
                    archives_created: 0,
                    indexed_tasks_preserved: 0,
                    bytes_copied_to_archives: 0,
                });
            };
            let seg_paths: Vec<String> = self
                .list_tree_paths(&base_oid, "note-data/active/writers")?
                .into_iter()
                .filter(|p| p.ends_with(".seg"))
                .collect();
            if seg_paths.len() <= keep_recent_segments {
                let idx_count = self
                    .list_tree_paths(&base_oid, "note-data/index/tasks")?
                    .into_iter()
                    .filter(|p| p.ends_with(".json") && p != TASK_ARCHIVE_INDEX_MANIFEST_PATH)
                    .count();
                return Ok(TaskHistoryCompactionReport {
                    archive_commit_oid: base_oid,
                    segments_compacted: 0,
                    segments_retained_active: seg_paths.len(),
                    records_sealed: 0,
                    archives_created: 0,
                    indexed_tasks_preserved: idx_count,
                    bytes_copied_to_archives: 0,
                });
            }

            let mut seg_entries: Vec<(u64, String, Vec<GlacierV2Record>)> =
                Vec::with_capacity(seg_paths.len());
            for seg_path in &seg_paths {
                let Some(seg_bytes) = self.read_blob_pooled(&base_oid, seg_path)? else {
                    continue;
                };
                let recs = decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)?;
                let max_ts = recs.iter().map(|r| r.time_unix).max().unwrap_or(0);
                seg_entries.push((max_ts, seg_path.clone(), recs));
            }
            // Oldest first so we compact the oldest segments and retain the newest `keep_recent_segments`.
            seg_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let compact_count = seg_entries.len().saturating_sub(keep_recent_segments);
            let mut records_to_seal: Vec<GlacierV2Record> = Vec::new();
            let mut delete_paths: Vec<String> = Vec::with_capacity(compact_count);
            for (_, path, recs) in seg_entries.into_iter().take(compact_count) {
                delete_paths.push(path);
                records_to_seal.extend(recs);
            }
            if records_to_seal.is_empty() {
                return Ok(TaskHistoryCompactionReport {
                    archive_commit_oid: base_oid,
                    segments_compacted: 0,
                    segments_retained_active: seg_paths.len(),
                    records_sealed: 0,
                    archives_created: 0,
                    indexed_tasks_preserved: 0,
                    bytes_copied_to_archives: 0,
                });
            }

            let existing_archives: Vec<String> = self
                .list_tree_paths(&base_oid, "note-data/archives")?
                .into_iter()
                .filter(|p| p.ends_with(".mba"))
                .collect();
            let next_archive_seq = existing_archives.len() as u32;

            let stage = tempfile::tempdir().map_err(DecapodError::IoError)?;
            let store = ScaleStore::open(stage.path()).map_err(DecapodError::ValidationError)?;
            let mut archives_created = 0usize;
            for chunk in records_to_seal.chunks(memoria_core::scale_store::ARCHIVE_CAPACITY) {
                let mut batch = chunk.to_vec();
                store
                    .seal_v2_archive_tiered(&mut batch)
                    .map_err(DecapodError::ValidationError)?;
                archives_created += 1;
            }
            let mut staged_files = Vec::new();
            collect_dir_files(stage.path(), stage.path(), "note-data", &mut staged_files)?;

            // Namespace newly sealed archives sequentially so repeated compactions never overwrite earlier archives.
            let mut commit_files: Vec<CommitFileEntry> = Vec::new();
            let mut bytes_copied_to_archives = 0u64;
            let mut seq_offset = 0u32;
            for (rel, bytes) in staged_files {
                if rel.ends_with(".mba") {
                    let unique_id = next_archive_seq + seq_offset;
                    seq_offset += 1;
                    bytes_copied_to_archives += bytes.len() as u64;
                    commit_files.push((
                        format!("note-data/archives/v2_task_{unique_id:06}.mba"),
                        bytes,
                    ));
                }
            }

            // Ensure every compacted record has an exact index entry preserved!
            let mut indexed_seen: BTreeSet<String> = BTreeSet::new();
            for rec in &records_to_seal {
                if let Some(ref sha) = rec.overflow_sha256
                    && sha.len() >= 4
                {
                    let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                    if let Some(blob) = self.read_blob_pooled(&base_oid, &aux_rel)?
                        && let Ok(receipt) = serde_json::from_slice::<TaskCompletionReceipt>(&blob)
                    {
                        let idx_rel = task_archive_index_path(&receipt.task_id);
                        if self.read_blob_pooled(&base_oid, &idx_rel)?.is_none()
                            && indexed_seen.insert(receipt.task_id.clone())
                        {
                            let entry = build_task_archive_index_entry(
                                &receipt,
                                sha,
                                &rec.record_id.to_hex(),
                            );
                            commit_files.push((
                                idx_rel,
                                serde_json::to_vec(&entry)
                                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
                            ));
                        }
                    }
                }
            }

            let prev_manifest = self
                .read_blob_pooled(&base_oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)?
                .and_then(|b| serde_json::from_slice::<TaskArchiveIndexManifest>(&b).ok());
            let prev_complete = prev_manifest.as_ref().is_some_and(|m| m.complete);
            let idx_count = self
                .list_tree_paths(&base_oid, "note-data/index/tasks")?
                .into_iter()
                .filter(|p| p.ends_with(".json") && p != TASK_ARCHIVE_INDEX_MANIFEST_PATH)
                .count()
                + indexed_seen.len();
            let updated_manifest = TaskArchiveIndexManifest {
                schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
                indexed_commit_count: prev_manifest
                    .as_ref()
                    .map(|m| m.indexed_commit_count + 1)
                    .unwrap_or(1),
                indexed_task_count: idx_count as u64,
                complete: prev_complete,
                rebuilt_at_secs: now_unix_secs(),
                compacted_archive_count: (existing_archives.len() + archives_created) as u64,
            };
            commit_files.push((
                TASK_ARCHIVE_INDEX_MANIFEST_PATH.to_string(),
                serde_json::to_vec(&updated_manifest)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            ));

            let new_oid = self.create_unattached_commit_with_deletions(
                Some(&base_oid),
                &commit_files,
                &delete_paths,
                &format!(
                    "governance.tasks.compact ({} segments -> {} MMBA0002 archives, {} retained)",
                    delete_paths.len(),
                    archives_created,
                    keep_recent_segments
                ),
            )?;
            let ops = vec![RefCasOp::Update {
                ref_name: target_ref.clone(),
                new_oid: new_oid.clone(),
                expected_old_oid: Some(base_oid),
            }];
            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => {
                    return Ok(TaskHistoryCompactionReport {
                        archive_commit_oid: new_oid,
                        segments_compacted: delete_paths.len(),
                        segments_retained_active: seg_paths
                            .len()
                            .saturating_sub(delete_paths.len()),
                        records_sealed: records_to_seal.len(),
                        archives_created,
                        indexed_tasks_preserved: idx_count,
                        bytes_copied_to_archives,
                    });
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries compacting task history".to_string(),
        ))
    }

    /// Faithfully record a batch of closed `TaskCompletionReceipt` records into
    /// `refs/decapod/governance/tasks` (writing full `.seg`, content-addressed `.blob`,
    /// sharded O(1) index entries, and `_manifest.json`) while updating frontier closure
    /// accounting (`actual_closed_task_count`, `archived_task_count`, `migrated_terminal_count`)
    /// WITHOUT bloating `frontier.completed_ids` with unreferenced historical IDs (#2811, #2652).
    pub fn record_completed_tasks_batch(
        &self,
        receipts: &[TaskCompletionReceipt],
    ) -> Result<usize, DecapodError> {
        if receipts.is_empty() {
            return Ok(0);
        }
        let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write();
            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            let archive_base = self.resolve_ref_fast(&archive_ref)?;

            let prev_manifest = archive_base
                .as_deref()
                .and_then(|oid| {
                    self.read_blob_pooled(oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)
                        .ok()
                        .flatten()
                })
                .and_then(|b| serde_json::from_slice::<TaskArchiveIndexManifest>(&b).ok());
            let index_stays_complete = archive_base.is_none()
                || prev_manifest.as_ref().is_some_and(|m| {
                    m.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION && m.complete
                });

            let mut archive_files: Vec<CommitFileEntry> =
                Vec::with_capacity(receipts.len() * 2 + 64);
            let mut latest_by_id: BTreeMap<String, (u64, String, TaskArchiveIndexEntry)> =
                BTreeMap::new();
            let mut glacier_records: Vec<GlacierV2Record> = Vec::with_capacity(receipts.len());
            let mut migrated_added = 0u64;

            for (i, receipt) in receipts.iter().enumerate() {
                let receipt_bytes = serde_json::to_vec(receipt)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                let receipt_sha = sha256_hex(&receipt_bytes);
                let rec_id = RecordId::generate(&format!("governance-tasks-batch-{i}"));
                let rec_hex = rec_id.to_hex();
                let mut meta = Metadata::default();
                meta.set(NodeKind::Task);
                if is_restricted_task_receipt(receipt) {
                    meta.set(Sensitivity::Restricted);
                } else {
                    meta.set(Sensitivity::Internal);
                }
                let label_name = if receipt.status == "archived" {
                    "task.archived"
                } else {
                    "task.completed"
                };
                let glacier_rec = GlacierV2Record {
                    record_id: rec_id,
                    legacy_id: None,
                    plane: DatagramPlane::ControlPlane,
                    metadata_bits: meta.bits(),
                    metadata_present: meta.presence(),
                    time_unix: receipt.completed_at,
                    source_id: fnv1a32(&receipt.completed_by),
                    labels: vec![fnv1a32(label_name)],
                    payload: truncate_utf8(
                        &format!(
                            "{}:{}:gen={}:proof={}",
                            receipt.status,
                            receipt.task_id,
                            receipt.lease_generation,
                            receipt.proof_digest
                        ),
                        MAX_DATAGRAM_PAYLOAD_BYTES,
                    ),
                    provenance: format!(
                        "decapod:control:todo.{}:{}",
                        receipt.status, receipt.completed_by
                    ),
                    bitemporal: Some(GlacierBitemporal {
                        valid_from_unix: Some(receipt.completed_at),
                        valid_until_unix: None,
                        recorded_at_unix: receipt.completed_at,
                        status: GlacierBitemporalStatus::Active,
                        superseded_by: None,
                    }),
                    overflow_sha256: Some(receipt_sha.clone()),
                    overflow_len: receipt_bytes.len() as u64,
                    redacted: false,
                };
                glacier_records.push(glacier_rec);
                archive_files.push((
                    format!("note-data/aux/{}/{receipt_sha}.blob", &receipt_sha[..2]),
                    receipt_bytes,
                ));
                let idx_entry = build_task_archive_index_entry(receipt, &receipt_sha, &rec_hex);
                let replace =
                    latest_by_id
                        .get(&receipt.task_id)
                        .is_none_or(|(prev_ts, prev_hex, _)| {
                            receipt.completed_at > *prev_ts
                                || (receipt.completed_at == *prev_ts && rec_hex >= *prev_hex)
                        });
                if replace {
                    latest_by_id.insert(
                        receipt.task_id.clone(),
                        (receipt.completed_at, rec_hex, idx_entry),
                    );
                }

                frontier.tasks.remove(&receipt.task_id);
                if receipt.status != "archived"
                    && frontier_references_task(&frontier, &receipt.task_id)
                {
                    frontier.completed_ids.insert(receipt.task_id.clone());
                }
                if receipt.migrated_no_proof {
                    migrated_added += 1;
                }
            }
            for chunk in glacier_records.chunks(256) {
                let seg_id = chunk[0].record_id.to_hex();
                let seg_bytes = encode_v2_records(chunk);
                archive_files.push((
                    format!("note-data/active/writers/governance/{seg_id}.seg"),
                    seg_bytes,
                ));
            }

            for (tid, (_, _, entry)) in &latest_by_id {
                archive_files.push((
                    task_archive_index_path(tid),
                    serde_json::to_vec(entry)
                        .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
                ));
            }
            let manifest = TaskArchiveIndexManifest {
                schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
                indexed_commit_count: prev_manifest
                    .as_ref()
                    .map(|m| m.indexed_commit_count + 1)
                    .unwrap_or(1),
                indexed_task_count: prev_manifest
                    .as_ref()
                    .map(|m| m.indexed_task_count + latest_by_id.len() as u64)
                    .unwrap_or(latest_by_id.len() as u64),
                complete: index_stays_complete,
                rebuilt_at_secs: now_unix_secs(),
                compacted_archive_count: prev_manifest
                    .as_ref()
                    .map(|m| m.compacted_archive_count)
                    .unwrap_or(0),
            };
            archive_files.push((
                TASK_ARCHIVE_INDEX_MANIFEST_PATH.to_string(),
                serde_json::to_vec(&manifest)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            ));

            frontier.archived_task_count += receipts.len() as u64;
            frontier.actual_closed_task_count += receipts.len() as u64;
            frontier.migrated_terminal_count += migrated_added;
            let frontier_bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let frontier_files = vec![("frontier/active.json".to_string(), frontier_bytes)];
            let frontier_msg = format!("todo.close_batch ({} tasks)", receipts.len());
            let archive_msg = format!("governance.task.batch ({} receipts)", receipts.len());

            let commit_oids = self.create_unattached_commits_batch(&[
                (frontier_oid.as_deref(), &frontier_files, &frontier_msg),
                (archive_base.as_deref(), &archive_files, &archive_msg),
            ])?;
            let ops = vec![
                RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: commit_oids[0].clone(),
                    expected_old_oid: frontier_oid,
                },
                RefCasOp::Update {
                    ref_name: archive_ref.clone(),
                    new_oid: commit_oids[1].clone(),
                    expected_old_oid: archive_base,
                },
            ];
            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => return Ok(receipts.len()),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries recording completed tasks batch".to_string(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_task_archive_spec(
        &self,
        task: &FrontierTask,
        status: &str,
        actor: &str,
        lease_generation: u64,
        final_revision: u64,
        proof_digest: &str,
        provenance: &TaskCompletionProvenance,
        now_secs: u64,
        decision_binding: Option<TaskDecisionBinding>,
    ) -> Result<PreparedArchiveCommit, DecapodError> {
        let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        let archive_base = self.resolve_ref_fast(&archive_ref)?;
        let prev_manifest = archive_base
            .as_deref()
            .and_then(|oid| {
                self.read_blob_pooled(oid, TASK_ARCHIVE_INDEX_MANIFEST_PATH)
                    .ok()
                    .flatten()
            })
            .and_then(|b| serde_json::from_slice::<TaskArchiveIndexManifest>(&b).ok());
        let index_stays_complete = archive_base.is_none()
            || prev_manifest.as_ref().is_some_and(|m| {
                m.schema_version == TASK_ARCHIVE_INDEX_SCHEMA_VERSION && m.complete
            });
        let default_verification_status = if status == "archived" {
            Some("ARCHIVED".to_string())
        } else if proof_digest.trim().is_empty() || proof_digest.trim().starts_with("cli:claimed") {
            Some("CLAIMED".to_string())
        } else {
            None
        };
        let receipt = TaskCompletionReceipt {
            task_id: task.id.clone(),
            hash: task.hash.clone(),
            title: task.title.clone(),
            description: task.description.clone(),
            status: status.to_string(),
            priority: task.priority.clone(),
            category: task.category.clone(),
            component: task.component.clone(),
            scope: task.scope.clone(),
            dir_path: task.dir_path.clone(),
            owner: task.owner.clone(),
            r#ref: task.r#ref.clone(),
            parent_task_id: task.parent_task_id.clone(),
            due: task.due.clone(),
            one_shot: task.one_shot,
            tags: task.tags.clone(),
            created_at: task.created_at,
            completed_by: actor.to_string(),
            lease_generation,
            final_revision,
            proof_digest: proof_digest.to_string(),
            completed_at: now_secs,
            archive_ref: archive_ref.clone(),
            migrated_no_proof: false,
            decision_binding,
            verification_status: provenance
                .verification_status
                .clone()
                .or(default_verification_status),
            validated_commit_sha: provenance.validated_commit_sha.clone(),
            validation_record_id: provenance.validation_record_id.clone(),
            validation_record_digest: provenance.validation_record_digest.clone(),
            repository_identity: provenance.repository_identity.clone(),
            requirement_rule_id: provenance.requirement_rule_id.clone(),
            requirement_version_id: provenance.requirement_version_id.clone(),
            proof_revision: 0,
        };
        let receipt_bytes = serde_json::to_vec(&receipt)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let receipt_sha = sha256_hex(&receipt_bytes);
        let rec_id = RecordId::generate("governance-tasks");
        let rec_hex = rec_id.to_hex();
        let mut meta = Metadata::default();
        meta.set(NodeKind::Task);
        if is_restricted_task_receipt(&receipt) {
            meta.set(Sensitivity::Restricted);
        } else {
            meta.set(Sensitivity::Internal);
        }
        let label_name = if status == "archived" {
            "task.archived"
        } else {
            "task.completed"
        };
        let glacier_rec = GlacierV2Record {
            record_id: rec_id,
            legacy_id: None,
            plane: DatagramPlane::ControlPlane,
            metadata_bits: meta.bits(),
            metadata_present: meta.presence(),
            time_unix: now_secs,
            source_id: fnv1a32(actor),
            labels: vec![fnv1a32(label_name)],
            payload: truncate_utf8(
                &format!(
                    "{status}:{}:gen={lease_generation}:proof={proof_digest}",
                    task.id
                ),
                MAX_DATAGRAM_PAYLOAD_BYTES,
            ),
            provenance: format!("decapod:control:todo.{status}:{actor}"),
            bitemporal: Some(GlacierBitemporal {
                valid_from_unix: Some(now_secs),
                valid_until_unix: None,
                recorded_at_unix: now_secs,
                status: GlacierBitemporalStatus::Active,
                superseded_by: None,
            }),
            overflow_sha256: Some(receipt_sha.clone()),
            overflow_len: receipt_bytes.len() as u64,
            redacted: false,
        };
        let seg_bytes = encode_v2_records(&[glacier_rec]);
        let idx_entry = build_task_archive_index_entry(&receipt, &receipt_sha, &rec_hex);
        let idx_bytes = serde_json::to_vec(&idx_entry)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let manifest = TaskArchiveIndexManifest {
            schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
            indexed_commit_count: prev_manifest
                .as_ref()
                .map(|m| m.indexed_commit_count + 1)
                .unwrap_or(1),
            indexed_task_count: prev_manifest
                .as_ref()
                .map(|m| m.indexed_task_count + 1)
                .unwrap_or(1),
            complete: index_stays_complete,
            rebuilt_at_secs: prev_manifest
                .as_ref()
                .map(|m| m.rebuilt_at_secs)
                .unwrap_or(now_secs),
            compacted_archive_count: prev_manifest
                .as_ref()
                .map(|m| m.compacted_archive_count)
                .unwrap_or(0),
        };
        let manifest_bytes = serde_json::to_vec(&manifest)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let files = vec![
            (
                format!("note-data/active/writers/governance/{rec_hex}.seg"),
                seg_bytes,
            ),
            (
                format!("note-data/aux/{}/{receipt_sha}.blob", &receipt_sha[..2]),
                receipt_bytes,
            ),
            (task_archive_index_path(&task.id), idx_bytes),
            (TASK_ARCHIVE_INDEX_MANIFEST_PATH.to_string(), manifest_bytes),
        ];
        let message = format!("governance.task.{status} {}", task.id);
        Ok(PreparedArchiveCommit {
            archive_ref,
            archive_base,
            files,
            message,
            receipt,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_task_archive_commit(
        &self,
        task: &FrontierTask,
        status: &str,
        actor: &str,
        lease_generation: u64,
        final_revision: u64,
        proof_digest: &str,
        provenance: &TaskCompletionProvenance,
        now_secs: u64,
        decision_binding: Option<TaskDecisionBinding>,
    ) -> Result<(String, Option<String>, String, TaskCompletionReceipt), DecapodError> {
        let prepared = self.prepare_task_archive_spec(
            task,
            status,
            actor,
            lease_generation,
            final_revision,
            proof_digest,
            provenance,
            now_secs,
            decision_binding,
        )?;
        let new_archive_oid = self.create_unattached_commit(
            prepared.archive_base.as_deref(),
            &prepared.files,
            &prepared.message,
        )?;
        Ok((
            prepared.archive_ref,
            prepared.archive_base,
            new_archive_oid,
            prepared.receipt,
        ))
    }

    // ------------------------------------------------------------------------
    // Plane 2: Governance Dataset & Scale Archival (ControlPlane Only!)
    // ------------------------------------------------------------------------

    /// Enforce the hard authority wall: reject any `DatagramPlane::AdvisoryMemory` record
    /// submitted as `ControlPlane` operational/governance evidence.
    pub fn enforce_control_plane_record(rec: &GlacierV2Record) -> Result<(), DecapodError> {
        if rec.plane != DatagramPlane::ControlPlane {
            return Err(DecapodError::ValidationError(format!(
                "AUTHORITY_WALL_VIOLATION: record {} carries plane '{:?}'; AdvisoryMemory can NEVER mutate ControlPlane state, forge leases/approvals, or discharge obligations",
                rec.record_id, rec.plane
            )));
        }
        Ok(())
    }

    /// Reject any attempt to feed an `AdvisoryMemory` record as a `ControlPlane` proof.
    pub fn validate_control_proof_record(
        &self,
        source_ref: &str,
        record_id_hex: &str,
    ) -> Result<GlacierV2Record, DecapodError> {
        let expected_id =
            RecordId::from_hex(record_id_hex).map_err(DecapodError::ValidationError)?;
        let commit = self.resolve_ref_fast(source_ref)?.ok_or_else(|| {
            DecapodError::NotFound(format!("control proof ref '{source_ref}' not found"))
        })?;
        for path in self
            .list_tree_paths(&commit, "note-data/active")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
        {
            if let Some(bytes) = self.read_blob_pooled(&commit, &path)? {
                for rec in decode_v2_records(&bytes).map_err(DecapodError::ValidationError)? {
                    if rec.record_id == expected_id {
                        Self::enforce_control_plane_record(&rec)?;
                        return Ok(rec);
                    }
                }
            }
        }
        Err(DecapodError::NotFound(format!(
            "control proof record {record_id_hex} not found at {source_ref}"
        )))
    }

    /// Bulk-seal synthetic or migrated archived `ControlPlane` records into immutable
    /// Glacier `MMBA0002` archives under `refs/decapod/governance/archive` so scaling
    /// benchmarks can evaluate hot-frontier latency against 10K / 100K / 1M+ archived records.
    pub fn seed_sealed_glacier_archives(
        &self,
        records: &[GlacierV2Record],
    ) -> Result<(usize, String), DecapodError> {
        if records.is_empty() {
            return Ok((0, String::new()));
        }
        for rec in records {
            Self::enforce_control_plane_record(rec)?;
        }
        let stage = tempfile::tempdir().map_err(DecapodError::IoError)?;
        let store = ScaleStore::open(stage.path()).map_err(DecapodError::ValidationError)?;
        let mut sealed = 0usize;
        for chunk in records.chunks(memoria_core::scale_store::ARCHIVE_CAPACITY) {
            let mut batch = chunk.to_vec();
            store
                .seal_v2_archive_tiered(&mut batch)
                .map_err(DecapodError::ValidationError)?;
            sealed += 1;
        }
        let mut files = Vec::new();
        collect_dir_files(stage.path(), stage.path(), "note-data", &mut files)?;
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/archive");
        let commit_oid = self.commit_files_to_ref_internal(
            "gov-archive",
            &target_ref,
            &files,
            Vec::new(),
            &format!(
                "archive: seal {} ControlPlane Glacier v2 records across {} archives",
                records.len(),
                sealed
            ),
        )?;

        // Distinguish bulk-seeded Glacier archive records from actual task closures (#2652):
        // - `seeded_archive_count` records bulk-seeded Glacier archive records ONLY.
        // - `actual_closed_task_count` remains untouched (only actual closures increment it).
        // - `archived_task_count` continues reflecting the combined total for compatibility.
        self.mutate_frontier_cas("archive: bump seeded_archive_count", |f| {
            f.seeded_archive_count += records.len() as u64;
            f.archived_task_count += records.len() as u64;
            Ok(())
        })?;
        Ok((sealed, commit_oid))
    }

    // ------------------------------------------------------------------------
    // Plane 3: Hot Frontier & Atomic Multi-Ref CAS Leases
    // ------------------------------------------------------------------------

    fn git_dir_fast(&self) -> Option<PathBuf> {
        let dot_git = self.repo_root.join(".git");
        let candidate = if dot_git.is_dir() {
            dot_git
        } else if self.repo_root.join("HEAD").is_file() && self.repo_root.join("refs").is_dir() {
            self.repo_root.clone()
        } else {
            return None;
        };
        if candidate.join("reftable").is_dir() {
            return None;
        }
        Some(candidate)
    }

    fn list_tree_paths(&self, commit_oid: &str, subdir: &str) -> Result<Vec<String>, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.list_commit_paths(commit_oid, subdir);
        }
        let raw_ls = git_in_dir(
            &self.repo_root,
            &["ls-tree", "-r", "--name-only", commit_oid, subdir],
            &[],
        )
        .unwrap_or_default();
        Ok(String::from_utf8_lossy(&raw_ls)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn commit_files_to_ref_internal(
        &self,
        lock_slug: &str,
        ref_name: &str,
        files: &[(String, Vec<u8>)],
        index_rows: Vec<memoria_core::storage_backend::RecordLookupRow>,
        message: &str,
    ) -> Result<String, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.commit_files_to_ref(ref_name, files, index_rows, message);
        }
        let _ref_lock = acquire_local_sidecar_ref_lock(&self.repo_root, lock_slug)?;
        commit_files_to_writer_ref(&self.repo_root, ref_name, files, message)
            .map_err(DecapodError::ValidationError)
    }

    pub(crate) fn resolve_ref_fast(&self, ref_name: &str) -> Result<Option<String>, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.resolve_ref(ref_name);
        }
        let Some(git_dir) = self.git_dir_fast() else {
            return resolve_ref_opt(&self.repo_root, ref_name)
                .map_err(DecapodError::ValidationError);
        };
        let loose_path = git_dir.join(ref_name);
        if let Ok(raw) = fs::read_to_string(&loose_path) {
            let trimmed = raw.trim();
            if trimmed.starts_with("ref:") {
                return resolve_ref_opt(&self.repo_root, ref_name)
                    .map_err(DecapodError::ValidationError);
            }
            if is_valid_git_oid(trimmed) {
                return Ok(Some(trimmed.to_string()));
            }
        }
        let packed_path = git_dir.join("packed-refs");
        if let Ok(packed) = fs::read_to_string(&packed_path) {
            for line in packed.lines() {
                if line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(oid), Some(name)) = (parts.next(), parts.next())
                    && name == ref_name
                    && is_valid_git_oid(oid)
                {
                    return Ok(Some(oid.to_string()));
                }
            }
        }
        Ok(None)
    }

    fn read_blob_pooled(
        &self,
        commit_oid: &str,
        rel_path: &str,
    ) -> Result<Option<Vec<u8>>, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.read_commit_blob(commit_oid, rel_path);
        }
        let mut guard = self
            .batch_reader
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(reader) = guard.as_mut() {
            match reader.read_blob(commit_oid, rel_path) {
                Ok(Some(bytes)) => return Ok(Some(bytes)),
                Ok(None) | Err(_) => {
                    // Reopen once to observe freshly packed objects written by concurrent processes.
                    *guard = Some(
                        GitBatchReader::open(&self.repo_root)
                            .map_err(DecapodError::ValidationError)?,
                    );
                    return guard
                        .as_mut()
                        .expect("batch reader reinitialized")
                        .read_blob(commit_oid, rel_path)
                        .map_err(DecapodError::ValidationError);
                }
            }
        }
        // Cap persistent pooled readers process-wide to prevent FD exhaustion under high thread fan-out.
        let prev = OPEN_POOLED_BATCH_READERS.fetch_add(1, Ordering::AcqRel);
        if prev < MAX_POOLED_BATCH_READERS {
            match GitBatchReader::open(&self.repo_root) {
                Ok(mut reader) => {
                    let res = reader
                        .read_blob(commit_oid, rel_path)
                        .map_err(DecapodError::ValidationError);
                    *guard = Some(reader);
                    return res;
                }
                Err(err) => {
                    OPEN_POOLED_BATCH_READERS.fetch_sub(1, Ordering::AcqRel);
                    return Err(DecapodError::ValidationError(err));
                }
            }
        }
        OPEN_POOLED_BATCH_READERS.fetch_sub(1, Ordering::AcqRel);
        drop(guard);
        let mut ephemeral =
            GitBatchReader::open(&self.repo_root).map_err(DecapodError::ValidationError)?;
        ephemeral
            .read_blob(commit_oid, rel_path)
            .map_err(DecapodError::ValidationError)
    }

    fn load_frontier_raw(&self) -> Result<ActiveFrontierState, DecapodError> {
        let (_, frontier) = self.load_frontier_with_oid()?;
        Ok(frontier)
    }

    /// Insert a batch of active frontier tasks in ONE atomic frontier CAS commit
    /// (skips task IDs already present in active, completed, or archived sets for idempotent resume).
    pub fn add_tasks_batch(&self, tasks: Vec<FrontierTask>) -> Result<usize, DecapodError> {
        if tasks.is_empty() {
            return Ok(0);
        }
        self.mutate_frontier_cas(
            &format!("todo.add_batch ({} tasks)", tasks.len()),
            |frontier| {
                let mut inserted = 0usize;
                for mut task in tasks.clone() {
                    if task.id.trim().is_empty() || task.title.trim().is_empty() {
                        continue;
                    }
                    if frontier.tasks.contains_key(&task.id)
                        || frontier.completed_ids.contains(&task.id)
                        || frontier.archived_ids.contains(&task.id)
                        || self.has_cold_archived_task_exact(&task.id)?
                    {
                        continue;
                    }
                    task.depends_on.retain(|d| d != &task.id);
                    // Recover any previously unreferenced closed or archived prerequisite cited by this task (#2479, #2652).
                    for dep in &task.depends_on {
                        if !frontier.tasks.contains_key(dep)
                            && !frontier.completed_ids.contains(dep)
                            && !frontier.archived_ids.contains(dep)
                        {
                            let cold = self.resolve_archived_task_exact(
                                dep,
                                &ArchivedTaskReadScope {
                                    expected_repo_name: None,
                                    allow_restricted: true,
                                    max_unindexed_scan_segments: None,
                                },
                            )?;
                            if let ExactArchivedTaskOutcome::Found { disposition, .. } =
                                cold.outcome
                            {
                                match disposition {
                                    ArchivedTaskDisposition::CompletedWithProof
                                    | ArchivedTaskDisposition::CompletedClaimedOnly
                                    | ArchivedTaskDisposition::MigratedTerminalNoProof => {
                                        frontier.completed_ids.insert(dep.clone());
                                    }
                                    ArchivedTaskDisposition::ArchivedUnfinished => {
                                        frontier.archived_ids.insert(dep.clone());
                                    }
                                    ArchivedTaskDisposition::Unknown => {}
                                }
                            }
                        }
                    }
                    task.revision = task.revision.max(1);
                    frontier.tasks.insert(task.id.clone(), task);
                    inserted += 1;
                }
                // Populate reverse `blocks` edges across the active frontier.
                let dep_edges: Vec<(String, Vec<String>)> = frontier
                    .tasks
                    .values()
                    .map(|t| (t.id.clone(), t.depends_on.clone()))
                    .collect();
                for (tid, deps) in dep_edges {
                    for dep in deps {
                        if let Some(dep_task) = frontier.tasks.get_mut(&dep)
                            && !dep_task.blocks.contains(&tid)
                        {
                            dep_task.blocks.push(tid.clone());
                        }
                    }
                }
                Ok(inserted)
            },
        )
    }

    /// Idempotently seed migrated completed task IDs into the cold exact archive
    /// (`refs/decapod/governance/tasks` with `migrated_no_proof = true`, zero fabricated proof)
    /// and retain in `frontier.completed_ids` ONLY IDs currently referenced by active tasks (#2652, #2811).
    pub fn seed_migrated_completed_ids(
        &self,
        completed_ids: &[String],
    ) -> Result<usize, DecapodError> {
        if completed_ids.is_empty() {
            return Ok(0);
        }
        let now_secs = now_unix_secs();
        let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
        let mut unique_new: Vec<TaskCompletionReceipt> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for raw_id in completed_ids {
            let id = raw_id.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            if self.has_cold_archived_task_exact(id)? {
                continue;
            }
            unique_new.push(TaskCompletionReceipt {
                task_id: id.to_string(),
                hash: id.to_string(),
                title: format!("Migrated terminal task {id}"),
                description: String::new(),
                status: "done".to_string(),
                priority: "medium".to_string(),
                category: String::new(),
                component: String::new(),
                scope: "repo".to_string(),
                dir_path: String::new(),
                owner: String::new(),
                r#ref: String::new(),
                parent_task_id: None,
                due: None,
                one_shot: 0,
                tags: vec!["migrated_no_proof".to_string()],
                created_at: 0,
                completed_by: "migration".to_string(),
                lease_generation: 0,
                final_revision: 1,
                proof_digest: String::new(),
                completed_at: 0,
                archive_ref: archive_ref.clone(),
                migrated_no_proof: true,
                decision_binding: None,
                verification_status: None,
                validated_commit_sha: None,
                validation_record_id: None,
                validation_record_digest: None,
                repository_identity: None,
                requirement_rule_id: None,
                requirement_version_id: None,
                proof_revision: 0,
            });
        }
        let _ = now_secs;
        if unique_new.is_empty() {
            return Ok(0);
        }
        self.record_completed_tasks_batch(&unique_new)
    }

    /// Idempotently seed migrated archived (unfinished) task IDs into `archived_ids`,
    /// keeping them strictly distinct from `completed_ids` (#2479).
    pub fn seed_migrated_archived_ids(
        &self,
        archived_ids: &[String],
    ) -> Result<usize, DecapodError> {
        if archived_ids.is_empty() {
            return Ok(0);
        }
        self.mutate_frontier_cas(
            &format!("migrate.archived_ids ({} tasks)", archived_ids.len()),
            |frontier| {
                let mut added = 0usize;
                for id in archived_ids {
                    if !id.trim().is_empty() && frontier.archived_ids.insert(id.clone()) {
                        frontier.archived_task_count += 1;
                        added += 1;
                    }
                }
                Ok(added)
            },
        )
    }

    /// Idempotently seed a live task lease ref (`refs/decapod/leases/<task_id>`) during
    /// pre-`v1` SQLite migration, preserving holder, monotonic `lease_generation`,
    /// `revision`, and `lease_expires_at`.
    pub fn seed_migrated_lease_ref(
        &self,
        task_id: &str,
        agent_id: &str,
        lease_generation: u64,
        revision: u64,
        lease_expires_at: u64,
        now_secs: u64,
    ) -> Result<bool, DecapodError> {
        let lease_ref = task_lease_ref(task_id);
        if self.resolve_ref_fast(&lease_ref)?.is_some() {
            return Ok(false);
        }
        let lease_state = LeaseRefState {
            schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
            task_id: task_id.to_string(),
            agent_id: agent_id.to_string(),
            lease_generation: lease_generation.max(1),
            revision: revision.max(1),
            lease_expires_at: lease_expires_at.max(now_secs.saturating_add(60)),
            acquired_at: now_secs,
            authority: LeaseAuthority::LocalSingleHost,
            resource_locks: Vec::new(),
            plane: AuthorityPlane::ControlPlane,
        };
        let lease_bytes = serde_json::to_vec(&lease_state)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let new_oid = self.create_unattached_commit(
            None,
            &[("lease.json".to_string(), lease_bytes)],
            &format!(
                "migrate.lease {task_id} holder={agent_id} gen={}",
                lease_state.lease_generation
            ),
        )?;
        let _ = self.execute_multi_ref_cas(&[RefCasOp::Update {
            ref_name: lease_ref,
            new_oid,
            expected_old_oid: None,
        }])?;
        Ok(true)
    }

    fn load_all_live_leases(
        &self,
    ) -> Result<BTreeMap<String, (String, LeaseRefState)>, DecapodError> {
        let mut out = BTreeMap::new();
        for (ref_name, oid) in self.list_refs_with_oids(REF_LEASES_PREFIX)? {
            if let Some(bytes) = self.read_blob_pooled(&oid, "lease.json")?
                && let Ok(lease) = serde_json::from_slice::<LeaseRefState>(&bytes)
            {
                out.insert(lease.task_id.clone(), (ref_name, lease));
            }
        }
        Ok(out)
    }

    fn read_lease_ref(
        &self,
        ref_name: &str,
    ) -> Result<Option<(String, LeaseRefState)>, DecapodError> {
        Ok(self
            .read_stored_lease(ref_name)?
            .map(|(oid, stored)| (oid, stored.lease)))
    }

    /// Read the live task and optional checkpoint anchor from one lease snapshot.
    pub(crate) fn task_with_heartbeat_anchor(
        &self,
        task_id: &str,
    ) -> Result<Option<(FrontierTask, Option<u64>)>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let frontier = self.load_frontier_raw()?;
        let Some(mut task) = frontier.tasks.get(task_id).cloned() else {
            return Ok(None);
        };
        let lease_ref = task_lease_ref(task_id);
        let mut anchor = None;
        if let Some((_, stored)) = self.read_stored_lease(&lease_ref)? {
            anchor = stored.heartbeat_anchor;
            let lease = stored.lease;
            task.assigned_to = Some(lease.agent_id);
            task.lease_generation = lease.lease_generation;
            task.lease_expires_at = Some(lease.lease_expires_at);
            task.lease_authority = Some(lease.authority);
            task.resource_locks = lease.resource_locks;
            task.revision = task.revision.max(lease.revision);
            if task.status == "open" {
                task.status = "in_progress".to_string();
            }
        }
        Ok(Some((task, anchor)))
    }

    fn read_stored_lease(
        &self,
        ref_name: &str,
    ) -> Result<Option<(String, StoredLease)>, DecapodError> {
        let Some(oid) = self.resolve_ref_fast(ref_name)? else {
            return Ok(None);
        };
        let Some(bytes) = self.read_blob_pooled(&oid, "lease.json")? else {
            return Ok(None);
        };
        let state: StoredLease = serde_json::from_slice(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt lease ref {ref_name}: {e}"))
        })?;
        if let Some(anchor) = state.heartbeat_anchor
            && (anchor <= state.lease.acquired_at || anchor > state.lease.lease_expires_at)
        {
            return Err(DecapodError::ValidationError(
                "invalid lease heartbeat anchor".into(),
            ));
        }
        Ok(Some((oid, state)))
    }

    fn read_resource_ref(
        &self,
        ref_name: &str,
    ) -> Result<Option<(String, ResourceLockState)>, DecapodError> {
        let Some(oid) = self.resolve_ref_fast(ref_name)? else {
            return Ok(None);
        };
        let Some(bytes) = self.read_blob_pooled(&oid, "resource.json")? else {
            return Ok(None);
        };
        let state: ResourceLockState = serde_json::from_slice(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!("corrupt resource lock ref {ref_name}: {e}"))
        })?;
        Ok(Some((oid, state)))
    }

    /// Build a standalone commit object (not yet attached to a live ref) via `git fast-import`
    /// so multiple commits can be published together in ONE atomic multi-ref CAS transaction.
    fn create_unattached_commit(
        &self,
        parent_oid: Option<&str>,
        files: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<String, DecapodError> {
        let mut oids = self.create_unattached_commits_batch(&[(parent_oid, files, message)])?;
        oids.pop().ok_or_else(|| {
            DecapodError::ValidationError("git fast-import returned no commit oid".into())
        })
    }

    /// Build a standalone unattached commit supporting both file writes and deletions (`D <path>`).
    fn create_unattached_commit_with_deletions(
        &self,
        parent_oid: Option<&str>,
        files: &[(String, Vec<u8>)],
        delete_paths: &[String],
        message: &str,
    ) -> Result<String, DecapodError> {
        if delete_paths.is_empty() {
            return self.create_unattached_commit(parent_oid, files, message);
        }
        if let Some(driver) = &self.cloud {
            return driver.stage_unattached_commit_with_deletions(
                parent_oid,
                files,
                delete_paths,
                Vec::new(),
                message,
            );
        }
        let pid = std::process::id();
        let nanos = now_unix_nanos();
        let seq = STAGING_COMMIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let staging_ref = format!("refs/decapod-staging/cd-{pid}-{seq}-{nanos}");
        let ident = format!(
            "Decapod State <state@decapod.local> {} +0000",
            now_unix_secs()
        );
        let mut stream = Vec::with_capacity(
            message.len()
                + files
                    .iter()
                    .map(|(p, b)| p.len() + b.len() + 64)
                    .sum::<usize>()
                + delete_paths.iter().map(|p| p.len() + 4).sum::<usize>()
                + 256,
        );
        let _ = write!(
            stream,
            "commit {staging_ref}\nmark :1\ncommitter {ident}\ndata {}\n{message}\n",
            message.len()
        );
        if let Some(p) = parent_oid {
            let _ = writeln!(stream, "from {p}");
        }
        for del in delete_paths {
            let clean = del.trim_start_matches('/');
            let _ = writeln!(stream, "D {clean}");
        }
        for (rel, bytes) in files {
            let clean = rel.trim_start_matches('/');
            let _ = write!(stream, "M 100644 inline {clean}\ndata {}\n", bytes.len());
            stream.extend_from_slice(bytes);
            stream.push(b'\n');
        }
        stream.extend_from_slice(b"get-mark :1\ndone\n");

        let out = git_in_dir(
            &self.repo_root,
            &[
                "-c",
                "pack.compression=1",
                "-c",
                "core.compression=1",
                "fast-import",
                "--quiet",
                "--done",
            ],
            &stream,
        )
        .map_err(DecapodError::ValidationError)?;

        let git_dir = self.git_dir_fast();
        let removed_fast = git_dir.as_ref().is_some_and(|gd| {
            let p = gd.join(&staging_ref);
            p.is_file() && fs::remove_file(p).is_ok()
        });
        if !removed_fast {
            let _ = git_in_dir(&self.repo_root, &["update-ref", "-d", &staging_ref], &[]);
        }
        String::from_utf8_lossy(&out)
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                DecapodError::ValidationError("git fast-import returned no commit oid".into())
            })
    }

    /// Build multiple standalone unattached commits in ONE single `git fast-import` process
    /// and clean up loose temporary staging refs without extra subprocess spawns.
    fn create_unattached_commits_batch(
        &self,
        specs: &[UnattachedCommitSpec<'_>],
    ) -> Result<Vec<String>, DecapodError> {
        if specs.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(driver) = &self.cloud {
            let mut oids = Vec::with_capacity(specs.len());
            for (parent_oid, files, message) in specs {
                let oid =
                    driver.stage_unattached_commit(*parent_oid, files, Vec::new(), message)?;
                oids.push(oid);
            }
            return Ok(oids);
        }
        let pid = std::process::id();
        let nanos = now_unix_nanos();
        let ident = format!(
            "Decapod State <state@decapod.local> {} +0000",
            now_unix_secs()
        );
        let est_cap: usize = specs
            .iter()
            .map(|(_, files, msg)| {
                msg.len()
                    + files
                        .iter()
                        .map(|(p, b)| p.len() + b.len() + 64)
                        .sum::<usize>()
                    + 256
            })
            .sum();
        let mut stream = Vec::with_capacity(est_cap);
        let mut staging_refs = Vec::with_capacity(specs.len());

        for (idx, (parent_oid, files, message)) in specs.iter().enumerate() {
            let seq = STAGING_COMMIT_SEQ.fetch_add(1, Ordering::Relaxed);
            let staging_ref = format!("refs/decapod-staging/c-{pid}-{seq}-{nanos}-{idx}");
            let mark = idx + 1;
            let _ = write!(
                stream,
                "commit {staging_ref}\nmark :{mark}\ncommitter {ident}\ndata {}\n{message}\n",
                message.len()
            );
            if let Some(p) = parent_oid {
                let _ = writeln!(stream, "from {p}");
            }
            for (rel, bytes) in *files {
                let clean = rel.trim_start_matches('/');
                let _ = write!(stream, "M 100644 inline {clean}\ndata {}\n", bytes.len());
                stream.extend_from_slice(bytes);
                stream.push(b'\n');
            }
            let _ = writeln!(stream, "get-mark :{mark}");
            staging_refs.push(staging_ref);
        }
        stream.extend_from_slice(b"done\n");

        let out = git_in_dir(
            &self.repo_root,
            &[
                "-c",
                "pack.compression=1",
                "-c",
                "core.compression=1",
                "fast-import",
                "--quiet",
                "--done",
            ],
            &stream,
        )
        .map_err(DecapodError::ValidationError)?;

        let git_dir = self.git_dir_fast();
        for staging_ref in &staging_refs {
            let removed_fast = git_dir.as_ref().is_some_and(|gd| {
                let p = gd.join(staging_ref);
                p.is_file() && fs::remove_file(p).is_ok()
            });
            if !removed_fast {
                let _ = git_in_dir(&self.repo_root, &["update-ref", "-d", staging_ref], &[]);
            }
        }

        let oids: Vec<String> = String::from_utf8_lossy(&out)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if oids.len() != specs.len() {
            return Err(DecapodError::ValidationError(format!(
                "git fast-import returned {} oids for {} commit specs",
                oids.len(),
                specs.len()
            )));
        }
        Ok(oids)
    }

    fn align_op_for_remote_cas(
        &self,
        remote: &str,
        op: &RefCasOp,
    ) -> Result<RefCasOp, DecapodError> {
        let RefCasOp::Update {
            ref_name,
            new_oid,
            expected_old_oid: Some(local_expected),
        } = op
        else {
            return Ok(op.clone());
        };
        // Frontier publication already selected its precondition after a
        // fresh fetch. A missing or rewound tracking ref cannot turn an
        // established local history into a first publication.
        if ref_name == REF_FRONTIER_ACTIVE {
            return Ok(op.clone());
        }
        let Some(suffix) = ref_name.strip_prefix("refs/decapod/") else {
            return Ok(op.clone());
        };
        let tracking_ref = format!("refs/remotes/{remote}/decapod/{suffix}");
        let remote_oid = self.resolve_ref_fast(&tracking_ref)?;
        let adjusted_expected = match remote_oid {
            None => None,
            Some(ref rem_oid)
                if rem_oid != local_expected
                    && is_git_ancestor(&self.repo_root, rem_oid, local_expected) =>
            {
                Some(rem_oid.clone())
            }
            _ => Some(local_expected.clone()),
        };
        Ok(RefCasOp::Update {
            ref_name: ref_name.clone(),
            new_oid: new_oid.clone(),
            expected_old_oid: adjusted_expected,
        })
    }

    fn to_remote_tracking_ops(&self, remote: &str, ops: &[RefCasOp]) -> Vec<RefCasOp> {
        ops.iter()
            .filter_map(|op| match op {
                RefCasOp::Update {
                    ref_name,
                    new_oid,
                    expected_old_oid,
                } => ref_name
                    .strip_prefix("refs/decapod/")
                    .map(|suffix| RefCasOp::Update {
                        ref_name: format!("refs/remotes/{remote}/decapod/{suffix}"),
                        new_oid: new_oid.clone(),
                        expected_old_oid: expected_old_oid.clone(),
                    }),
                RefCasOp::Delete {
                    ref_name,
                    expected_old_oid,
                } => ref_name
                    .strip_prefix("refs/decapod/")
                    .map(|suffix| RefCasOp::Delete {
                        ref_name: format!("refs/remotes/{remote}/decapod/{suffix}"),
                        expected_old_oid: expected_old_oid.clone(),
                    }),
            })
            .collect()
    }

    /// Execute multi-ref CAS atomically against Supabase PostgreSQL (when darkmatter),
    /// Git remote (when configured), OR local bare sidecar.
    ///
    /// When a configured private remote returns access-denied / repo-not-found (e.g. an
    /// external OSS fork contributor without maintainer access to `<org>/<repo>.decapod`),
    /// transparently falls back to `LocalSingleHost` atomic CAS so local work succeeds
    /// without trapping the contributor in `PROVISIONAL_LEASE_UNRECONCILED`.
    fn execute_multi_ref_cas(&self, ops: &[RefCasOp]) -> Result<LeaseAuthority, DecapodError> {
        self.execute_ref_cas_with_mirror(ops, ops)
    }

    fn execute_ref_cas_with_mirror(
        &self,
        remote_ops: &[RefCasOp],
        ops: &[RefCasOp],
    ) -> Result<LeaseAuthority, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.execute_multi_ref_cas(ops);
        }
        let authority = if let Some(ref remote) = self.remote {
            let _remote_guard = acquire_local_remote_lock(&self.repo_root, remote, true)?;
            let remote_ops: Vec<RefCasOp> = remote_ops
                .iter()
                .map(|op| self.align_op_for_remote_cas(remote, op))
                .collect::<Result<Vec<_>, _>>()?;
            match atomic_push_refs_cas(&self.repo_root, remote, &remote_ops) {
                Ok(()) => {
                    // Mirror committed remote refs locally and keep remote-tracking refs aligned
                    // without weakening remote CAS authority.
                    let _ = atomic_update_refs_local(&self.repo_root, ops);
                    let tracking_ops = self.to_remote_tracking_ops(remote, &remote_ops);
                    if !tracking_ops.is_empty() {
                        let _ = atomic_update_refs_local(&self.repo_root, &tracking_ops);
                    }
                    LeaseAuthority::RemoteCasAuthoritative
                }
                Err(e) if is_remote_access_denied_error(&e) => {
                    let _local_cas_lock =
                        acquire_local_sidecar_ref_lock(&self.repo_root, "local-cas")?;
                    atomic_update_refs_local(&self.repo_root, ops).map_err(|le| {
                        DecapodError::ValidationError(format!("CAS_CONFLICT: {le}"))
                    })?;
                    LeaseAuthority::LocalSingleHost
                }
                Err(e) if is_remote_unreachable_error(&e) => {
                    return Err(DecapodError::ValidationError(format!(
                        "REMOTE_UNREACHABLE: {e}"
                    )));
                }
                Err(e) => {
                    return Err(DecapodError::ValidationError(format!("CAS_CONFLICT: {e}")));
                }
            }
        } else {
            let _local_cas_lock = acquire_local_sidecar_ref_lock(&self.repo_root, "local-cas")?;
            atomic_update_refs_local(&self.repo_root, ops)
                .map_err(|e| DecapodError::ValidationError(format!("CAS_CONFLICT: {e}")))?;
            LeaseAuthority::LocalSingleHost
        };
        // `_remote_guard` and `_local_cas_lock` are now dropped before best-effort machine push.
        self.register_current_machine_best_effort();
        Ok(authority)
    }

    /// Perform a bounded fetch-mutate-CAS loop on `refs/decapod/frontier/active`.
    fn mutate_frontier_cas<F, R>(&self, message: &str, mut mutate: F) -> Result<R, DecapodError>
    where
        F: FnMut(&mut ActiveFrontierState) -> Result<R, DecapodError>,
    {
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let initial_root = match self.sync_control_refs_observing_initial_root(true) {
                Ok(root) => root,
                Err(err) if is_remote_access_denied_error(&err.to_string()) => None,
                Err(err) => return Err(err),
            };
            let base_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            let result = mutate(&mut frontier)?;
            let bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_oid = self.create_unattached_commit(
                base_oid.as_deref(),
                &[("frontier/active.json".to_string(), bytes)],
                message,
            )?;
            // The new commit descends from the local root. On an empty remote
            // that parent is not an accepted tip, so require absence atomically.
            let create = initial_root.is_some() && initial_root == base_oid;
            let remote_create = create.then(|| RefCasOp::Update {
                ref_name: REF_FRONTIER_ACTIVE.to_string(),
                new_oid: new_oid.clone(),
                expected_old_oid: None,
            });
            let op = RefCasOp::Update {
                ref_name: REF_FRONTIER_ACTIVE.to_string(),
                new_oid,
                expected_old_oid: base_oid,
            };
            let remote_op = remote_create.as_ref().unwrap_or(&op);
            match self.execute_ref_cas_with_mirror(
                std::slice::from_ref(remote_op),
                std::slice::from_ref(&op),
            ) {
                Ok(_) => {
                    self.record_machine_activity_best_effort();
                    return Ok(result);
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 13 + (attempt as u64) * 17) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded bounded retries updating refs/decapod/frontier/active"
                .to_string(),
        ))
    }

    /// Best-effort atomic deletion of any local offline provisional lease ref for `task_id`
    /// once an authoritative remote CAS operation (`RemoteCasAuthoritative`) has succeeded.
    fn clear_provisional_lease_if_present(&self, task_id: &str) {
        let prov_ref = format!(
            "{REF_PROVISIONAL_LEASES_PREFIX}/{}",
            sanitize_ref_segment(task_id)
        );
        if let Ok(Some(prov_oid)) = resolve_ref_opt(&self.repo_root, &prov_ref) {
            let _ = atomic_update_refs_local(
                &self.repo_root,
                &[RefCasOp::Delete {
                    ref_name: prov_ref,
                    expected_old_oid: prov_oid,
                }],
            );
        }
    }

    /// Reconcile offline `LocalProvisionalOffline` claims against the configured remote
    /// once connectivity returns, promoting winners via remote atomic CAS and reporting
    /// conflicts deterministically when another agent already won remote CAS.
    pub fn reconcile_provisional_leases(
        &self,
        now_secs: u64,
    ) -> Result<ProvisionalReconcileReport, DecapodError> {
        if self.remote.is_none() {
            return Err(DecapodError::ValidationError(
                "cannot reconcile provisional leases without a configured remote".to_string(),
            ));
        }
        self.fetch_control_refs()?;
        let mut report = ProvisionalReconcileReport {
            promoted: Vec::new(),
            conflicts: Vec::new(),
        };
        let provisionals = self.list_refs_with_oids(REF_PROVISIONAL_LEASES_PREFIX)?;
        for (prov_ref, prov_oid) in provisionals {
            let Some((_, prov)) = self.read_lease_ref(&prov_ref)? else {
                continue;
            };
            let ttl = prov.lease_expires_at.saturating_sub(now_secs).max(60);
            match self.claim_task(
                &prov.task_id,
                &prov.agent_id,
                ttl,
                &prov.resource_locks,
                now_secs,
            ) {
                Ok(receipt) if receipt.authority == LeaseAuthority::RemoteCasAuthoritative => {
                    let _ = atomic_update_refs_local(
                        &self.repo_root,
                        &[RefCasOp::Delete {
                            ref_name: prov_ref,
                            expected_old_oid: prov_oid,
                        }],
                    );
                    report.promoted.push(receipt);
                }
                Ok(_) => {
                    report.conflicts.push(ProvisionalConflict {
                        task_id: prov.task_id,
                        provisional_agent: prov.agent_id,
                        authoritative_holder: None,
                        reason: "remote still unreachable during reconciliation".to_string(),
                    });
                }
                Err(err) => {
                    let lease_ref = task_lease_ref(&prov.task_id);
                    let holder = self.read_lease_ref(&lease_ref)?.map(|(_, l)| l.agent_id);
                    let _ = atomic_update_refs_local(
                        &self.repo_root,
                        &[RefCasOp::Delete {
                            ref_name: prov_ref,
                            expected_old_oid: prov_oid,
                        }],
                    );
                    report.conflicts.push(ProvisionalConflict {
                        task_id: prov.task_id,
                        provisional_agent: prov.agent_id,
                        authoritative_holder: holder,
                        reason: err.to_string(),
                    });
                }
            }
        }
        Ok(report)
    }

    fn list_refs_under(&self, prefix: &str) -> Result<Vec<String>, DecapodError> {
        Ok(self
            .list_refs_with_oids(prefix)?
            .into_iter()
            .map(|(r, _)| r)
            .collect())
    }

    fn list_refs_with_oids(&self, prefix: &str) -> Result<Vec<(String, String)>, DecapodError> {
        if let Some(driver) = &self.cloud {
            return driver.list_refs_with_oids(prefix);
        }
        if let Some(git_dir) = self.git_dir_fast() {
            let prefix_trimmed = prefix.trim_end_matches('/');
            let prefix_slash = format!("{prefix_trimmed}/");
            let mut refs: BTreeMap<String, String> = BTreeMap::new();

            if let Ok(packed) = fs::read_to_string(git_dir.join("packed-refs")) {
                for line in packed.lines() {
                    if line.starts_with('#') || line.starts_with('^') {
                        continue;
                    }
                    let mut parts = line.split_whitespace();
                    if let (Some(oid), Some(name)) = (parts.next(), parts.next())
                        && (name == prefix_trimmed || name.starts_with(&prefix_slash))
                        && is_valid_git_oid(oid)
                    {
                        refs.insert(name.to_string(), oid.to_string());
                    }
                }
            }

            let target_path = git_dir.join(prefix_trimmed);
            let mut saw_symref = false;
            if target_path.is_file() {
                if let Ok(raw) = fs::read_to_string(&target_path) {
                    let trimmed = raw.trim();
                    if trimmed.starts_with("ref:") {
                        saw_symref = true;
                    } else if is_valid_git_oid(trimmed) {
                        refs.insert(prefix_trimmed.to_string(), trimmed.to_string());
                    }
                }
            } else if target_path.is_dir() {
                collect_loose_refs_dir(&target_path, prefix_trimmed, &mut refs, &mut saw_symref);
            }

            if !saw_symref {
                return Ok(refs.into_iter().collect());
            }
        }

        let raw = git_in_dir(
            &self.repo_root,
            &["for-each-ref", "--format=%(refname) %(objectname)", prefix],
            &[],
        )
        .unwrap_or_default();
        let mut out = Vec::new();
        for line in String::from_utf8_lossy(&raw).lines() {
            let mut parts = line.split_whitespace();
            if let (Some(r), Some(oid)) = (parts.next(), parts.next()) {
                out.push((r.to_string(), oid.to_string()));
            }
        }
        Ok(out)
    }

    /// Atomically acquire exclusive task lease + all requested shared resource locks in ONE
    /// multi-ref CAS transaction (`refs/decapod/leases/<task>` + `refs/decapod/resources/<hash>`).
    ///
    /// Guarantees exact single-winner semantics across concurrent racing agents and zero
    /// contention between agents claiming disjoint tasks/resources.
    pub(crate) fn decide_claim(
        &self,
        task_id: &str,
        agent_id: &str,
        lease_secs: u64,
        resource_locks: &[String],
        now_secs: u64,
    ) -> Result<ClaimDecision, DecapodError> {
        if agent_id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "claim_task requires non-empty agent_id".to_string(),
            ));
        }
        let (remote_reachable, remote_access_denied) = if self.remote.is_some() {
            match self.sync_control_refs(true) {
                Ok(()) => (true, false),
                Err(err) if is_remote_access_denied_error(&err.to_string()) => (false, true),
                Err(_) => (false, false),
            }
        } else {
            (false, false)
        };

        let (frontier_oid, mut frontier) = self.load_frontier_with_oid()?;
        let Some(task) = frontier.tasks.get(task_id).cloned() else {
            return Err(DecapodError::NotFound(format!(
                "task '{task_id}' not found in active frontier"
            )));
        };
        let had_expiry_continuity = frontier.expired_lease_continuity.contains_key(task_id);

        // Check existing task lease ref (fail-closed if active and held by another agent).
        let lease_ref = task_lease_ref(task_id);
        let existing_lease = self.read_lease_ref(&lease_ref)?;
        let (expected_lease_oid, next_generation, next_revision) = match existing_lease {
            Some((oid, cur)) => {
                if cur.lease_expires_at > now_secs && cur.agent_id != agent_id {
                    let message = format!(
                        "TASK_LEASE_HELD: task '{task_id}' is actively leased by '{}' (gen={}, expires_at={})",
                        cur.agent_id, cur.lease_generation, cur.lease_expires_at
                    );
                    return Ok(ClaimDecision::Held {
                        assigned_to: cur.agent_id,
                        generation: cur.lease_generation,
                        expires_at: cur.lease_expires_at,
                        message,
                    });
                }
                (
                    Some(oid),
                    cur.lease_generation + 1,
                    cur.revision.max(task.revision) + 1,
                )
            }
            None => (None, task.lease_generation + 1, task.revision + 1),
        };

        // Canonical deduplicated resource lock set.
        let mut sorted_resources: Vec<String> = resource_locks
            .iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        sorted_resources.sort();
        sorted_resources.dedup();

        // Check all requested resource locks before building atomic multi-ref CAS ops.
        let mut resource_expectations: Vec<(String, String, Option<String>)> =
            Vec::with_capacity(sorted_resources.len());
        for res_key in &sorted_resources {
            let res_ref = resource_lock_ref(res_key);
            let existing = self.read_resource_ref(&res_ref)?;
            let expected_oid = match existing {
                Some((oid, cur)) => {
                    if cur.lease_expires_at > now_secs
                        && (cur.agent_id != agent_id || cur.task_id != task_id)
                    {
                        return Err(DecapodError::ValidationError(format!(
                            "RESOURCE_LOCK_HELD: resource '{res_key}' is actively locked by '{}' on task '{}' (expires_at={})",
                            cur.agent_id, cur.task_id, cur.lease_expires_at
                        )));
                    }
                    Some(oid)
                }
                None => None,
            };
            resource_expectations.push((res_key.clone(), res_ref, expected_oid));
        }

        let lease_expires_at = now_secs.saturating_add(lease_secs.max(1));
        let intended_authority = if self.is_cloud_memoria() {
            LeaseAuthority::RemoteCasAuthoritative
        } else if self.remote.is_some() {
            if remote_reachable {
                LeaseAuthority::RemoteCasAuthoritative
            } else if remote_access_denied {
                // External OSS fork contributor without access to private maintainer sidecar:
                // cleanly operate in LocalSingleHost mode (never trapped in PROVISIONAL_LEASE_UNRECONCILED).
                LeaseAuthority::LocalSingleHost
            } else {
                LeaseAuthority::LocalProvisionalOffline
            }
        } else {
            LeaseAuthority::LocalSingleHost
        };

        // Explicit offline provisional fallback when a remote is configured but unreachable.
        if intended_authority == LeaseAuthority::LocalProvisionalOffline {
            if !self.allow_offline_provisional {
                return Err(DecapodError::ValidationError(
                    "REMOTE_UNREACHABLE: remote CAS unavailable and offline provisional leases are disabled"
                        .to_string(),
                ));
            }
            let prov_ref = format!(
                "{REF_PROVISIONAL_LEASES_PREFIX}/{}",
                sanitize_ref_segment(task_id)
            );
            let existing_prov = resolve_ref_opt(&self.repo_root, &prov_ref)
                .map_err(DecapodError::ValidationError)?;
            let state = LeaseRefState {
                schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
                task_id: task_id.to_string(),
                agent_id: agent_id.to_string(),
                lease_generation: next_generation,
                revision: next_revision,
                lease_expires_at,
                acquired_at: now_secs,
                authority: LeaseAuthority::LocalProvisionalOffline,
                resource_locks: sorted_resources.clone(),
                plane: AuthorityPlane::ControlPlane,
            };
            let bytes = serde_json::to_vec(&state)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_oid = self.create_unattached_commit(
                existing_prov.as_deref(),
                &[("lease.json".to_string(), bytes)],
                &format!("provisional.claim {task_id} by {agent_id} (offline)"),
            )?;
            atomic_update_refs_local(
                &self.repo_root,
                &[RefCasOp::Update {
                    ref_name: prov_ref.clone(),
                    new_oid,
                    expected_old_oid: existing_prov,
                }],
            )
            .map_err(DecapodError::ValidationError)?;
            return Ok(ClaimDecision::Granted(LeaseReceipt {
                task_id: task_id.to_string(),
                agent_id: agent_id.to_string(),
                lease_generation: next_generation,
                revision: next_revision,
                lease_expires_at,
                authority: LeaseAuthority::LocalProvisionalOffline,
                resource_locks: sorted_resources,
                lease_ref: prov_ref,
            }));
        }

        let lease_state = LeaseRefState {
            schema_version: SIDECAR_SCHEMA_VERSION.to_string(),
            task_id: task_id.to_string(),
            agent_id: agent_id.to_string(),
            lease_generation: next_generation,
            revision: next_revision,
            lease_expires_at,
            acquired_at: now_secs,
            authority: intended_authority,
            resource_locks: sorted_resources.clone(),
            plane: AuthorityPlane::ControlPlane,
        };
        let lease_bytes = serde_json::to_vec(&lease_state)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let lease_files = vec![("lease.json".to_string(), lease_bytes)];
        let lease_msg = format!("lease.claim {task_id} by {agent_id} gen={next_generation}");

        let mut res_specs: Vec<PendingResourceCommit> =
            Vec::with_capacity(resource_expectations.len());
        for (res_key, res_ref, expected_res_oid) in resource_expectations {
            let rstate = ResourceLockState {
                resource_key: res_key.clone(),
                task_id: task_id.to_string(),
                agent_id: agent_id.to_string(),
                lease_generation: next_generation,
                lease_expires_at,
                plane: AuthorityPlane::ControlPlane,
            };
            let rbytes = serde_json::to_vec(&rstate)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            res_specs.push(PendingResourceCommit {
                res_ref,
                expected_oid: expected_res_oid,
                files: vec![("resource.json".to_string(), rbytes)],
                message: format!("resource.lock {res_key} for {task_id} by {agent_id}"),
            });
        }

        // When clearing automatic session-expiry continuity evidence (#2926), update
        // `REF_FRONTIER_ACTIVE` in the EXACT SAME multi-ref CAS transaction as the new
        // lease ref so concurrent claims and post-expiry historical completions serialize
        // atomically without racing or leaving orphaned leases.
        let cleared_frontier_commit: Option<(Vec<(String, Vec<u8>)>, String)> =
            if had_expiry_continuity {
                frontier.expired_lease_continuity.remove(task_id);
                if let Some(t) = frontier.tasks.get_mut(task_id) {
                    t.lease_generation = t.lease_generation.max(next_generation);
                    t.updated_at = now_secs;
                }
                let frontier_bytes = serde_json::to_vec(&frontier)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                Some((
                    vec![("frontier/active.json".to_string(), frontier_bytes)],
                    format!(
                        "lease.claim.clear-expiry {task_id} by {agent_id} gen={next_generation}"
                    ),
                ))
            } else {
                None
            };

        let mut batch_specs: Vec<UnattachedCommitSpec<'_>> = Vec::with_capacity(
            1 + res_specs.len() + usize::from(cleared_frontier_commit.is_some()),
        );
        batch_specs.push((
            expected_lease_oid.as_deref(),
            &lease_files,
            lease_msg.as_str(),
        ));
        for spec in &res_specs {
            batch_specs.push((
                spec.expected_oid.as_deref(),
                spec.files.as_slice(),
                spec.message.as_str(),
            ));
        }
        if let Some((ref frontier_files, ref frontier_msg)) = cleared_frontier_commit {
            batch_specs.push((
                frontier_oid.as_deref(),
                frontier_files.as_slice(),
                frontier_msg.as_str(),
            ));
        }
        let commit_oids = self.create_unattached_commits_batch(&batch_specs)?;

        let mut ops = Vec::with_capacity(batch_specs.len());
        ops.push(RefCasOp::Update {
            ref_name: lease_ref.clone(),
            new_oid: commit_oids[0].clone(),
            expected_old_oid: expected_lease_oid,
        });
        for (idx, spec) in res_specs.into_iter().enumerate() {
            ops.push(RefCasOp::Update {
                ref_name: spec.res_ref,
                new_oid: commit_oids[idx + 1].clone(),
                expected_old_oid: spec.expected_oid,
            });
        }
        if cleared_frontier_commit.is_some() {
            let frontier_new_oid = commit_oids[commit_oids.len() - 1].clone();
            ops.push(RefCasOp::Update {
                ref_name: REF_FRONTIER_ACTIVE.to_string(),
                new_oid: frontier_new_oid,
                expected_old_oid: frontier_oid,
            });
        }

        let authority = if remote_access_denied {
            let _local_cas_lock = acquire_local_sidecar_ref_lock(&self.repo_root, "local-cas")?;
            atomic_update_refs_local(&self.repo_root, &ops)
                .map_err(|e| DecapodError::ValidationError(format!("CAS_CONFLICT: {e}")))?;
            self.register_current_machine_best_effort();
            LeaseAuthority::LocalSingleHost
        } else {
            self.execute_multi_ref_cas(&ops)?
        };
        if authority == LeaseAuthority::RemoteCasAuthoritative {
            self.clear_provisional_lease_if_present(task_id);
        }
        Ok(ClaimDecision::Granted(LeaseReceipt {
            task_id: task_id.to_string(),
            agent_id: agent_id.to_string(),
            lease_generation: next_generation,
            revision: next_revision,
            lease_expires_at,
            authority,
            resource_locks: sorted_resources,
            lease_ref,
        }))
    }
}

// ============================================================================
// Trait Implementations: FrontierTodoStore, KnowledgePlaneStore,
// AuditDatasetLog, PolicyGrantStore
// ============================================================================

/// Carry the same lease observation that caused the refusal. A later read can
/// see a release or takeover and must not be attributed to this decision.
pub(crate) enum ClaimDecision {
    Granted(LeaseReceipt),
    Held {
        assigned_to: String,
        generation: u64,
        expires_at: u64,
        message: String,
    },
}

impl FrontierTodoStore for SidecarStateRepo {
    /// O(|active_tasks| + |active_leases|) live frontier listing — NEVER scans
    /// archived Glacier history!
    fn list_active(&self) -> Result<Vec<FrontierTask>, DecapodError> {
        let (_, tasks) = self.load_active_frontier_snapshot()?;
        Ok(tasks)
    }

    fn get_task(&self, task_id: &str) -> Result<Option<FrontierTask>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        for _ in 0..3 {
            let (frontier_oid, frontier) = self.load_frontier_with_oid()?;
            match self.task_from_frontier_checked(frontier_oid.as_deref(), &frontier, task_id) {
                Ok(found) => return Ok(found),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("WORK_CLAIM_OBSERVATION_CHANGED:") =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(DecapodError::ValidationError(
            "WORK_CLAIM_OBSERVATION_CHANGED: sidecar frontier or lease changed repeatedly during task observation; retry the read"
                .to_string(),
        ))
    }

    fn add_task(&self, mut task: FrontierTask) -> Result<FrontierTask, DecapodError> {
        if task.id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "FrontierTask.id must not be empty".to_string(),
            ));
        }
        if task.title.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "FrontierTask.title must not be empty".to_string(),
            ));
        }
        self.mutate_frontier_cas(&format!("todo.add {}", task.id), |frontier| {
            if frontier.tasks.contains_key(&task.id)
                || frontier.completed_ids.contains(&task.id)
                || frontier.archived_ids.contains(&task.id)
                || self.has_cold_archived_task_exact(&task.id)?
            {
                return Err(DecapodError::ValidationError(format!(
                    "TASK_ALREADY_EXISTS: task '{}' already exists",
                    task.id
                )));
            }
            // Validate declared dependencies do not self-reference.
            if task.depends_on.iter().any(|d| d == &task.id) {
                return Err(DecapodError::ValidationError(format!(
                    "DEPENDENCY_CYCLE: task '{}' cannot depend on itself",
                    task.id
                )));
            }
            for dep in &task.depends_on {
                if let Some(dep_task) = frontier.tasks.get_mut(dep) {
                    if !dep_task.blocks.contains(&task.id) {
                        dep_task.blocks.push(task.id.clone());
                    }
                } else if !frontier.completed_ids.contains(dep)
                    && !frontier.archived_ids.contains(dep)
                {
                    // Recover previously unreferenced closed or archived prerequisite on demand (#2479, #2652).
                    let cold = self.resolve_archived_task_exact(
                        dep,
                        &ArchivedTaskReadScope {
                            expected_repo_name: None,
                            allow_restricted: true,
                            max_unindexed_scan_segments: None,
                        },
                    )?;
                    if let ExactArchivedTaskOutcome::Found { disposition, .. } = cold.outcome {
                        match disposition {
                            ArchivedTaskDisposition::CompletedWithProof
                            | ArchivedTaskDisposition::CompletedClaimedOnly
                            | ArchivedTaskDisposition::MigratedTerminalNoProof => {
                                frontier.completed_ids.insert(dep.clone());
                            }
                            ArchivedTaskDisposition::ArchivedUnfinished => {
                                frontier.archived_ids.insert(dep.clone());
                            }
                            ArchivedTaskDisposition::Unknown => {}
                        }
                    }
                }
            }
            task.revision = task.revision.max(1);
            frontier.tasks.insert(task.id.clone(), task.clone());
            Ok(task.clone())
        })
    }

    fn add_dependency(&self, task_id: &str, depends_on: &str) -> Result<(), DecapodError> {
        if task_id == depends_on {
            return Err(DecapodError::ValidationError(format!(
                "DEPENDENCY_CYCLE: task '{task_id}' cannot depend on itself"
            )));
        }
        self.mutate_frontier_cas(&format!("todo.dep {task_id} -> {depends_on}"), |frontier| {
            if !frontier.tasks.contains_key(task_id) {
                return Err(DecapodError::NotFound(format!(
                    "task '{task_id}' not found in active frontier"
                )));
            }
            if !frontier.tasks.contains_key(depends_on)
                && !frontier.completed_ids.contains(depends_on)
                && !frontier.archived_ids.contains(depends_on)
            {
                let cold = self.resolve_archived_task_exact(
                    depends_on,
                    &ArchivedTaskReadScope {
                        expected_repo_name: None,
                        allow_restricted: true,
                        max_unindexed_scan_segments: None,
                    },
                )?;
                match cold.outcome {
                    ExactArchivedTaskOutcome::Found { disposition, .. } => {
                        // Only promote genuinely completed or migrated prerequisites into
                        // hot `completed_ids`; unfinished archived tasks stay in `archived_ids`!
                        match disposition {
                            ArchivedTaskDisposition::CompletedWithProof
                            | ArchivedTaskDisposition::CompletedClaimedOnly
                            | ArchivedTaskDisposition::MigratedTerminalNoProof => {
                                frontier.completed_ids.insert(depends_on.to_string());
                            }
                            ArchivedTaskDisposition::ArchivedUnfinished => {
                                frontier.archived_ids.insert(depends_on.to_string());
                            }
                            ArchivedTaskDisposition::Unknown => {}
                        }
                    }
                    ExactArchivedTaskOutcome::IncompleteHistory {
                        reason_code,
                        diagnostic,
                        recovery_hint,
                    } => {
                        return Err(DecapodError::ValidationError(format!(
                            "{reason_code}: cannot verify dependency target '{depends_on}': {diagnostic}. {recovery_hint}"
                        )));
                    }
                    ExactArchivedTaskOutcome::AuthoritativeMiss { .. }
                    | ExactArchivedTaskOutcome::UnavailableOrRestricted { .. } => {
                        return Err(DecapodError::NotFound(format!(
                            "dependency target '{depends_on}' not found"
                        )));
                    }
                }
            }
            // DFS cycle detection: check if `depends_on` transitively reaches `task_id`.
            if reaches_dependency(&frontier.tasks, depends_on, task_id) {
                return Err(DecapodError::ValidationError(format!(
                    "DEPENDENCY_CYCLE: adding '{task_id} -> {depends_on}' would introduce a cycle"
                )));
            }
            if let Some(t) = frontier.tasks.get_mut(task_id)
                && !t.depends_on.iter().any(|d| d == depends_on)
            {
                t.depends_on.push(depends_on.to_string());
                t.revision += 1;
                frontier.expired_lease_continuity.remove(task_id);
            }
            if let Some(dep) = frontier.tasks.get_mut(depends_on)
                && !dep.blocks.iter().any(|b| b == task_id)
            {
                dep.blocks.push(task_id.to_string());
            }
            Ok(())
        })
    }

    /// Atomically acquire exclusive task lease + all requested shared resource locks in ONE
    /// multi-ref CAS transaction (`refs/decapod/leases/<task>` + `refs/decapod/resources/<hash>`).
    ///
    /// Guarantees exact single-winner semantics across concurrent racing agents and zero
    /// contention between agents claiming disjoint tasks/resources.
    fn claim_task(
        &self,
        task_id: &str,
        agent_id: &str,
        lease_secs: u64,
        resource_locks: &[String],
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError> {
        match self.decide_claim(task_id, agent_id, lease_secs, resource_locks, now_secs)? {
            ClaimDecision::Granted(receipt) => Ok(receipt),
            ClaimDecision::Held { message, .. } => Err(DecapodError::ValidationError(message)),
        }
    }

    /// Extend an active lease's TTL under strict same-holder + same-generation CAS fencing.
    fn heartbeat_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        lease_secs: u64,
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError> {
        let _ = self.sync_control_refs_for_write()?;
        let lease_ref = task_lease_ref(task_id);
        let Some((cur_oid, mut stored)) = self.read_stored_lease(&lease_ref)? else {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_NOT_FOUND: no active lease for task '{task_id}'"
            )));
        };
        let cur = &mut stored.lease;
        if cur.agent_id != agent_id || cur.lease_generation != expected_generation {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_FENCING_MISMATCH: expected holder='{agent_id}' gen={expected_generation}, found holder='{}' gen={}",
                cur.agent_id, cur.lease_generation
            )));
        }
        if cur.lease_expires_at <= now_secs {
            return Err(DecapodError::ValidationError(format!(
                "LEASE_EXPIRED: lease for task '{task_id}' expired at {}",
                cur.lease_expires_at
            )));
        }

        stored.extend(now_secs.saturating_add(lease_secs.max(1)));
        let lease_bytes = serde_json::to_vec(&stored)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let cur = stored.lease;
        let lease_files = vec![("lease.json".to_string(), lease_bytes)];
        let lease_msg = format!("lease.heartbeat {task_id} gen={expected_generation}");

        let mut res_specs: Vec<PendingResourceCommit> = Vec::new();
        for res_key in &cur.resource_locks {
            let res_ref = resource_lock_ref(res_key);
            if let Some((res_oid, mut rstate)) = self.read_resource_ref(&res_ref)? {
                rstate.lease_expires_at = cur.lease_expires_at;
                let rbytes = serde_json::to_vec(&rstate)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                res_specs.push(PendingResourceCommit {
                    res_ref,
                    expected_oid: Some(res_oid),
                    files: vec![("resource.json".to_string(), rbytes)],
                    message: format!("resource.heartbeat {res_key}"),
                });
            }
        }
        let mut batch_specs: Vec<UnattachedCommitSpec<'_>> =
            Vec::with_capacity(1 + res_specs.len());
        batch_specs.push((Some(cur_oid.as_str()), &lease_files, lease_msg.as_str()));
        for spec in &res_specs {
            batch_specs.push((
                spec.expected_oid.as_deref(),
                spec.files.as_slice(),
                spec.message.as_str(),
            ));
        }
        let commit_oids = self.create_unattached_commits_batch(&batch_specs)?;

        let mut ops = Vec::with_capacity(1 + res_specs.len());
        ops.push(RefCasOp::Update {
            ref_name: lease_ref.clone(),
            new_oid: commit_oids[0].clone(),
            expected_old_oid: Some(cur_oid),
        });
        for (idx, spec) in res_specs.into_iter().enumerate() {
            ops.push(RefCasOp::Update {
                ref_name: spec.res_ref,
                new_oid: commit_oids[idx + 1].clone(),
                expected_old_oid: spec.expected_oid,
            });
        }
        let authority = self.execute_multi_ref_cas(&ops)?;
        Ok(LeaseReceipt {
            task_id: cur.task_id,
            agent_id: cur.agent_id,
            lease_generation: cur.lease_generation,
            revision: cur.revision,
            lease_expires_at: cur.lease_expires_at,
            authority,
            resource_locks: cur.resource_locks,
            lease_ref,
        })
    }

    /// Release an active lease and atomically persist monotonic `lease_generation`
    /// into `refs/decapod/frontier/active` while deleting the task + resource lock refs
    /// in ONE multi-ref CAS transaction so subsequent claims strictly advance generation.
    fn release_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        now_secs: u64,
    ) -> Result<(), DecapodError> {
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write()?;
            let lease_ref = task_lease_ref(task_id);
            let Some((cur_oid, cur)) = self.read_lease_ref(&lease_ref)? else {
                return Err(DecapodError::NotFound(format!(
                    "no active lease found for task '{task_id}'"
                )));
            };
            if cur.agent_id != agent_id || cur.lease_generation != expected_generation {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_FENCING_MISMATCH: release rejected for '{task_id}'"
                )));
            }

            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            let mut ops = Vec::new();
            frontier.expired_lease_continuity.remove(task_id);
            if let Some(task) = frontier.tasks.get_mut(task_id) {
                task.lease_generation = task.lease_generation.max(cur.lease_generation);
                task.assigned_to = None;
                task.lease_expires_at = None;
                task.lease_authority = None;
                task.resource_locks.clear();
                task.revision = task.revision.max(cur.revision) + 1;
                if task.status == "in_progress" {
                    task.status = "open".to_string();
                }
                task.updated_at = now_secs;
                let frontier_bytes = serde_json::to_vec(&frontier)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
                let new_frontier_oid = self.create_unattached_commit(
                    frontier_oid.as_deref(),
                    &[("frontier/active.json".to_string(), frontier_bytes)],
                    &format!("lease.release {task_id} gen={expected_generation}"),
                )?;
                ops.push(RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                });
            }
            ops.push(RefCasOp::Delete {
                ref_name: lease_ref,
                expected_old_oid: cur_oid,
            });
            for res_key in &cur.resource_locks {
                let res_ref = resource_lock_ref(res_key);
                if let Some((res_oid, rstate)) = self.read_resource_ref(&res_ref)?
                    && rstate.task_id == task_id
                    && rstate.agent_id == agent_id
                {
                    ops.push(RefCasOp::Delete {
                        ref_name: res_ref,
                        expected_old_oid: res_oid,
                    });
                }
            }
            match self.execute_multi_ref_cas(&ops) {
                Ok(authority) => {
                    if authority == LeaseAuthority::RemoteCasAuthoritative {
                        self.clear_provisional_lease_if_present(task_id);
                    }
                    return Ok(());
                }
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 13 + (attempt as u64) * 19) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries during atomic lease release".to_string(),
        ))
    }

    /// Atomically complete a task:
    /// 1. Enforces holder identity, monotonic `lease_generation`, exact `revision`,
    ///    non-expired lease, non-provisional authority, non-empty `proof_digest`, and
    ///    100% completed `depends_on` dependencies.
    /// 2. Removes the completed task from hot `refs/decapod/frontier/active`, archives
    ///    an immutable `ControlPlane` Glacier v2 completion receipt to
    ///    `refs/decapod/governance/tasks`, and **deletes** both `refs/decapod/leases/<task>`
    ///    and all held `refs/decapod/resources/<hash>` refs in ONE atomic multi-ref CAS transaction!
    fn complete_task(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        expected_revision: u64,
        proof_digest: &str,
        now_secs: u64,
    ) -> Result<TaskCompletionReceipt, DecapodError> {
        self.complete_task_with_decision_binding(
            task_id,
            agent_id,
            expected_generation,
            expected_revision,
            proof_digest,
            now_secs,
            None,
        )
    }
}

impl SidecarStateRepo {
    /// Complete a leased task atomically while optionally pinning its exact adopted
    /// `TaskDecisionBinding` (e.g., D1 version & digest) onto the immutable archived receipt
    /// (#2811, #2737).
    #[allow(clippy::too_many_arguments)]
    pub fn complete_task_with_decision_binding(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        expected_revision: u64,
        proof_digest: &str,
        now_secs: u64,
        decision_binding: Option<TaskDecisionBinding>,
    ) -> Result<TaskCompletionReceipt, DecapodError> {
        if proof_digest.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "PROOF_REQUIRED: complete_task requires a non-empty verified proof_digest"
                    .to_string(),
            ));
        }

        // Fail closed immediately if an unreconciled offline provisional lease exists
        // for this task (Git sidecar mode only; Supabase Postgres CAS is always authoritative).
        if !self.is_cloud_memoria() {
            let prov_ref = format!(
                "{REF_PROVISIONAL_LEASES_PREFIX}/{}",
                sanitize_ref_segment(task_id)
            );
            if self.resolve_ref_fast(&prov_ref)?.is_some() {
                return Err(DecapodError::ValidationError(format!(
                    "PROVISIONAL_LEASE_UNRECONCILED: task '{task_id}' holds only an offline local_provisional claim; run `decapod state reconcile-leases` to reconcile against remote CAS before completion"
                )));
            }
        }

        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write()?;
            let lease_ref = task_lease_ref(task_id);
            let Some((lease_oid, lease)) = self.read_lease_ref(&lease_ref)? else {
                return Err(DecapodError::ValidationError(format!(
                    "TASK_EXCLUSIVE_CUSTODY_REQUIRED: no active authoritative lease for task '{task_id}'"
                )));
            };
            if lease.authority == LeaseAuthority::LocalProvisionalOffline {
                return Err(DecapodError::ValidationError(format!(
                    "PROVISIONAL_LEASE_UNRECONCILED: task '{task_id}' lease is local_provisional"
                )));
            }
            if lease.agent_id != agent_id || lease.lease_generation != expected_generation {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_FENCING_MISMATCH: expected holder='{agent_id}' gen={expected_generation}, found holder='{}' gen={}",
                    lease.agent_id, lease.lease_generation
                )));
            }
            if lease.lease_expires_at <= now_secs {
                return Err(DecapodError::ValidationError(format!(
                    "LEASE_EXPIRED: lease for '{task_id}' expired at {}",
                    lease.lease_expires_at
                )));
            }

            let frontier_oid = self.resolve_ref_fast(REF_FRONTIER_ACTIVE)?;
            let mut frontier = self.load_frontier_raw()?;
            let Some(task) = frontier.tasks.get(task_id).cloned() else {
                return Err(DecapodError::NotFound(format!(
                    "task '{task_id}' not found in active frontier"
                )));
            };
            let current_rev = task.revision.max(lease.revision);
            if current_rev != expected_revision {
                return Err(DecapodError::ValidationError(format!(
                    "TASK_REVISION_MISMATCH: expected revision={expected_revision}, actual revision={current_rev}"
                )));
            }
            let tasks_oid = self.resolve_governance_ref_oid("tasks")?;
            let receipts =
                self.load_completed_tasks_for_ids_at_oid(tasks_oid.as_deref(), &task.depends_on)?;
            self.check_frontier_dependencies_for_completion(
                &frontier,
                &receipts,
                task_id,
                &task.depends_on,
            )?;

            // Build updated hot frontier (removing completed task and keeping completed_ids
            // bounded to IDs actively referenced by remaining frontier tasks -> O(|active|) invariant!).
            frontier.tasks.remove(task_id);
            frontier.expired_lease_continuity.remove(task_id);
            frontier.archived_ids.remove(task_id);
            if frontier_references_task(&frontier, task_id) {
                frontier.completed_ids.insert(task_id.to_string());
            } else {
                frontier.completed_ids.remove(task_id);
            }
            frontier.archived_task_count += 1;
            frontier.actual_closed_task_count += 1;
            self.prune_unreferenced_cold_completed_ids(&mut frontier, &task.depends_on);
            let frontier_bytes = serde_json::to_vec(&frontier)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let frontier_files = vec![("frontier/active.json".to_string(), frontier_bytes)];
            let frontier_msg =
                format!("todo.done {task_id} by {agent_id} gen={expected_generation}");

            // Build immutable Glacier v2 `ControlPlane` completion receipt + O(1) index entry in the SAME fast-import!
            let final_revision = current_rev + 1;
            let is_claimed =
                proof_digest.trim().is_empty() || proof_digest.trim().starts_with("cli:claimed");
            let provenance = TaskCompletionProvenance {
                verification_status: Some(
                    if is_claimed { "CLAIMED" } else { "VERIFIED" }.to_string(),
                ),
                ..TaskCompletionProvenance::default()
            };
            let prepared_archive = self.prepare_task_archive_spec(
                &task,
                "done",
                agent_id,
                expected_generation,
                final_revision,
                proof_digest,
                &provenance,
                now_secs,
                decision_binding.clone(),
            )?;
            let commit_oids = self.create_unattached_commits_batch(&[
                (frontier_oid.as_deref(), &frontier_files, &frontier_msg),
                (
                    prepared_archive.archive_base.as_deref(),
                    &prepared_archive.files,
                    &prepared_archive.message,
                ),
            ])?;
            let new_frontier_oid = commit_oids[0].clone();
            let new_archive_oid = commit_oids[1].clone();
            let archive_ref = prepared_archive.archive_ref;
            let archive_base = prepared_archive.archive_base;
            let receipt = prepared_archive.receipt;

            // Atomic multi-ref CAS: frontier update + Glacier archive + delete task lease + delete all resource locks!
            let mut ops = vec![
                RefCasOp::Update {
                    ref_name: REF_FRONTIER_ACTIVE.to_string(),
                    new_oid: new_frontier_oid,
                    expected_old_oid: frontier_oid,
                },
                RefCasOp::Update {
                    ref_name: archive_ref,
                    new_oid: new_archive_oid,
                    expected_old_oid: archive_base,
                },
                RefCasOp::Delete {
                    ref_name: lease_ref,
                    expected_old_oid: lease_oid,
                },
            ];
            for res_key in &lease.resource_locks {
                let res_ref = resource_lock_ref(res_key);
                if let Some((res_oid, rstate)) = self.read_resource_ref(&res_ref)?
                    && rstate.task_id == task_id
                    && rstate.agent_id == agent_id
                {
                    ops.push(RefCasOp::Delete {
                        ref_name: res_ref,
                        expected_old_oid: res_oid,
                    });
                }
            }

            match self.execute_multi_ref_cas(&ops) {
                Ok(_) => return Ok(receipt),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 19 + (attempt as u64) * 13) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded retries during atomic task completion".to_string(),
        ))
    }
}

impl KnowledgePlaneStore for SidecarStateRepo {
    fn capture_advisory(&self, input: &AdvisoryKnowledgeInput) -> Result<String, DecapodError> {
        let (record_id, _) = self.capture_advisory_and_sync(input, self.remote.is_some())?;
        Ok(record_id)
    }

    /// Recall advisory knowledge across ALL disjoint writer refs (`refs/decapod/writers/*`)
    /// using ONE scoped daemonless `GitBatchReader` session, SHA-256 verifying every overflow
    /// blob and enforcing `DatagramPlane::AdvisoryMemory`.
    fn query_advisory(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError> {
        let qterms: HashSet<String> = normalize_words(query).into_iter().collect();
        let cap = limit.max(1);
        let entries = self.list_advisory_entries()?;
        let mut hits = Vec::new();
        for mut hit in entries {
            let searchable = format!("{} {} {}", hit.title, hit.body, hit.source);
            let rwords: HashSet<String> = normalize_words(&searchable).into_iter().collect();
            let matched = if qterms.is_empty() {
                1i64
            } else {
                qterms.iter().filter(|t| rwords.contains(*t)).count() as i64
            };
            if !qterms.is_empty() && matched == 0 {
                continue;
            }
            let title_words: HashSet<String> = normalize_words(&hit.title).into_iter().collect();
            let title_bonus = qterms.iter().filter(|t| title_words.contains(*t)).count() as i64 * 3;
            hit.score = matched * 10 + title_bonus;
            hits.push(hit);
        }

        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.recorded_at_secs.cmp(&a.recorded_at_secs))
                .then_with(|| a.record_id.cmp(&b.record_id))
        });
        hits.truncate(cap);
        Ok(hits)
    }

    fn list_writer_refs(&self) -> Result<Vec<String>, DecapodError> {
        self.list_refs_under(REF_WRITERS_PREFIX)
    }
}

impl AuditDatasetLog for SidecarStateRepo {
    fn append_control_record(
        &self,
        record: &GovernanceAuditRecord,
    ) -> Result<String, DecapodError> {
        let stream_slug = sanitize_ref_segment(&record.stream);
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/{stream_slug}");
        let rec_id = RecordId::generate(&format!("gov-{stream_slug}"));
        let full_bytes =
            serde_json::to_vec(record).map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let full_sha = sha256_hex(&full_bytes);

        let mut meta = Metadata::default();
        meta.set(NodeKind::Event);
        meta.set(Sensitivity::Internal);
        let glacier_rec = GlacierV2Record {
            record_id: rec_id,
            legacy_id: None,
            plane: DatagramPlane::ControlPlane,
            metadata_bits: meta.bits(),
            metadata_present: meta.presence(),
            time_unix: record.recorded_at_secs,
            source_id: fnv1a32(&record.actor),
            labels: vec![fnv1a32(&record.stream), fnv1a32(&record.op)],
            payload: truncate_utf8(
                &format!("{}:{}:{}", record.stream, record.op, record.event_id),
                MAX_DATAGRAM_PAYLOAD_BYTES,
            ),
            provenance: format!("decapod:control:{}:{}", record.stream, record.actor),
            bitemporal: Some(GlacierBitemporal {
                valid_from_unix: Some(record.recorded_at_secs),
                valid_until_unix: None,
                recorded_at_unix: record.recorded_at_secs,
                status: GlacierBitemporalStatus::Active,
                superseded_by: None,
            }),
            overflow_sha256: Some(full_sha.clone()),
            overflow_len: full_bytes.len() as u64,
            redacted: false,
        };
        Self::enforce_control_plane_record(&glacier_rec)?;
        let seg_rel = format!(
            "note-data/active/writers/gov-{}/{}.seg",
            stream_slug,
            rec_id.to_hex()
        );
        let aux_rel = format!("note-data/aux/{}/{full_sha}.blob", &full_sha[..2]);
        let index_row = crate::core::memoria_cloud::build_glacier_lookup_row(
            &glacier_rec,
            &format!("gov-{stream_slug}"),
            &seg_rel,
            Some(&record.event_id),
            record.subject_id.as_deref(),
            None,
            None,
            &record.op,
            &record.payload_json,
        )?;
        let seg_bytes = encode_v2_records(&[glacier_rec]);
        let commit_msg = format!("governance.{stream_slug}: {}", record.op);

        if self.is_cloud_memoria() {
            let _ = self.commit_files_to_ref_internal(
                &format!("gov-{stream_slug}"),
                &target_ref,
                &[(seg_rel, seg_bytes), (aux_rel, full_bytes)],
                vec![index_row],
                &commit_msg,
            )?;
        } else {
            let _ref_lock =
                acquire_local_sidecar_ref_lock(&self.repo_root, &format!("gov-{stream_slug}"))?;
            let mut last_err = None;
            for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
                match commit_files_to_writer_ref(
                    &self.repo_root,
                    &target_ref,
                    &[
                        (seg_rel.clone(), seg_bytes.clone()),
                        (aux_rel.clone(), full_bytes.clone()),
                    ],
                    &commit_msg,
                ) {
                    Ok(_) => {
                        last_err = None;
                        break;
                    }
                    Err(err) if attempt + 1 < MAX_FRONTIER_CAS_RETRIES => {
                        last_err = Some(err);
                        let jitter_ms =
                            ((std::process::id() as u64) * 11 + (attempt as u64) * 17) % 25;
                        std::thread::sleep(std::time::Duration::from_millis(5 + jitter_ms));
                    }
                    Err(err) => {
                        last_err = Some(err);
                        break;
                    }
                }
            }
            if let Some(err) = last_err {
                return Err(DecapodError::ValidationError(err));
            }
        }

        if self.remote.is_some() {
            let _ = self.push_ref_best_effort(&target_ref);
        }

        Ok(rec_id.to_hex())
    }

    fn list_control_records(
        &self,
        stream: &str,
        limit: usize,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let stream_slug = sanitize_ref_segment(stream);
        let target_ref = format!("{REF_GOVERNANCE_PREFIX}/{stream_slug}");
        let Some(commit_oid) = self.resolve_ref_fast(&target_ref)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for seg_path in self
            .list_tree_paths(&commit_oid, "note-data/active/writers")?
            .into_iter()
            .filter(|p| p.ends_with(".seg"))
        {
            if let Some(seg_bytes) = self.read_blob_pooled(&commit_oid, &seg_path)? {
                for rec in decode_v2_records(&seg_bytes).map_err(DecapodError::ValidationError)? {
                    if rec.plane != DatagramPlane::ControlPlane {
                        continue;
                    }
                    if let Some(ref sha) = rec.overflow_sha256 {
                        let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
                        if let Some(blob) = self.read_blob_pooled(&commit_oid, &aux_rel)?
                            && let Ok(parsed) =
                                serde_json::from_slice::<GovernanceAuditRecord>(&blob)
                        {
                            out.push(parsed);
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            b.recorded_at_secs
                .cmp(&a.recorded_at_secs)
                .then_with(|| a.event_id.cmp(&b.event_id))
        });
        out.truncate(limit.max(1));
        Ok(out)
    }
}

impl SidecarStateRepo {
    fn load_policy_grant_blobs(
        &self,
        oid: Option<&str>,
    ) -> Result<(Vec<PolicyApprovalRecord>, Vec<PolicyTransitionReceiptState>), DecapodError> {
        let Some(oid) = oid else {
            return Ok((Vec::new(), Vec::new()));
        };
        let approvals = match self.read_blob_pooled(oid, "policy/approvals.json")? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                DecapodError::ValidationError(format!("corrupt policy/approvals.json: {e}"))
            })?,
            None => Vec::new(),
        };
        let receipts = match self.read_blob_pooled(oid, "policy/consumed_receipts.json")? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                DecapodError::ValidationError(format!("corrupt policy/consumed_receipts.json: {e}"))
            })?,
            None => Vec::new(),
        };
        Ok((approvals, receipts))
    }

    fn mutate_policy_grants_cas<F, R>(
        &self,
        message: &str,
        mut mutate: F,
    ) -> Result<R, DecapodError>
    where
        F: FnMut(
            &mut Vec<PolicyApprovalRecord>,
            &mut Vec<PolicyTransitionReceiptState>,
        ) -> Result<R, DecapodError>,
    {
        for attempt in 0..MAX_FRONTIER_CAS_RETRIES {
            let _ = self.sync_control_refs_for_write();
            let base_oid = self.resolve_ref_fast(REF_POLICY_GRANTS)?;
            let (mut approvals, mut receipts) =
                self.load_policy_grant_blobs(base_oid.as_deref())?;
            let result = mutate(&mut approvals, &mut receipts)?;
            let approvals_bytes = serde_json::to_vec_pretty(&approvals)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let receipts_bytes = serde_json::to_vec_pretty(&receipts)
                .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
            let new_oid = self.create_unattached_commit(
                base_oid.as_deref(),
                &[
                    ("policy/approvals.json".to_string(), approvals_bytes),
                    ("policy/consumed_receipts.json".to_string(), receipts_bytes),
                ],
                message,
            )?;
            match self.execute_multi_ref_cas(&[RefCasOp::Update {
                ref_name: REF_POLICY_GRANTS.to_string(),
                new_oid,
                expected_old_oid: base_oid,
            }]) {
                Ok(_) => return Ok(result),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:")
                        && attempt + 1 < MAX_FRONTIER_CAS_RETRIES =>
                {
                    let jitter_ms = ((std::process::id() as u64) * 13 + (attempt as u64) * 17) % 25;
                    std::thread::sleep(std::time::Duration::from_millis(10 + jitter_ms));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(
            "CAS_CONFLICT: exceeded bounded retries updating refs/decapod/policy/grants"
                .to_string(),
        ))
    }
}

impl PolicyGrantStore for SidecarStateRepo {
    fn record_approval(&self, approval: &PolicyApprovalRecord) -> Result<(), DecapodError> {
        self.mutate_policy_grants_cas(
            &format!("policy.approval {}", approval.approval_id),
            |approvals, _| {
                approvals.retain(|a| a.approval_id != approval.approval_id);
                approvals.push(approval.clone());
                Ok(())
            },
        )
    }

    fn revoke_approval(&self, approval_id: &str) -> Result<bool, DecapodError> {
        let now_s = now_unix_secs();
        let now_str = format!("{now_s}Z");
        let removed = self.mutate_policy_grants_cas(
            &format!("policy.revoke {approval_id}"),
            |approvals, receipts| {
                let before = approvals.len();
                approvals.retain(|a| a.approval_id != approval_id);
                let removed = approvals.len() < before;
                for r in receipts.iter_mut() {
                    if r.approval_id == approval_id && r.revoked_at.is_none() {
                        r.revoked_at = Some(now_str.clone());
                    }
                }
                Ok(removed)
            },
        )?;
        if removed {
            let _ = self.append_control_record(&GovernanceAuditRecord {
                stream: "assurance".to_string(),
                event_id: crate::core::ulid::new_ulid(),
                actor: "policy".to_string(),
                op: "policy.approval.revoked".to_string(),
                subject_id: Some(approval_id.to_string()),
                recorded_at_secs: now_s,
                payload_json: serde_json::json!({
                    "event_type": "policy.approval.revoked",
                    "approval_id": approval_id,
                    "revoked_at": now_str,
                })
                .to_string(),
                metadata: BTreeMap::new(),
            });
        }
        Ok(removed)
    }

    fn list_approvals(&self) -> Result<Vec<PolicyApprovalRecord>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let oid = self.resolve_ref_fast(REF_POLICY_GRANTS)?;
        let (approvals, _) = self.load_policy_grant_blobs(oid.as_deref())?;
        Ok(approvals)
    }

    fn consume_transition_receipt_cas(
        &self,
        receipt: &PolicyTransitionReceiptState,
        approval: Option<&PolicyApprovalRecord>,
    ) -> Result<(), DecapodError> {
        let digest = receipt.receipt_digest.trim();
        if digest.is_empty() {
            return Err(DecapodError::ValidationError(
                "POLICY_RECEIPT_DIGEST_EMPTY: receipt_digest is required".to_string(),
            ));
        }
        let newly_recorded = self.mutate_policy_grants_cas(
            &format!("policy.transition.consume {}", receipt.transition_id),
            |approvals, receipts| {
                if let Some(existing) = receipts.iter().find(|r| r.receipt_digest == digest) {
                    let still_active = approvals.iter().any(|a| a.approval_id == existing.approval_id);
                    if existing.revoked_at.is_some() || (!existing.single_use && !still_active) {
                        return Err(DecapodError::ValidationError(format!(
                            "POLICY_APPROVAL_RECEIPT_REVOKED: decision receipt '{digest}' was previously revoked and cannot be replayed"
                        )));
                    }
                    if existing.single_use || receipt.single_use {
                        return Err(DecapodError::ValidationError(format!(
                            "POLICY_RECEIPT_ALREADY_CONSUMED: single-use transition receipt '{digest}' was already consumed"
                        )));
                    }
                    return Ok(false);
                }
                receipts.push(receipt.clone());
                if let Some(apr) = approval {
                    approvals.retain(|a| a.approval_id != apr.approval_id);
                    approvals.push(apr.clone());
                }
                Ok(true)
            },
        )?;
        if newly_recorded {
            let _ = self.append_control_record(&GovernanceAuditRecord {
                stream: "assurance".to_string(),
                event_id: crate::core::ulid::new_ulid(),
                actor: "policy".to_string(),
                op: "policy.transition.receipt_consumed".to_string(),
                subject_id: Some(receipt.transition_id.to_ascii_lowercase()),
                recorded_at_secs: now_unix_secs(),
                payload_json: receipt.receipt_json.clone(),
                metadata: BTreeMap::from([
                    ("receipt_digest".to_string(), receipt.receipt_digest.clone()),
                    ("approval_id".to_string(), receipt.approval_id.clone()),
                    ("single_use".to_string(), receipt.single_use.to_string()),
                ]),
            });
        }
        Ok(())
    }

    fn list_consumed_transition_receipts(
        &self,
        transition_id: &str,
    ) -> Result<Vec<PolicyTransitionReceiptState>, DecapodError> {
        if self.remote.is_some() {
            let _ = self.fetch_control_refs_for_read();
        }
        let oid = self.resolve_ref_fast(REF_POLICY_GRANTS)?;
        let (_, receipts) = self.load_policy_grant_blobs(oid.as_deref())?;
        let norm = transition_id.trim().to_ascii_lowercase();
        Ok(receipts
            .into_iter()
            .filter(|r| norm.is_empty() || r.transition_id.eq_ignore_ascii_case(&norm))
            .collect())
    }
}

// ============================================================================
// Pure Helper Functions
// ============================================================================

fn decode_advisory_hit(
    repo: &SidecarStateRepo,
    wref: &str,
    commit_oid: &str,
    writer_id: &str,
    rec: &GlacierV2Record,
) -> Result<AdvisoryKnowledgeHit, DecapodError> {
    let mut entry_id: Option<String> = None;
    let mut title = String::new();
    let mut body = rec.payload.clone();
    let mut source = rec.provenance.clone();
    let mut scope = "root".to_string();
    let mut merge_key: Option<String> = None;
    let mut supersedes_id: Option<String> = None;
    let mut status = "active".to_string();
    let mut ttl_policy = "persistent".to_string();
    let mut expires_ts: Option<String> = None;
    let mut claim_id: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();

    if let Some(ref sha) = rec.overflow_sha256 {
        let aux_rel = format!("note-data/aux/{}/{sha}.blob", &sha[..2]);
        if let Some(blob) = repo.read_blob_pooled(commit_oid, &aux_rel)? {
            let actual = sha256_hex(&blob);
            if actual != *sha {
                return Err(DecapodError::ValidationError(format!(
                    "OVERFLOW_CORRUPTION: sha256 mismatch for {aux_rel} at {wref}: expected {sha}, got {actual}"
                )));
            }
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&blob) {
                entry_id = v["id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                title = v["title"].as_str().unwrap_or("").to_string();
                body = v["body"].as_str().unwrap_or(&rec.payload).to_string();
                source = v["source"].as_str().unwrap_or(&rec.provenance).to_string();
                if let Some(s) = v["scope"].as_str().filter(|s| !s.trim().is_empty()) {
                    scope = s.to_string();
                }
                merge_key = v["merge_key"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                supersedes_id = v["supersedes_id"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                if let Some(st) = v["status"].as_str().filter(|s| !s.trim().is_empty()) {
                    status = st.to_string();
                }
                if let Some(tp) = v["ttl_policy"].as_str().filter(|s| !s.trim().is_empty()) {
                    ttl_policy = tp.to_string();
                }
                expires_ts = v["expires_ts"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                claim_id = v["claim_id"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                if let Some(arr) = v["tags"].as_array() {
                    tags = arr
                        .iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect();
                }
            }
        }
    }

    Ok(AdvisoryKnowledgeHit {
        record_id: rec.record_id.to_hex(),
        entry_id,
        writer_id: writer_id.to_string(),
        source_ref: wref.to_string(),
        plane: AuthorityPlane::AdvisoryMemory,
        title,
        body,
        source,
        scope,
        merge_key,
        supersedes_id,
        status,
        ttl_policy,
        expires_ts,
        claim_id,
        tags,
        recorded_at_secs: rec.time_unix,
        score: 0,
    })
}

pub fn sanitize_ref_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches(['_', '.']).to_string();
    if trimmed.is_empty() {
        "anon".to_string()
    } else {
        trimmed
    }
}

pub fn task_lease_ref(task_id: &str) -> String {
    format!("{REF_LEASES_PREFIX}/{}", sanitize_ref_segment(task_id))
}

pub fn resource_lock_ref(resource_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(resource_key.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("{REF_RESOURCES_PREFIX}/{}", &digest[..32])
}

fn reaches_dependency(tasks: &BTreeMap<String, FrontierTask>, start: &str, target: &str) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(cur) = stack.pop() {
        if cur == target {
            return true;
        }
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(t) = tasks.get(&cur) {
            for dep in &t.depends_on {
                stack.push(dep.clone());
            }
        }
    }
    false
}

fn read_remote_url_fast(repo_root: &Path, remote: &str) -> Option<String> {
    let config_path = if repo_root.join(".git").join("config").is_file() {
        repo_root.join(".git").join("config")
    } else if repo_root.join("config").is_file() {
        repo_root.join("config")
    } else {
        return git_in_dir(repo_root, &["remote", "get-url", remote], &[])
            .ok()
            .map(|b| String::from_utf8_lossy(&b).trim().to_string())
            .filter(|s| !s.is_empty());
    };
    let text = fs::read_to_string(&config_path).ok()?;
    let target_header = format!("[remote \"{remote}\"]");
    let mut in_section = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_section = line == target_header;
            continue;
        }
        if in_section
            && let Some(rest) = line.strip_prefix("url")
            && let Some((_, val)) = rest.split_once('=')
        {
            let trimmed = val.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn is_network_remote_url(url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("ssh://")
        || url.starts_with("git@")
}

fn detect_origin_remote(repo_root: &Path) -> Option<String> {
    if read_remote_url_fast(repo_root, "origin").is_some() {
        Some("origin".to_string())
    } else {
        None
    }
}

/// Acquire a short daemonless kernel `flock` on a local sidecar repository ref stream so
/// concurrent isolated worktrees sharing `<repo>.decapod` serialize cleanly without
/// `cannot lock ref` races on shared governance/CAS refs. Released automatically on Drop.
fn acquire_local_sidecar_ref_lock(
    repo_root: &Path,
    lock_key: &str,
) -> Result<fs::File, DecapodError> {
    let slug = sanitize_ref_segment(lock_key);
    let lock_path = repo_root.join(format!(".decapod-ref-{slug}.lock"));
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(DecapodError::IoError)?;
    file.lock_exclusive().map_err(DecapodError::IoError)?;
    Ok(file)
}

/// Acquire a kernel-managed `flock` on local filesystem bare remotes around `git push`
/// (`exclusive = true`) and `git fetch` (`exclusive = false`) so uncoordinated local
/// `git receive-pack` processes cannot race on `objects/incoming-*` migration or packfile
/// visibility on APFS/POSIX. Returns `Ok(None)` immediately for network remotes
/// (`https://`, `http://`, `ssh://`, `git@`) where the hosting server coordinates ingestion,
/// or when a local remote directory is missing/unreachable (letting Git report offline error).
fn acquire_local_remote_lock(
    repo_root: &Path,
    remote: &str,
    exclusive: bool,
) -> Result<Option<fs::File>, DecapodError> {
    let Some(url) = read_remote_url_fast(repo_root, remote) else {
        return Ok(None);
    };
    if url.is_empty()
        || url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("ssh://")
        || url.starts_with("git@")
    {
        return Ok(None);
    }
    let raw_path = url.strip_prefix("file://").unwrap_or(&url);
    let remote_dir = PathBuf::from(raw_path);
    if !remote_dir.is_dir() {
        return Ok(None);
    }
    let lock_path = remote_dir.join(".decapod-receive.lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(DecapodError::IoError)?;
    if exclusive {
        file.lock_exclusive().map_err(DecapodError::IoError)?;
    } else {
        file.lock_shared().map_err(DecapodError::IoError)?;
    }
    Ok(Some(file))
}

fn is_durable_monotonic_ref(ref_name: &str) -> bool {
    ref_name.starts_with("refs/decapod/meta/")
        || ref_name.starts_with("refs/decapod/frontier/")
        || ref_name.starts_with("refs/decapod/policy/")
        || ref_name.starts_with("refs/decapod/governance/")
        || ref_name.starts_with("refs/decapod/presence/")
        || ref_name.starts_with("refs/decapod/machines/")
        || ref_name.starts_with("refs/decapod/taints/")
}

fn is_ephemeral_lock_ref(ref_name: &str) -> bool {
    ref_name.starts_with("refs/decapod/leases/") || ref_name.starts_with("refs/decapod/resources/")
}

fn is_git_ancestor(repo_root: &Path, ancestor_oid: &str, descendant_oid: &str) -> bool {
    if ancestor_oid == descendant_oid {
        return true;
    }
    git_in_dir(
        repo_root,
        &["merge-base", "--is-ancestor", ancestor_oid, descendant_oid],
        &[],
    )
    .is_ok()
}

fn is_root_commit(repo_root: &Path, oid: &str) -> bool {
    git_in_dir(repo_root, &["rev-list", "--parents", "-n", "1", oid], &[])
        .ok()
        .map(|out| String::from_utf8_lossy(&out).split_whitespace().count() == 1)
        .unwrap_or(false)
}

/// Classify Git remote errors indicating the caller lacks access to a private sidecar remote
/// (e.g. an external OSS fork contributor without maintainer access to `<org>/<repo>.decapod`).
pub(crate) fn is_remote_access_denied_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("returned error: 403")
        || lower.contains("http 403")
        || lower.contains("403 forbidden")
        || lower.contains(" 403")
        || lower.contains("permission denied")
        || lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("terminal prompts disabled")
        || lower.contains("repository not found")
}

pub(crate) fn is_remote_unreachable_error(err: &str) -> bool {
    if is_remote_access_denied_error(err) {
        return true;
    }
    let lower = err.to_ascii_lowercase();
    lower.contains("does not appear to be a git repository")
        || lower.contains("could not read from remote repository")
        || lower.contains("unable to access")
        || lower.contains("failed to connect")
        || lower.contains("could not resolve host")
        || lower.contains("connection refused")
}

fn fnv1a32(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in s.as_bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_unix_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn collect_dir_files(
    root: &Path,
    cur: &Path,
    prefix: &str,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), DecapodError> {
    for entry in fs::read_dir(cur).map_err(DecapodError::IoError)? {
        let p = entry.map_err(DecapodError::IoError)?.path();
        if p.is_dir() {
            collect_dir_files(root, &p, prefix, out)?;
        } else if p.file_name().and_then(|n| n.to_str()) != Some("archive.lock") {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let full = format!("{prefix}/{rel}");
            let bytes = fs::read(&p).map_err(DecapodError::IoError)?;
            out.push((full, bytes));
        }
    }
    Ok(())
}

fn is_valid_git_oid(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn collect_loose_refs_dir(
    dir: &Path,
    ref_prefix: &str,
    out: &mut BTreeMap<String, String>,
    saw_symref: &mut bool,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.ends_with(".lock") {
            continue;
        }
        let full_ref = format!("{ref_prefix}/{name}");
        if path.is_dir() {
            collect_loose_refs_dir(&path, &full_ref, out, saw_symref);
        } else if let Ok(raw) = fs::read_to_string(&path) {
            let trimmed = raw.trim();
            if trimmed.starts_with("ref:") {
                *saw_symref = true;
            } else if is_valid_git_oid(trimmed) {
                out.insert(full_ref, trimmed.to_string());
            }
        }
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total = total.saturating_add(dir_size_bytes(&p));
        } else if let Ok(meta) = p.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Deterministic 2-level hex-sharded path for O(1) exact archived task lookup (#2811).
pub fn task_archive_index_path(task_id: &str) -> String {
    let h = sha256_hex(task_id.as_bytes());
    format!("note-data/index/tasks/{}/{}/{h}.json", &h[..2], &h[2..4])
}

fn frontier_references_task(frontier: &ActiveFrontierState, task_id: &str) -> bool {
    frontier
        .tasks
        .values()
        .any(|t| t.depends_on.iter().any(|d| d == task_id))
}

fn is_restricted_task_receipt(receipt: &TaskCompletionReceipt) -> bool {
    receipt.tags.iter().any(|tag| {
        matches!(
            tag.trim().to_ascii_lowercase().as_str(),
            "private" | "restricted" | "local-only"
        )
    })
}

pub fn classify_archived_task_disposition(
    receipt: &TaskCompletionReceipt,
) -> ArchivedTaskDisposition {
    if receipt.migrated_no_proof {
        return ArchivedTaskDisposition::MigratedTerminalNoProof;
    }
    if receipt.is_archived() {
        return ArchivedTaskDisposition::ArchivedUnfinished;
    }
    match receipt.status.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" => {
            if receipt.is_claimed_only() {
                ArchivedTaskDisposition::CompletedClaimedOnly
            } else {
                ArchivedTaskDisposition::CompletedWithProof
            }
        }
        _ => ArchivedTaskDisposition::Unknown,
    }
}

fn build_task_archive_index_entry(
    receipt: &TaskCompletionReceipt,
    receipt_sha256: &str,
    record_id_hex: &str,
) -> TaskArchiveIndexEntry {
    TaskArchiveIndexEntry {
        schema_version: TASK_ARCHIVE_INDEX_SCHEMA_VERSION.to_string(),
        task_id: receipt.task_id.clone(),
        status: receipt.status.clone(),
        completed_at: receipt.completed_at,
        final_revision: receipt.final_revision,
        proof_digest: receipt.proof_digest.clone(),
        receipt_sha256: receipt_sha256.to_string(),
        record_id_hex: record_id_hex.to_string(),
        migrated_no_proof: receipt.migrated_no_proof,
        restricted: is_restricted_task_receipt(receipt),
        decision_binding: receipt.decision_binding.clone(),
    }
}

fn parse_glacier_task_payload_id(payload: &str) -> Option<String> {
    // Format written by prepare_task_archive_spec / record_completed_tasks_batch:
    // "{status}:{task_id}:gen={lease_generation}:proof={proof_digest}"
    let (_, rest) = payload.split_once(':')?;
    let (task_id, _) = rest.split_once(":gen=")?;
    let trimmed = task_id.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Decode all `GlacierV2Record` entries from a sealed `MMBA0002` binary archive blob.
fn decode_mmba_v2_records(mba_bytes: &[u8]) -> Result<Vec<GlacierV2Record>, DecapodError> {
    use std::io::Read as _;
    if mba_bytes.len() < 20 || &mba_bytes[0..8] != b"MMBA0002" {
        return Err(DecapodError::ValidationError(
            "invalid MMBA0002 Glacier archive header".to_string(),
        ));
    }
    let block_count = u32::from_le_bytes(mba_bytes[16..20].try_into().unwrap_or([0; 4])) as usize;
    if block_count > 4096 {
        return Err(DecapodError::ValidationError(format!(
            "MMBA0002 archive block_count {block_count} exceeds safety cap"
        )));
    }
    let header_end = 20usize
        .checked_add(block_count.saturating_mul(12))
        .ok_or_else(|| DecapodError::ValidationError("MMBA0002 header overflow".to_string()))?;
    if header_end > mba_bytes.len() {
        return Err(DecapodError::ValidationError(
            "truncated MMBA0002 block directory".to_string(),
        ));
    }
    let mut out = Vec::new();
    for b in 0..block_count {
        let row_off = 20 + b * 12;
        let off = u32::from_le_bytes(mba_bytes[row_off..row_off + 4].try_into().unwrap()) as usize;
        let comp_len =
            u32::from_le_bytes(mba_bytes[row_off + 4..row_off + 8].try_into().unwrap()) as usize;
        let end = off
            .checked_add(comp_len)
            .ok_or_else(|| DecapodError::ValidationError("MMBA0002 block overflow".to_string()))?;
        if off < header_end || end > mba_bytes.len() {
            return Err(DecapodError::ValidationError(
                "corrupt MMBA0002 block bounds".to_string(),
            ));
        }
        let mut decoder = flate2::read::GzDecoder::new(&mba_bytes[off..end]);
        let mut raw = Vec::new();
        // Bound single-block decompression at 32 MiB to prevent zip-bomb OOM.
        decoder
            .by_ref()
            .take((32 * 1024 * 1024) + 1)
            .read_to_end(&mut raw)
            .map_err(|e| {
                DecapodError::ValidationError(format!("corrupt MMBA0002 gzip block: {e}"))
            })?;
        if raw.len() > 32 * 1024 * 1024 {
            return Err(DecapodError::ValidationError(
                "MMBA0002 block exceeded decompressed safety budget".to_string(),
            ));
        }
        let recs = decode_v2_records(&raw).map_err(DecapodError::ValidationError)?;
        out.extend(recs);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../../../tests/unit/core/sidecar_state_tests.rs"]
mod tests;
