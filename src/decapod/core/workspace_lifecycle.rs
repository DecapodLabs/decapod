//! Durable ownership for interrupted workspace creation and container handoffs.
//! A task-looking name is never ownership: the canonical event store binds an
//! invocation to an exact directory identity before Git or a runtime sees it.
use crate::core::db::OptionalExtension;
use crate::core::error::DecapodError;
use crate::core::{db, events, fs_permissions, time};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Receipt {
    event_type: String,
    event_id: String,
    ts: String,
    invocation: String,
    path: PathBuf,
    staging: PathBuf,
    device: u64,
    inode: u64,
    created_nanos: Option<u128>,
    container_expected: bool,
    #[serde(default)]
    container_runtime: Option<String>,
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    producer_lease: bool,
}

const LIFECYCLE_CUSTODY_KIND: &str = "lifecycle_receipt";

#[derive(Debug)]
pub struct OwnedWorkspace {
    root: PathBuf,
    cloud_mode: bool,
    state_mode: bool,
    receipt: Receipt,
    _lease: WorkspaceLease,
    _directory: File,
}
impl OwnedWorkspace {
    pub fn invocation(&self) -> &str {
        &self.receipt.invocation
    }
    pub fn container_expected(&self) -> bool {
        self.receipt.container_expected
    }
    pub fn producer_lease(&self) -> bool {
        self.receipt.producer_lease
    }
    pub fn remove_empty(self) -> Result<(), DecapodError> {
        self.verify()?;
        fs::remove_dir(self.path()).map_err(DecapodError::IoError)?;
        self.prune_state_custody();
        Ok(())
    }
    pub fn is_ready(&self) -> bool {
        self.receipt.ready
    }
    pub fn mark_ready(&mut self) -> Result<(), DecapodError> {
        self.verify()?;
        self.receipt.ready = true;
        self.persist()
    }
    pub fn path(&self) -> &Path {
        &self.receipt.path
    }
    pub fn device(&self) -> u64 {
        self.receipt.device
    }
    pub fn inode(&self) -> u64 {
        self.receipt.inode
    }
    pub fn created_nanos(&self) -> Option<u128> {
        self.receipt.created_nanos
    }
    pub fn xattr_nonce(&self) -> Option<String> {
        generation_nonce(&self.receipt.path, None)
    }
    pub fn directory_identity(&self) -> DirectoryIdentity {
        DirectoryIdentity {
            device: self.receipt.device,
            inode: self.receipt.inode,
            created_nanos: self.receipt.created_nanos,
            xattr_nonce: self.xattr_nonce(),
        }
    }
    /// Bind the backend before any container handoff. Docker and Podman have
    /// independent stores even when both executables are installed.
    pub fn require_container(&mut self, runtime: &str) -> Result<(), DecapodError> {
        self.verify()?;
        if !matches!(runtime, "docker" | "podman") {
            return Err(failure("unsupported container runtime provenance"));
        }
        if self
            .receipt
            .container_runtime
            .as_deref()
            .is_some_and(|recorded| recorded != runtime)
        {
            return Err(failure(
                "container runtime changed for an existing invocation; preserve its resources and recover with the recorded backend",
            ));
        }
        if !self.receipt.container_expected || self.receipt.container_runtime.is_none() {
            self.receipt.container_expected = true;
            self.receipt.container_runtime = Some(runtime.to_string());
            self.persist()?;
        }
        Ok(())
    }
    /// Never rediscover or switch backends during recovery. Missing executables
    /// and unavailable engines remain errors from the recorded backend.
    pub fn container_runtime(&self) -> Result<&str, DecapodError> {
        match self.receipt.container_runtime.as_deref() {
            Some(runtime @ ("docker" | "podman")) => Ok(runtime),
            _ => Err(failure(
                "container runtime provenance unavailable; workspace preserved without attempting cleanup in another engine",
            )),
        }
    }
    pub fn verify(&self) -> Result<(), DecapodError> {
        // Keeping the original directory open prevents inode reuse for this
        // invocation even on filesystems without persistent birth identity.
        if identity(&self.receipt.path)
            .is_ok_and(|(dev, ino, _)| dev == self.receipt.device && ino == self.receipt.inode)
        {
            Ok(())
        } else {
            Err(failure("directory identity changed; preserving workspace"))
        }
    }
    pub fn remove(self) -> Result<(), DecapodError> {
        if !self.path().exists() {
            self.prune_state_custody();
            return Ok(());
        }
        self.verify()?;
        fs::remove_dir_all(self.path()).map_err(DecapodError::IoError)?;
        self.prune_state_custody();
        Ok(())
    }
    fn prune_state_custody(&self) {
        if !self.state_mode {
            return;
        }
        let store_root = self.root.join(".decapod/data");
        let db_path = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        if let Ok(Some(ws)) =
            crate::core::witness_store::HostWitnessStore::open_isolated_if_exists(&db_path)
        {
            let _ = ws.remove_workspace_custody(LIFECYCLE_CUSTODY_KIND, &self.receipt.event_type);
        }
    }
    fn persist(&mut self) -> Result<(), DecapodError> {
        self.receipt.event_id = crate::core::ulid::new_ulid();
        self.receipt.ts = time::now_epoch_z();
        if self.cloud_mode
            || is_cloud_workspace_root(&self.root)
            || is_cloud_workspace_root(&self.receipt.path)
        {
            let dir = cloud_lifecycle_dir(&self.root)?;
            fs_permissions::ensure_private_dir(&dir)?;
            let path = dir.join(format!("{}.receipt.json", key(&self.receipt.path)));
            let bytes =
                serde_json::to_vec_pretty(&self.receipt).map_err(|e| failure(&e.to_string()))?;
            return fs_permissions::write_private(&path, bytes).map_err(DecapodError::IoError);
        }
        if self.state_mode
            || is_state_workspace_root(&self.root)
            || is_state_workspace_root(&self.receipt.path)
        {
            let store_root = self.root.join(".decapod/data");
            let ws = crate::core::witness_store::HostWitnessStore::open_for_store(&store_root)?;
            let encoded =
                serde_json::to_string(&self.receipt).map_err(|e| failure(&e.to_string()))?;
            return ws.upsert_workspace_custody(
                LIFECYCLE_CUSTODY_KIND,
                &self.receipt.event_type,
                &encoded,
            );
        }
        events::append(
            &self.root.join(".decapod/data"),
            events::WORKSPACE_LIFECYCLE,
            &serde_json::to_value(&self.receipt).map_err(|e| failure(&e.to_string()))?,
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryIdentity {
    pub device: u64,
    pub inode: u64,
    pub created_nanos: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xattr_nonce: Option<String>,
}

pub fn inspect_directory_identity(path: &Path) -> Result<DirectoryIdentity, DecapodError> {
    let (device, inode, created_nanos) = identity(path)?;
    let xattr_nonce = generation_nonce(path, None);
    Ok(DirectoryIdentity {
        device,
        inode,
        created_nanos,
        xattr_nonce,
    })
}

pub fn write_directory_nonce(path: &Path, nonce: &str) -> Option<String> {
    generation_nonce(path, Some(nonce))
}

pub fn read_directory_nonce(path: &Path) -> Option<String> {
    generation_nonce(path, None)
}

pub(crate) fn is_cloud_workspace_root(root: &Path) -> bool {
    crate::core::db_maintenance::resolve_accepted_project_config(root)
        .ok()
        .is_some_and(|(_main, cfg, _)| cfg.repo.effective_backend().is_cloud())
        || crate::cli::DecapodProjectConfig::load(root)
            .ok()
            .is_some_and(|cfg| cfg.repo.effective_backend().is_cloud())
}

pub(crate) fn is_state_workspace_root(root: &Path) -> bool {
    crate::core::state_runtime::is_state_project(root)
}

fn is_cloud_workspace_target(root: &Path, target: &Path) -> bool {
    is_cloud_workspace_root(root) || is_cloud_workspace_root(target)
}

fn is_state_workspace_target(root: &Path, target: &Path) -> bool {
    !is_cloud_workspace_target(root, target)
        && (is_state_workspace_root(root) || is_state_workspace_root(target))
}

pub(crate) fn state_temp_locks_dir(root: &Path) -> Result<PathBuf, DecapodError> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let repo_hash = format!(
        "{:x}",
        Sha256::digest(canonical.as_os_str().as_encoded_bytes())
    );
    Ok(std::env::temp_dir()
        .join("decapod-locks")
        .join(&repo_hash[..24]))
}

pub(crate) fn cloud_lifecycle_dir(root: &Path) -> Result<PathBuf, DecapodError> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let repo_hash = format!(
        "{:x}",
        Sha256::digest(canonical.as_os_str().as_encoded_bytes())
    );
    Ok(crate::machine_config_dir()?
        .join("cloud-workspaces")
        .join(&repo_hash[..24]))
}

#[derive(Debug)]
pub struct ResourceLease(File);

impl Drop for ResourceLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

/// Serialize capacity admission and allocation across processes using the same
/// canonical workspace parent, including processes with separate config homes.
pub(crate) fn acquire_admission_lease(repo: &Path) -> Result<ResourceLease, DecapodError> {
    let workspaces = repo.canonicalize()?.join(".decapod/workspaces");
    if workspaces.canonicalize()? != workspaces {
        return Err(failure(
            "workspace admission parent resolves outside the repository",
        ));
    }
    let file = fs_permissions::open_private_file(
        &workspaces.join(".admission.lock"),
        fs::OpenOptions::new().read(true).write(true).create(true),
    )?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(ResourceLease(file)),
        Err(error)
            if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
        {
            Err(DecapodError::ValidationError(
                "WORKSPACE_ADMISSION_BUSY: another allocation is in progress; retry workspace creation after it finishes".into(),
            ))
        }
        Err(error) => Err(error.into()),
    }
}

pub fn acquire_named_lease(repo: &Path, lease_name: &str) -> Result<ResourceLease, DecapodError> {
    let root = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let locks = if is_cloud_workspace_root(&root) {
        cloud_lifecycle_dir(&root)?.join("leases")
    } else if is_state_workspace_root(&root) {
        state_temp_locks_dir(&root)?
    } else {
        root.join(".decapod/data/workspace-leases")
    };
    fs_permissions::ensure_storage_dir(&locks)?;
    let safe_key = format!("resource.{:x}", Sha256::digest(lease_name.as_bytes()));
    let path = locks.join(format!("{safe_key}.lock"));
    let file = fs_permissions::open_storage_file(
        &path,
        fs::OpenOptions::new().read(true).write(true).create(true),
    )?;
    file.try_lock_exclusive().map_err(|e| {
        failure(&format!(
            "resource operation is active or lease is unavailable: {e}"
        ))
    })?;
    Ok(ResourceLease(file))
}

fn failure(detail: &str) -> DecapodError {
    DecapodError::ValidationError(format!("WORKSPACE_LIFECYCLE_RECOVERY: {detail}"))
}

fn canonical_target(repo: &Path, target: &Path) -> Result<(PathBuf, PathBuf), DecapodError> {
    let root = repo.canonicalize()?;
    let parent = root.join(".decapod/workspaces");
    fs_permissions::ensure_private_dir(&parent)?;
    if parent.canonicalize()? != parent
        || target.parent().and_then(|p| p.canonicalize().ok()).as_ref() != Some(&parent)
    {
        return Err(failure(
            "workspace must be a direct child of its canonical managed parent",
        ));
    }
    let name = target
        .file_name()
        .ok_or_else(|| failure("missing workspace name"))?;
    Ok((root, parent.join(name)))
}

fn key(path: &Path) -> String {
    format!(
        "workspace.reservation.{:x}",
        Sha256::digest(path.as_os_str().as_encoded_bytes())
    )
}

// flock belongs to the open-file description: a concurrent fork can inherit
// it even with CLOEXEC. Explicitly unlock before close so unrelated children
// cannot prolong an invocation's lease until their next exec/exit.
#[derive(Debug)]
struct WorkspaceLease(File);

impl Drop for WorkspaceLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

fn lease_with_mode(
    root: &Path,
    target: &Path,
    cloud_mode: bool,
) -> Result<WorkspaceLease, DecapodError> {
    let locks = if cloud_mode || is_cloud_workspace_target(root, target) {
        cloud_lifecycle_dir(root)?.join("leases")
    } else if is_state_workspace_target(root, target) {
        state_temp_locks_dir(root)?
    } else {
        root.join(".decapod/data/workspace-leases")
    };
    fs_permissions::ensure_storage_dir(&locks)?;
    let path = locks.join(format!("{}.lock", key(target)));
    let file = fs_permissions::open_storage_file(
        &path,
        fs::OpenOptions::new().read(true).write(true).create(true),
    )?;
    file.try_lock_exclusive().map_err(|e| {
        failure(&format!(
            "workspace operation is active or lease is unavailable: {e}"
        ))
    })?;
    Ok(WorkspaceLease(file))
}

fn lease(root: &Path, target: &Path) -> Result<WorkspaceLease, DecapodError> {
    lease_with_mode(root, target, false)
}

fn lookup_with_mode(
    root: &Path,
    target: &Path,
    cloud_mode: bool,
) -> Result<Option<Receipt>, DecapodError> {
    if cloud_mode || is_cloud_workspace_target(root, target) {
        let dir = cloud_lifecycle_dir(root)?;
        let path = dir.join(format!("{}.receipt.json", key(target)));
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path)?;
        let receipt: Receipt = serde_json::from_slice(&bytes)
            .map_err(|e| failure(&format!("invalid ownership receipt: {e}")))?;
        return Ok(Some(receipt));
    }
    if is_state_workspace_target(root, target) {
        let store_root = root.join(".decapod/data");
        let db_path = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        let Some(ws) =
            crate::core::witness_store::HostWitnessStore::open_isolated_if_exists(&db_path)?
        else {
            return Ok(None);
        };
        let Some(rec) = ws.get_workspace_custody(LIFECYCLE_CUSTODY_KIND, &key(target))? else {
            return Ok(None);
        };
        let receipt: Receipt = serde_json::from_str(&rec.payload_json)
            .map_err(|e| failure(&format!("invalid ownership receipt: {e}")))?;
        return Ok(Some(receipt));
    }
    let path = events::canonical_db_path(&root.join(".decapod/data"));
    if !path.exists() {
        return Ok(None);
    }
    let conn = db::db_connect_for_validate(&path.to_string_lossy())?;
    if !conn.has_table("events")? {
        return Ok(None);
    }
    type LifecycleEventRow = (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    );
    let row: Option<LifecycleEventRow> = conn
        .query_row(
            "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
             FROM events WHERE stream = ?1 AND event_type = ?2 ORDER BY seq DESC LIMIT 1",
            db::params![events::WORKSPACE_LIFECYCLE, key(target)],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    row.map(
        |(event_id, ts, event_type, actor, subject_kind, subject_id, raw)| {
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
            .map_err(|e| failure(&format!("invalid ownership receipt: {e}")))?;
            serde_json::from_value(value)
                .map_err(|e| failure(&format!("invalid ownership receipt: {e}")))
        },
    )
    .transpose()
}

fn lookup(root: &Path, target: &Path) -> Result<Option<Receipt>, DecapodError> {
    lookup_with_mode(root, target, false)
}

#[cfg(unix)]
fn identity(path: &Path) -> Result<(u64, u64, Option<u128>), DecapodError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(failure("workspace is not a real directory"));
    }
    let created = metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|time| time.as_nanos());
    Ok((metadata.dev(), metadata.ino(), created))
}
#[cfg(not(unix))]
fn identity(_path: &Path) -> Result<(u64, u64, Option<u128>), DecapodError> {
    Err(failure(
        "directory identity is unsupported on this platform",
    ))
}
fn matches_identity(path: &Path, receipt: &Receipt) -> bool {
    identity(path).is_ok_and(|(dev, ino, created)| {
        dev == receipt.device
            && ino == receipt.inode
            && (receipt.created_nanos.is_some() && created == receipt.created_nanos
                || generation_nonce(path, None).as_deref() == Some(receipt.invocation.as_str()))
    })
}

// Optional persistent generation evidence for Unix filesystems without birth
// timestamps. Unsupported xattrs narrow automatic cleanup, never creation.
fn generation_nonce(path: &Path, write: Option<&str>) -> Option<String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let name = c"user.decapod.invocation";
        if let Some(value) = write {
            #[cfg(target_os = "linux")]
            let result = unsafe {
                libc::setxattr(
                    path.as_ptr(),
                    name.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    libc::XATTR_CREATE,
                )
            };
            #[cfg(target_os = "macos")]
            let result = unsafe {
                libc::setxattr(
                    path.as_ptr(),
                    name.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    libc::XATTR_CREATE,
                )
            };
            if result != 0 {
                return None;
            }
        }
        let mut bytes = [0u8; 128];
        #[cfg(target_os = "linux")]
        let count = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
            )
        };
        #[cfg(target_os = "macos")]
        let count = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                0,
                0,
            )
        };
        if count <= 0 || count as usize > bytes.len() {
            return None;
        }
        String::from_utf8(bytes[..count as usize].to_vec()).ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (path, write);
        None
    }
}

/// Persist the ownership binding before publishing a directory to Git/runtime.
/// The returned lease must span the caller's resource-producing operation.
pub fn reserve(
    repo: &Path,
    target: &Path,
    container_expected: bool,
) -> Result<OwnedWorkspace, DecapodError> {
    reserve_with_backend(repo, target, container_expected, false)
}

/// Reserve a workspace path with explicit Cloud backend mode (used when
/// creating a new worktree off a committed Cloud branch before its files exist).
pub fn reserve_with_backend(
    repo: &Path,
    target: &Path,
    container_expected: bool,
    cloud_mode: bool,
) -> Result<OwnedWorkspace, DecapodError> {
    let (root, target) = canonical_target(repo, target)?;
    let effective_cloud = cloud_mode || is_cloud_workspace_target(&root, &target);
    let state_mode = !effective_cloud && is_state_workspace_target(&root, &target);
    let lease = lease_with_mode(&root, &target, effective_cloud)?;
    if fs::symlink_metadata(&target).is_ok() {
        return Err(failure("target already exists; refusing adoption"));
    }
    // Recover a death after durable intent but before the no-replace rename.
    if let Some(receipt) = lookup_with_mode(&root, &target, effective_cloud)?
        && receipt.path == target
        && receipt.staging.parent() == Some(root.join(".decapod/workspaces/.staging").as_path())
        && matches_identity(&receipt.staging, &receipt)
    {
        publish_directory(&receipt.staging, &target)?;
        return Ok(OwnedWorkspace {
            root,
            cloud_mode: effective_cloud,
            state_mode,
            receipt,
            _directory: File::open(&target)?,
            _lease: lease,
        });
    }
    let staging_parent = root.join(".decapod/workspaces/.staging");
    fs_permissions::ensure_private_dir(&staging_parent)?;
    let stage = tempfile::Builder::new()
        .prefix("invocation-")
        .tempdir_in(&staging_parent)?;
    let (device, inode, created_nanos) = identity(stage.path())?;
    let receipt = Receipt {
        event_type: key(&target),
        event_id: String::new(),
        ts: String::new(),
        invocation: crate::core::ulid::new_ulid(),
        path: target,
        staging: stage.path().to_path_buf(),
        device,
        inode,
        created_nanos,
        container_expected,
        container_runtime: None,
        ready: false,
        producer_lease: container_expected,
    };
    if receipt.created_nanos.is_none() {
        generation_nonce(stage.path(), Some(&receipt.invocation));
    }
    let mut owned = OwnedWorkspace {
        root,
        cloud_mode: effective_cloud,
        state_mode,
        receipt,
        _lease: lease,
        _directory: File::open(stage.path())?,
    };
    File::open(stage.path())?.sync_all()?;
    owned.persist()?;
    let staging = stage.keep();
    publish_directory(&staging, owned.path())?;
    File::open(owned.path().parent().unwrap())?.sync_all()?;
    Ok(owned)
}

/// Acquire an existing invocation only if path and directory identity match.
pub fn acquire(repo: &Path, target: &Path) -> Result<Option<OwnedWorkspace>, DecapodError> {
    let (root, target) = canonical_target(repo, target)?;
    let lease = lease(&root, &target)?;
    let Some(receipt) = lookup(&root, &target)? else {
        return Ok(None);
    };
    if receipt.path != target || !matches_identity(&target, &receipt) {
        return Ok(None);
    }
    let cloud_mode = is_cloud_workspace_target(&root, &target);
    let state_mode = !cloud_mode && is_state_workspace_target(&root, &target);
    Ok(Some(OwnedWorkspace {
        root,
        cloud_mode,
        state_mode,
        receipt,
        _directory: File::open(&target)?,
        _lease: lease,
    }))
}

/// Extend a Git-registered worktree into durable container ownership.
pub fn acquire_registered(repo: &Path, target: &Path) -> Result<OwnedWorkspace, DecapodError> {
    use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
    let (root, target) = canonical_target(repo, target)?;
    let lease = lease(&root, &target)?;
    let cloud_mode = is_cloud_workspace_target(&root, &target);
    let state_mode = !cloud_mode && is_state_workspace_target(&root, &target);
    if let Some(receipt) = lookup_with_mode(&root, &target, cloud_mode)?
        && receipt.path == target
        && matches_identity(&target, &receipt)
    {
        return Ok(OwnedWorkspace {
            root,
            cloud_mode,
            state_mode,
            receipt,
            _directory: File::open(&target)?,
            _lease: lease,
        });
    }
    if target
        .join(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH)
        .exists()
    {
        return Err(failure(
            "container runtime provenance is unknown for this registered workspace; preserve it and recover its owning engine before adoption",
        ));
    }
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["worktree", "list", "--porcelain"])
        .bounded_output(CONTROL_TIMEOUT)?;
    let registered = output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .any(|path| Path::new(path).canonicalize().ok().as_ref() == Some(&target));
    if !registered {
        return Err(failure(
            "existing workspace has no trusted Git registration",
        ));
    }
    let (device, inode, created_nanos) = identity(&target)?;
    let receipt = Receipt {
        event_type: key(&target),
        event_id: String::new(),
        ts: String::new(),
        invocation: crate::core::ulid::new_ulid(),
        path: target,
        staging: PathBuf::new(),
        device,
        inode,
        created_nanos,
        container_expected: false,
        container_runtime: None,
        ready: true,
        producer_lease: false,
    };
    if receipt.created_nanos.is_none() {
        generation_nonce(&receipt.path, Some(&receipt.invocation));
    }
    let mut owned = OwnedWorkspace {
        root,
        cloud_mode,
        state_mode,
        _directory: File::open(&receipt.path)?,
        receipt,
        _lease: lease,
    };
    owned.persist()?;
    Ok(owned)
}

fn publish_directory(source: &Path, target: &Path) -> Result<(), DecapodError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let source = std::ffi::CString::new(source.as_os_str().as_bytes())
            .map_err(|_| failure("invalid source path"))?;
        let target = std::ffi::CString::new(target.as_os_str().as_bytes())
            .map_err(|_| failure("invalid target path"))?;
        #[cfg(target_os = "linux")]
        let result = unsafe {
            // musl does not expose the libc renameat2 wrapper. Invoke the same
            // kernel operation on every Linux libc; never fall back to rename,
            // which could replace a target created by another process.
            // SAFETY: both C strings live through this call, and the arguments
            // match renameat2(2). libc supplies the target's syscall number.
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                target.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        let result =
            unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
        if result != 0 {
            return Err(DecapodError::IoError(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (source, target);
        Err(failure(
            "atomic no-replace workspace publication unsupported",
        ))
    }
}

#[cfg(all(test, unix))]
#[path = "../../../tests/unit/core/workspace_lifecycle_tests.rs"]
mod tests;
