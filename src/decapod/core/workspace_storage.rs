//! Physical byte accounting, reproducibility classification, and #2035 storage
//! attribution for Decapod repositories and workspaces.
//!
//! Uses `MetadataExt::blocks() * 512` on Unix, deduplicates hardlinks by
//! `(st_dev, st_ino)`, never follows symlinks, separates apparent vs physical
//! vs shared/COW bytes, and cross-references `git ls-files -z` so tracked files
//! (such as tracked `dist/` bundles) are NEVER misclassified as reproducible
//! build caches. Signing keys, offline models, `.decapod/data/` (including
//! active WAL/SHM), and durable proof/evidence are always protected regardless
//! of directory name.

use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::error::DecapodError;
use crate::core::workspace_ledger::{
    self, IsolationMode, ManagedResourceKind, ManagedResourceState,
};
use crate::core::workspace_lifecycle;
use crate::core::{time, workspace};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use walkdir::WalkDir;

fn remaining_command_timeout(deadline: Option<Instant>) -> Option<Duration> {
    match deadline {
        Some(limit) => {
            let remaining = limit.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                None
            } else {
                Some(remaining.min(CONTROL_TIMEOUT))
            }
        }
        None => Some(CONTROL_TIMEOUT),
    }
}

fn deadline_expired(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|limit| Instant::now() >= limit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageCategory {
    GitPacks,
    TrackedCheckout,
    ReproducibleBuildOutputs,
    IgnoredNonreproducible,
    ModelAssets,
    Evidence,
    DecapodState,
    SharedCaches,
    ContainerRuntime,
}

impl StorageCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GitPacks => "git_packs",
            Self::TrackedCheckout => "tracked_checkout",
            Self::ReproducibleBuildOutputs => "reproducible_build_outputs",
            Self::IgnoredNonreproducible => "ignored_nonreproducible",
            Self::ModelAssets => "model_assets",
            Self::Evidence => "evidence",
            Self::DecapodState => "decapod_state",
            Self::SharedCaches => "shared_caches",
            Self::ContainerRuntime => "container_runtime",
        }
    }

    pub fn is_protected(self) -> bool {
        matches!(
            self,
            Self::IgnoredNonreproducible | Self::ModelAssets | Self::Evidence | Self::DecapodState
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryBytes {
    pub apparent_bytes: u64,
    pub physical_bytes: u64,
    pub shared_cow_bytes: u64,
    pub file_count: u64,
}

impl CategoryBytes {
    pub fn add(&mut self, apparent: u64, physical: u64, shared_cow: u64, files: u64) {
        self.apparent_bytes = self.apparent_bytes.saturating_add(apparent);
        self.physical_bytes = self.physical_bytes.saturating_add(physical);
        self.shared_cow_bytes = self.shared_cow_bytes.saturating_add(shared_cow);
        self.file_count = self.file_count.saturating_add(files);
    }

    pub fn merge(&mut self, other: CategoryBytes) {
        self.add(
            other.apparent_bytes,
            other.physical_bytes,
            other.shared_cow_bytes,
            other.file_count,
        );
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageCategoryBreakdown {
    pub git_packs: CategoryBytes,
    pub tracked_checkout: CategoryBytes,
    pub reproducible_build_outputs: CategoryBytes,
    pub ignored_nonreproducible: CategoryBytes,
    pub model_assets: CategoryBytes,
    pub evidence: CategoryBytes,
    pub decapod_state: CategoryBytes,
    pub shared_caches: CategoryBytes,
    pub container_runtime: CategoryBytes,
}

impl StorageCategoryBreakdown {
    pub fn get_mut(&mut self, category: StorageCategory) -> &mut CategoryBytes {
        match category {
            StorageCategory::GitPacks => &mut self.git_packs,
            StorageCategory::TrackedCheckout => &mut self.tracked_checkout,
            StorageCategory::ReproducibleBuildOutputs => &mut self.reproducible_build_outputs,
            StorageCategory::IgnoredNonreproducible => &mut self.ignored_nonreproducible,
            StorageCategory::ModelAssets => &mut self.model_assets,
            StorageCategory::Evidence => &mut self.evidence,
            StorageCategory::DecapodState => &mut self.decapod_state,
            StorageCategory::SharedCaches => &mut self.shared_caches,
            StorageCategory::ContainerRuntime => &mut self.container_runtime,
        }
    }

    pub fn merge(&mut self, other: &StorageCategoryBreakdown) {
        self.git_packs.merge(other.git_packs);
        self.tracked_checkout.merge(other.tracked_checkout);
        self.reproducible_build_outputs
            .merge(other.reproducible_build_outputs);
        self.ignored_nonreproducible
            .merge(other.ignored_nonreproducible);
        self.model_assets.merge(other.model_assets);
        self.evidence.merge(other.evidence);
        self.decapod_state.merge(other.decapod_state);
        self.shared_caches.merge(other.shared_caches);
        self.container_runtime.merge(other.container_runtime);
    }

    pub fn total_physical(&self) -> u64 {
        self.git_packs
            .physical_bytes
            .saturating_add(self.tracked_checkout.physical_bytes)
            .saturating_add(self.reproducible_build_outputs.physical_bytes)
            .saturating_add(self.ignored_nonreproducible.physical_bytes)
            .saturating_add(self.model_assets.physical_bytes)
            .saturating_add(self.evidence.physical_bytes)
            .saturating_add(self.decapod_state.physical_bytes)
            .saturating_add(self.shared_caches.physical_bytes)
            .saturating_add(self.container_runtime.physical_bytes)
    }

    pub fn total_apparent(&self) -> u64 {
        self.git_packs
            .apparent_bytes
            .saturating_add(self.tracked_checkout.apparent_bytes)
            .saturating_add(self.reproducible_build_outputs.apparent_bytes)
            .saturating_add(self.ignored_nonreproducible.apparent_bytes)
            .saturating_add(self.model_assets.apparent_bytes)
            .saturating_add(self.evidence.apparent_bytes)
            .saturating_add(self.decapod_state.apparent_bytes)
            .saturating_add(self.shared_caches.apparent_bytes)
            .saturating_add(self.container_runtime.apparent_bytes)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryByteUsage {
    pub apparent_bytes: u64,
    pub physical_bytes: u64,
    pub shared_cow_bytes: u64,
    pub hardlink_deduped_bytes: u64,
    pub file_count: u64,
    pub symlink_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesystemStats {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub free_bytes: u64,
    pub filesystem_type: String,
    pub cow_clone_capable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageTotals {
    pub apparent_bytes: u64,
    pub physical_bytes: u64,
    pub shared_cow_bytes: u64,
    pub hardlink_deduped_bytes: u64,
    pub live_bytes: u64,
    pub reclaimable_bytes: u64,
    pub uncertain_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceStorageSummary {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub isolation_mode: IsolationMode,
    pub state: ManagedResourceState,
    pub apparent_bytes: u64,
    pub physical_bytes: u64,
    pub shared_cow_bytes: u64,
    pub reclaimable_bytes: u64,
    pub categories: StorageCategoryBreakdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageReport {
    pub repo_root: String,
    pub measured_at: String,
    pub backend_mode: String,
    pub cow_measurement_mode: String,
    pub filesystem: FilesystemStats,
    #[serde(default)]
    pub disk_floor: Option<crate::core::workspace_capacity::DiskFloor>,
    pub totals: StorageTotals,
    pub categories: StorageCategoryBreakdown,
    pub workspaces: Vec<WorkspaceStorageSummary>,
    pub build_scratch_physical_bytes: u64,
    pub amplification_ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredAssetFinding {
    pub relative_path: String,
    pub category: StorageCategory,
    pub physical_bytes: u64,
    pub reason: String,
}

/// Read the exact set of git-tracked relative paths (`git ls-files -z`) inside `checkout_root`.
pub fn git_tracked_files(checkout_root: &Path) -> HashSet<PathBuf> {
    git_tracked_files_until(checkout_root, None).unwrap_or_default()
}

/// Read the exact set of git-tracked relative paths (`git ls-files -z`) inside `checkout_root`,
/// returning `None` if the cooperative `deadline` expires before completion.
pub fn git_tracked_files_until(
    checkout_root: &Path,
    deadline: Option<Instant>,
) -> Option<HashSet<PathBuf>> {
    let timeout = remaining_command_timeout(deadline)?;
    let mut tracked = HashSet::new();
    let output = match Command::new("git")
        .args([
            "-C",
            checkout_root.to_str().unwrap_or("."),
            "ls-files",
            "-z",
        ])
        .bounded_output(timeout)
    {
        Ok(output) => output,
        Err(_) => {
            return if deadline_expired(deadline) {
                None
            } else {
                Some(tracked)
            };
        }
    };
    if !output.status.success() {
        return if deadline_expired(deadline) {
            None
        } else {
            Some(tracked)
        };
    }
    for slice in output.stdout.split(|b| *b == 0) {
        if deadline_expired(deadline) {
            return None;
        }
        if slice.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(slice);
        tracked.insert(PathBuf::from(s.as_ref()));
    }
    if deadline_expired(deadline) {
        return None;
    }
    Some(tracked)
}

/// Measure physical and apparent bytes of a single directory tree without following symlinks,
/// deduplicating hardlinks by `(st_dev, st_ino)`.
pub fn measure_directory_bytes(root: &Path) -> DirectoryByteUsage {
    let mut seen = HashSet::<(u64, u64)>::new();
    measure_directory_bytes_with_seen(root, &mut seen)
}

/// Measure physical and apparent bytes of a single directory tree without following symlinks,
/// deduplicating hardlinks by `(st_dev, st_ino)`, stopping cooperatively if `deadline` expires.
///
/// Returns `None` when `deadline` expires before traversal finishes so callers can defer the
/// candidate without emitting partial byte totals.
pub fn measure_directory_bytes_until(
    root: &Path,
    deadline: Option<Instant>,
) -> Option<DirectoryByteUsage> {
    let mut seen = HashSet::<(u64, u64)>::new();
    measure_directory_bytes_with_seen_until(root, &mut seen, deadline)
}

pub fn measure_directory_bytes_with_seen(
    root: &Path,
    seen_inodes: &mut HashSet<(u64, u64)>,
) -> DirectoryByteUsage {
    measure_directory_bytes_with_seen_until(root, seen_inodes, None).unwrap_or_default()
}

pub fn measure_directory_bytes_with_seen_until(
    root: &Path,
    seen_inodes: &mut HashSet<(u64, u64)>,
    deadline: Option<Instant>,
) -> Option<DirectoryByteUsage> {
    if deadline_expired(deadline) {
        return None;
    }
    let mut usage = DirectoryByteUsage::default();
    if !root.exists() {
        return Some(usage);
    }
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if deadline_expired(deadline) {
            return None;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            usage.symlink_count = usage.symlink_count.saturating_add(1);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let (apparent, physical, deduped) = file_byte_accounting(&meta, seen_inodes);
        usage.apparent_bytes = usage.apparent_bytes.saturating_add(apparent);
        usage.physical_bytes = usage.physical_bytes.saturating_add(physical);
        usage.hardlink_deduped_bytes = usage.hardlink_deduped_bytes.saturating_add(deduped);
        usage.file_count = usage.file_count.saturating_add(1);
    }
    if deadline_expired(deadline) {
        return None;
    }
    Some(usage)
}

#[cfg(unix)]
fn file_byte_accounting(
    meta: &fs::Metadata,
    seen_inodes: &mut HashSet<(u64, u64)>,
) -> (u64, u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let apparent = meta.len();
    let allocated = meta.blocks().saturating_mul(512);
    let key = (meta.dev(), meta.ino());
    if seen_inodes.insert(key) {
        (apparent, allocated, 0)
    } else {
        (apparent, 0, allocated)
    }
}

#[cfg(not(unix))]
fn file_byte_accounting(
    meta: &fs::Metadata,
    _seen_inodes: &mut HashSet<(u64, u64)>,
) -> (u64, u64, u64) {
    let len = meta.len();
    (len, len, 0)
}

/// Detect filesystem statistics and COW clone capability for a path.
pub fn inspect_filesystem(path: &Path) -> Result<FilesystemStats, DecapodError> {
    let probe = if path.exists() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let total_bytes = fs2::total_space(probe).map_err(DecapodError::IoError)?;
    let available_bytes = fs2::available_space(probe).map_err(DecapodError::IoError)?;
    let free_bytes = fs2::free_space(probe).map_err(DecapodError::IoError)?;
    let filesystem_type = detect_filesystem_type(probe);
    let cow_clone_capable = matches!(
        filesystem_type.as_str(),
        "apfs" | "btrfs" | "xfs" | "zfs" | "bcachefs"
    );
    Ok(FilesystemStats {
        total_bytes,
        available_bytes,
        free_bytes,
        filesystem_type,
        cow_clone_capable,
    })
}

fn detect_filesystem_type(path: &Path) -> String {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CStr;
        use std::os::unix::ffi::OsStrExt;
        let Ok(cpath) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return "unknown".to_string();
        };
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(cpath.as_ptr(), &mut stat) };
        if rc == 0 {
            let name = unsafe { CStr::from_ptr(stat.f_fstypename.as_ptr()) };
            return name.to_string_lossy().to_ascii_lowercase();
        }
        "unknown".to_string()
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(cpath) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return "unknown".to_string();
        };
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(cpath.as_ptr(), &mut stat) };
        if rc == 0 {
            return match stat.f_type as i64 {
                0x9123683e => "btrfs".to_string(),
                0x58465342 => "xfs".to_string(),
                0xef53 => "ext4".to_string(),
                0x01021994 => "tmpfs".to_string(),
                0x2fc12fc1 => "zfs".to_string(),
                0xca451a4e => "bcachefs".to_string(),
                _ => format!("linux_0x{:x}", stat.f_type),
            };
        }
        "unknown".to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        "unknown".to_string()
    }
}

/// Classify a relative path within a git checkout into a #2035 storage category.
///
/// Guarantees:
/// 1. Any file present in `tracked` (`git ls-files -z`) is ALWAYS classified as
///    `TrackedCheckout` (or `Evidence` / `ModelAssets` if inside dedicated durable
///    proof/model paths; NEVER `ReproducibleBuildOutputs`).
/// 2. `.decapod/data/` (including `decapod.db`, `-wal`, `-shm`) is ALWAYS `DecapodState`.
/// 3. Signing keys, credentials, offline models, and proof/evidence are ALWAYS
///    protected regardless of parent directory name.
/// 4. Reproducible build outputs are ONLY untracked/ignored paths under known
///    build output roots.
pub fn classify_checkout_path(
    rel_path: &Path,
    tracked: &HashSet<PathBuf>,
    has_js_or_web_marker: bool,
) -> StorageCategory {
    let comps: Vec<String> = rel_path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    if comps.is_empty() {
        return StorageCategory::IgnoredNonreproducible;
    }

    let first = comps[0].as_str();
    let file_name = comps.last().map(String::as_str).unwrap_or("");
    let file_lower = file_name.to_ascii_lowercase();
    let ext_lower = rel_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. Git internals (.git/)
    if first == ".git" {
        return StorageCategory::GitPacks;
    }

    // 2. Decapod state & durable proof/evidence (never reproducible cache!)
    if first == ".decapod" {
        if comps.get(1).map(String::as_str) == Some("data") {
            return StorageCategory::DecapodState;
        }
        if comps.get(1).map(String::as_str) == Some("models") {
            return StorageCategory::ModelAssets;
        }
        if comps.get(1).map(String::as_str) == Some("evidence")
            || comps.get(1).map(String::as_str) == Some("governance.json")
            || (comps.get(1).map(String::as_str) == Some("managed")
                && comps.get(2).map(String::as_str) == Some("artifacts"))
        {
            return StorageCategory::Evidence;
        }
        return StorageCategory::DecapodState;
    }

    // 3. Always-protected classes regardless of directory name:
    //    signing keys/credentials, offline model weights, and proof/evidence artifacts.
    if is_signing_key_or_secret(&comps, &file_lower, &ext_lower) {
        return if tracked.contains(rel_path) {
            StorageCategory::TrackedCheckout
        } else {
            StorageCategory::IgnoredNonreproducible
        };
    }

    if is_model_asset(&comps, &ext_lower) {
        return StorageCategory::ModelAssets;
    }

    if is_evidence_artifact(&comps, &file_lower) {
        return StorageCategory::Evidence;
    }

    // 4. Cross-reference `git ls-files -z`: tracked files are NEVER reproducible cache!
    if tracked.contains(rel_path) {
        return StorageCategory::TrackedCheckout;
    }

    // 5. Untracked/ignored reproducible build outputs
    if is_reproducible_build_output(&comps, has_js_or_web_marker) {
        return StorageCategory::ReproducibleBuildOutputs;
    }

    // 6. Default for untracked/ignored unknown files: fail-safe non-reproducible!
    StorageCategory::IgnoredNonreproducible
}

fn is_signing_key_or_secret(comps: &[String], file_lower: &str, ext_lower: &str) -> bool {
    if matches!(
        ext_lower,
        "pem" | "key" | "p12" | "pfx" | "jks" | "keystore" | "asc" | "gpg" | "age" | "sig"
    ) {
        return true;
    }
    if file_lower == ".env"
        || file_lower.starts_with(".env.")
        || file_lower.starts_with("id_rsa")
        || file_lower.starts_with("id_ed25519")
        || file_lower.starts_with("id_ecdsa")
        || file_lower.contains("secret")
        || file_lower.contains("credential")
        || file_lower.contains("private_key")
        || file_lower.contains("signing")
    {
        return true;
    }
    comps.iter().any(|c| {
        let cl = c.to_ascii_lowercase();
        matches!(
            cl.as_str(),
            ".ssh" | ".gnupg" | "secrets" | "keys" | "certs"
        )
    })
}

fn is_model_asset(comps: &[String], ext_lower: &str) -> bool {
    if matches!(
        ext_lower,
        "gguf" | "safetensors" | "onnx" | "mlmodel" | "mlpackage" | "ckpt" | "ggml"
    ) {
        return true;
    }
    comps.iter().any(|c| {
        let cl = c.to_ascii_lowercase();
        matches!(
            cl.as_str(),
            "models" | "weights" | "model-assets" | "laya-models"
        )
    }) && matches!(
        ext_lower,
        "bin" | "pt" | "pth" | "npz" | "json" | "tiktoken" | "model"
    )
}

fn is_evidence_artifact(comps: &[String], file_lower: &str) -> bool {
    if file_lower.ends_with(".receipt.json")
        || file_lower == "governance.json"
        || file_lower.contains("proof-receipt")
        || file_lower.contains("attestation")
    {
        return true;
    }
    comps.iter().any(|c| {
        let cl = c.to_ascii_lowercase();
        matches!(cl.as_str(), "evidence" | "proofs" | "attestations")
    })
}

fn is_reproducible_build_output(comps: &[String], has_js_or_web_marker: bool) -> bool {
    for comp in comps {
        if matches!(
            comp.as_str(),
            "target"
                | ".build"
                | "DerivedData"
                | "node_modules"
                | ".next"
                | ".nuxt"
                | ".svelte-kit"
                | ".turbo"
                | ".parcel-cache"
                | ".vite"
                | "__pycache__"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
                | ".gradle"
                | "bazel-bin"
                | "bazel-out"
                | "bazel-testlogs"
                | "bazel-workspace"
        ) || comp.starts_with("bazel-")
            || comp.starts_with("target-")
        {
            return true;
        }
    }
    if has_js_or_web_marker
        && comps
            .iter()
            .any(|c| matches!(c.as_str(), "dist" | "build" | "out" | ".cache"))
    {
        return true;
    }
    false
}

pub(crate) enum CheckoutStateProtection {
    GovernanceState,
    NestedWorkspaces,
}

fn open_optional_directory(path: &Path) -> io::Result<Option<fs::ReadDir>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::read_dir(path).map(Some),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected a real directory at {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn pristine_checkout_database(path: &Path) -> Result<bool, DecapodError> {
    // A schema-free SQLite shell occupies one page. SQLite permits pages up to
    // 64 KiB. Inspect only a private snapshot of this bounded candidate file.
    const MAX_PRISTINE_BYTES: u64 = 64 * 1024;
    let file =
        crate::core::fs_permissions::open_private_file(path, fs::OpenOptions::new().read(true))?;
    let len = file.metadata()?.len();
    if len > MAX_PRISTINE_BYTES {
        return Ok(false);
    }
    let mut snapshot_bytes = Vec::new();
    file.take(MAX_PRISTINE_BYTES + 1)
        .read_to_end(&mut snapshot_bytes)?;
    if snapshot_bytes.len() as u64 != len {
        return Err(io::Error::other("checkout database changed during inspection").into());
    }
    if snapshot_bytes.is_empty() {
        return Ok(true);
    }
    let snapshot = tempfile::tempdir()?;
    let snapshot_path = snapshot.path().join("checkout-state.db");
    crate::core::fs_permissions::write_private(&snapshot_path, &snapshot_bytes)?;
    let conn = crate::core::db::Connection::open_with_options(
        &snapshot_path,
        memoria_core::data_handler::AccessMode::ReadOnly,
        std::time::Duration::from_millis(25),
    )?;
    let empty: bool = conn.query_row(
        "SELECT (SELECT page_count FROM pragma_page_count) = 1
            AND (SELECT page_size FROM pragma_page_size) = ?1
            AND (SELECT freelist_count FROM pragma_freelist_count) = 0
            AND (SELECT user_version FROM pragma_user_version) = 0
            AND (SELECT application_id FROM pragma_application_id) = 0
            AND NOT EXISTS (SELECT 1 FROM sqlite_schema)
            AND (SELECT quick_check FROM pragma_quick_check) = 'ok'",
        [len],
        |row| row.get(0),
    )?;
    // Page one has a 100-byte database header and an 8-byte leaf header.
    // A true empty shell carries no data in the rest of the page, including
    // any bytes SQLite does not expose as live rows.
    const SQLITE_EMPTY_PAGE_HEADER_BYTES: usize = 108;
    Ok(empty
        && snapshot_bytes
            .get(SQLITE_EMPTY_PAGE_HEADER_BYTES..)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0)))
}

/// Protect state excluded from generic ignored-output accounting. Missing or
/// empty directories are safe; any populated, linked or unreadable store is
/// held until its contents have separate custody.
pub(crate) fn checkout_state_protection(
    checkout: &Path,
    is_cloud: bool,
) -> Result<Option<CheckoutStateProtection>, DecapodError> {
    let state = checkout.join(".decapod");
    if open_optional_directory(&state)?.is_none() {
        return Ok(None);
    }
    if let Some(mut workspaces) = open_optional_directory(&state.join("workspaces"))?
        && workspaces.next().transpose()?.is_some()
    {
        return Ok(Some(CheckoutStateProtection::NestedWorkspaces));
    }
    let Some(mut data) = open_optional_directory(&state.join("data"))? else {
        return Ok(None);
    };
    let Some(file) = data.next().transpose()? else {
        return Ok(None);
    };
    if is_cloud
        || file.file_name() != "decapod.db"
        || data.next().transpose()?.is_some()
        || workspace_lifecycle::is_cloud_workspace_root(checkout)
        || workspace_lifecycle::is_state_workspace_root(checkout)
    {
        return Ok(Some(CheckoutStateProtection::GovernanceState));
    }
    if !file.file_type()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "checkout database is not a regular file",
        )
        .into());
    }
    Ok((!pristine_checkout_database(&file.path())?)
        .then_some(CheckoutStateProtection::GovernanceState))
}

/// Find ignored/untracked non-reproducible assets inside a checkout so GC can
/// protect them (signing keys, offline models, evidence, user data).
pub fn find_ignored_nonreproducible_assets(checkout_root: &Path) -> Vec<IgnoredAssetFinding> {
    find_ignored_nonreproducible_assets_until(checkout_root, None).unwrap_or_default()
}

/// Find ignored/untracked non-reproducible assets inside a checkout while honoring a
/// cooperative `deadline`.
///
/// Returns `None` if `deadline` expires before the scan completes so callers fail closed
/// by deferring the candidate rather than treating an interrupted scan as clean.
pub fn find_ignored_nonreproducible_assets_until(
    checkout_root: &Path,
    deadline: Option<Instant>,
) -> Option<Vec<IgnoredAssetFinding>> {
    if deadline_expired(deadline) {
        return None;
    }
    let mut findings = Vec::new();
    let timeout = remaining_command_timeout(deadline)?;
    // Ask git for ignored files (`git status --ignored=matching --porcelain=1 -z` or
    // `git ls-files --others --ignored --exclude-standard -z`) first so clean checkouts
    // with zero ignored entries do not pay for a full tracked-file listing.
    let output = match Command::new("git")
        .args([
            "-C",
            checkout_root.to_str().unwrap_or("."),
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ])
        .bounded_output(timeout)
    {
        Ok(output) => output,
        Err(_) => {
            return if deadline_expired(deadline) {
                None
            } else {
                Some(findings)
            };
        }
    };
    if deadline_expired(deadline) {
        return None;
    }
    if !output.status.success() || output.stdout.is_empty() {
        return Some(findings);
    }

    let tracked = git_tracked_files_until(checkout_root, deadline)?;
    let has_js = checkout_root.join("package.json").is_file();

    let mut seen_inodes = HashSet::new();
    for raw in output.stdout.split(|b| *b == 0) {
        if deadline_expired(deadline) {
            return None;
        }
        if raw.is_empty() {
            continue;
        }
        let rel_str = String::from_utf8_lossy(raw).to_string();
        let rel = PathBuf::from(&rel_str);
        // Skip `.decapod/workspaces` inside main repo or generated decapod runtime locks
        if rel.starts_with(".decapod/workspaces") {
            continue;
        }
        let full = checkout_root.join(&rel);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let category = classify_checkout_path(&rel, &tracked, has_js);
        if matches!(
            category,
            StorageCategory::IgnoredNonreproducible
                | StorageCategory::ModelAssets
                | StorageCategory::Evidence
        ) {
            let (_app, phys, _dedup) = file_byte_accounting(&meta, &mut seen_inodes);
            let reason = match category {
                StorageCategory::ModelAssets => "offline model asset".to_string(),
                StorageCategory::Evidence => "durable proof/evidence artifact".to_string(),
                _ => "ignored non-reproducible file".to_string(),
            };
            findings.push(IgnoredAssetFinding {
                relative_path: rel_str,
                category,
                physical_bytes: phys,
                reason,
            });
            // Cap findings list to keep reports bounded
            if findings.len() >= 64 {
                break;
            }
        }
    }
    if deadline_expired(deadline) {
        return None;
    }
    Some(findings)
}

/// Measure category breakdown for a single checkout (excluding `.decapod/workspaces/`).
pub fn measure_checkout_breakdown(
    checkout_root: &Path,
    isolation_mode: IsolationMode,
    seen_inodes: &mut HashSet<(u64, u64)>,
    exclude_managed_workspaces: bool,
) -> (StorageCategoryBreakdown, u64) {
    let mut breakdown = StorageCategoryBreakdown::default();
    let mut hardlink_deduped = 0u64;
    if !checkout_root.is_dir() {
        return (breakdown, 0);
    }

    let tracked = git_tracked_files(checkout_root);
    let has_js = checkout_root.join("package.json").is_file();
    let is_cow_clone = isolation_mode == IsolationMode::ReflinkClone;

    let walker = WalkDir::new(checkout_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if !exclude_managed_workspaces {
                return true;
            }
            let Ok(rel) = entry.path().strip_prefix(checkout_root) else {
                return true;
            };
            rel != Path::new(".decapod/workspaces")
        });

    for entry in walker.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(checkout_root) else {
            continue;
        };
        let category = classify_checkout_path(rel, &tracked, has_js);
        let (apparent, physical, deduped) = file_byte_accounting(&meta, seen_inodes);
        hardlink_deduped = hardlink_deduped.saturating_add(deduped);
        let shared_cow = if is_cow_clone
            && matches!(
                category,
                StorageCategory::TrackedCheckout | StorageCategory::GitPacks
            ) {
            // On COW reflink clones, unmodified tracked/object extents share
            // underlying blocks with the source; report physical blocks as COW-shared
            // unless diverged.
            physical
        } else {
            0
        };
        breakdown
            .get_mut(category)
            .add(apparent, physical, shared_cow, 1);
    }
    (breakdown, hardlink_deduped)
}

/// Measure full #2035 storage report across the canonical repo, all managed
/// workspaces under `.decapod/workspaces/`, and registered build scratch directories.
pub fn measure_repo_storage(repo_root: &Path) -> Result<StorageReport, DecapodError> {
    let mut report = measure_repo_storage_for_backend(repo_root, false)?;
    report.disk_floor =
        crate::core::workspace_capacity::preview_disk_floor(Path::new(&report.repo_root));
    Ok(report)
}

pub(crate) fn measure_repo_storage_for_backend(
    repo_root: &Path,
    cloud_mode: bool,
) -> Result<StorageReport, DecapodError> {
    let main_repo = workspace::get_main_repo_root(repo_root)?;
    let canonical_main = main_repo
        .canonicalize()
        .unwrap_or_else(|_| main_repo.clone());
    let is_cloud = cloud_mode || workspace_lifecycle::is_cloud_workspace_root(&canonical_main);
    let is_state = !is_cloud && workspace_lifecycle::is_state_workspace_root(&canonical_main);
    let ledger_records =
        workspace_ledger::list_resources_for_backend(&canonical_main, is_cloud || is_state)
        .map_err(|error| {
            DecapodError::ValidationError(format!(
                "WORKSPACE_LEDGER_UNAVAILABLE: cannot report storage or capacity from an unreadable lifecycle inventory: {error}"
            ))
        })?;
    let fs_stats = inspect_filesystem(&canonical_main)?;

    let mut seen_inodes = HashSet::<(u64, u64)>::new();
    let (mut categories, mut hardlink_deduped) = measure_checkout_breakdown(
        &canonical_main,
        IsolationMode::LinkedWorktree,
        &mut seen_inodes,
        true,
    );

    let baseline_canonical_bytes = categories
        .git_packs
        .physical_bytes
        .saturating_add(categories.tracked_checkout.physical_bytes)
        .max(1);

    let mut record_by_path = BTreeMap::<PathBuf, workspace_ledger::ManagedResourceRecord>::new();
    for rec in &ledger_records {
        let p = rec
            .canonical_path
            .canonicalize()
            .unwrap_or_else(|_| rec.canonical_path.clone());
        record_by_path.insert(p, rec.clone());
    }

    let mut workspaces = Vec::new();
    let mut live_bytes = categories.total_physical();
    let mut reclaimable_bytes = 0u64;
    let mut uncertain_bytes = 0u64;

    let workspaces_dir = canonical_main.join(".decapod").join("workspaces");
    if workspaces_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&workspaces_dir)
            .map_err(DecapodError::IoError)?
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();

        for dir_path in entries {
            let Ok(meta) = fs::symlink_metadata(&dir_path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            let name = dir_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if name == ".staging" {
                continue;
            }
            let canonical_dir = dir_path.canonicalize().unwrap_or_else(|_| dir_path.clone());
            let record = record_by_path.get(&canonical_dir);
            let isolation = record
                .map(|r| r.isolation_mode)
                .unwrap_or_else(|| infer_isolation_mode(&dir_path));
            let kind = record
                .map(|r| match &r.kind {
                    ManagedResourceKind::LinkedWorktree => "linked_worktree".to_string(),
                    ManagedResourceKind::StandaloneClone => "standalone_clone".to_string(),
                    ManagedResourceKind::BuildScratch { .. } => "build_scratch".to_string(),
                    ManagedResourceKind::Container => "container".to_string(),
                    ManagedResourceKind::ContainerImage => "container_image".to_string(),
                    ManagedResourceKind::ContainerVolume => "container_volume".to_string(),
                    ManagedResourceKind::VmDisk => "vm_disk".to_string(),
                })
                .unwrap_or_else(|| {
                    if dir_path.join(".git").is_file() {
                        "linked_worktree".to_string()
                    } else if dir_path.join(".git").is_dir() {
                        "standalone_clone".to_string()
                    } else {
                        "unverified_directory".to_string()
                    }
                });
            let state = record
                .map(|r| r.state)
                .unwrap_or(ManagedResourceState::LegacyUnverified);

            let (wt_breakdown, wt_deduped) =
                measure_checkout_breakdown(&dir_path, isolation, &mut seen_inodes, false);
            hardlink_deduped = hardlink_deduped.saturating_add(wt_deduped);
            categories.merge(&wt_breakdown);

            let wt_physical = wt_breakdown.total_physical();
            let wt_apparent = wt_breakdown.total_apparent();
            let wt_shared = wt_breakdown
                .tracked_checkout
                .shared_cow_bytes
                .saturating_add(wt_breakdown.git_packs.shared_cow_bytes);

            let wt_reclaimable = match state {
                ManagedResourceState::ReclaimEligible
                | ManagedResourceState::MergedObserved
                | ManagedResourceState::CustodyReconciled => wt_physical,
                _ => wt_breakdown.reproducible_build_outputs.physical_bytes,
            };

            match state {
                ManagedResourceState::Active => {
                    live_bytes = live_bytes.saturating_add(wt_physical);
                }
                ManagedResourceState::ReclaimEligible
                | ManagedResourceState::MergedObserved
                | ManagedResourceState::CustodyReconciled => {
                    reclaimable_bytes = reclaimable_bytes.saturating_add(wt_physical);
                }
                ManagedResourceState::Blocked | ManagedResourceState::LegacyUnverified => {
                    uncertain_bytes = uncertain_bytes.saturating_add(wt_physical);
                }
                ManagedResourceState::Reclaimed => {}
            }

            let persisted_path = crate::core::path_policy::normalize_persisted_path(
                &canonical_main,
                &dir_path.to_string_lossy(),
            );
            workspaces.push(WorkspaceStorageSummary {
                path: persisted_path,
                name,
                kind,
                isolation_mode: isolation,
                state,
                apparent_bytes: wt_apparent,
                physical_bytes: wt_physical,
                shared_cow_bytes: wt_shared,
                reclaimable_bytes: wt_reclaimable,
                categories: wt_breakdown,
            });
        }
    }

    // Account for external ledger-registered BuildScratch directories (e.g. custom CARGO_TARGET_DIR)
    let mut build_scratch_physical_bytes = 0u64;
    for rec in &ledger_records {
        if !rec.kind.is_build_scratch() || rec.state == ManagedResourceState::Reclaimed {
            continue;
        }
        if !rec.canonical_path.exists() {
            continue;
        }
        let usage = measure_directory_bytes_with_seen(&rec.canonical_path, &mut seen_inodes);
        hardlink_deduped = hardlink_deduped.saturating_add(usage.hardlink_deduped_bytes);
        categories.reproducible_build_outputs.add(
            usage.apparent_bytes,
            usage.physical_bytes,
            0,
            usage.file_count,
        );
        build_scratch_physical_bytes =
            build_scratch_physical_bytes.saturating_add(usage.physical_bytes);
        if rec.state == ManagedResourceState::ReclaimEligible
            || !is_owner_process_alive(rec.owner.owner_pid)
        {
            reclaimable_bytes = reclaimable_bytes.saturating_add(usage.physical_bytes);
        } else {
            live_bytes = live_bytes.saturating_add(usage.physical_bytes);
        }
    }

    let total_physical = categories.total_physical();
    let total_apparent = categories.total_apparent();
    let total_shared_cow = categories
        .git_packs
        .shared_cow_bytes
        .saturating_add(categories.tracked_checkout.shared_cow_bytes);
    let amplification_ratio = (total_physical as f64) / (baseline_canonical_bytes as f64);

    Ok(StorageReport {
        repo_root: canonical_main.to_string_lossy().to_string(),
        measured_at: time::now_epoch_z(),
        backend_mode: if is_cloud {
            "cloud".to_string()
        } else if is_state {
            "state".to_string()
        } else {
            "local".to_string()
        },
        cow_measurement_mode: if fs_stats.cow_clone_capable {
            "exact_inode_dedup_plus_cow_tracked".to_string()
        } else {
            "exact_inode_dedup".to_string()
        },
        filesystem: fs_stats,
        disk_floor: None,
        totals: StorageTotals {
            apparent_bytes: total_apparent,
            physical_bytes: total_physical,
            shared_cow_bytes: total_shared_cow,
            hardlink_deduped_bytes: hardlink_deduped,
            live_bytes,
            reclaimable_bytes,
            uncertain_bytes,
        },
        categories,
        workspaces,
        build_scratch_physical_bytes,
        amplification_ratio,
    })
}

fn infer_isolation_mode(dir_path: &Path) -> IsolationMode {
    let git_entry = dir_path.join(".git");
    if git_entry.is_file() {
        IsolationMode::LinkedWorktree
    } else if git_entry.is_dir() {
        if git_entry.join("objects/info/alternates").is_file() {
            IsolationMode::TrustedAlternates
        } else {
            IsolationMode::StandaloneClone
        }
    } else {
        IsolationMode::Auto
    }
}

pub(crate) fn is_owner_process_alive(pid: Option<u32>) -> bool {
    let Some(pid) = pid else {
        return false;
    };
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

#[cfg(test)]
mod lifecycle_inventory_tests {
    use super::*;

    #[test]
    fn storage_distinguishes_an_empty_inventory_from_a_corrupt_local_ledger() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );

        let empty = measure_repo_storage(repo).unwrap();
        assert_eq!(empty.backend_mode, "local");
        assert!(empty.workspaces.is_empty());
        let data = repo.join(".decapod/data");
        let ledger = data.join("decapod.db");
        assert!(
            !ledger.exists(),
            "storage inspection must not create a ledger"
        );

        fs::create_dir_all(&data).unwrap();
        let workspace = repo.join(".decapod/workspaces/keep");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("file"), b"unpublished fixture data").unwrap();
        fs::write(&ledger, b"not a SQLite database").unwrap();

        let error = measure_repo_storage(repo).unwrap_err().to_string();
        assert!(error.contains("WORKSPACE_LEDGER_UNAVAILABLE"), "{error}");
        assert!(workspace.join("file").is_file());
        assert_eq!(fs::read(ledger).unwrap(), b"not a SQLite database");
    }

    #[test]
    fn storage_reports_only_committed_floor_without_allocating_a_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .args([
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.invalid"
                    ])
                    .args(args)
                    .current_dir(root)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q", "-b", "main"]);
        fs::create_dir(root.join(".decapod")).unwrap();
        let path = root.join(".decapod/config.toml");
        fs::write(&path, "[repo]\nbase_branch = \"main\"\n").unwrap();
        git(&["add", ".decapod/config.toml"]);
        git(&["commit", "-qm", "default"]);
        fs::write(
            &path,
            "[repo]\nbase_branch = \"main\"\n[workspace]\nmin_free_bytes = 0\n",
        )
        .unwrap();
        let floor = measure_repo_storage(root).unwrap().disk_floor.unwrap();
        assert_eq!(floor.source, "default");
        assert!(floor.min_free_bytes > 0);
        git(&["commit", "-qam", "explicit"]);
        let zero = measure_repo_storage(root).unwrap().disk_floor.unwrap();
        assert_eq!(zero.source, "committed");
        assert_eq!(zero.min_free_bytes, 0);
        assert_ne!(floor.base_commit, zero.base_commit);
        assert!(!root.join(".decapod/workspaces").exists());
    }

    #[test]
    fn cooperative_directory_byte_scan_defers_without_partial_totals_after_deadline() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("tree");
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("a.bin"), vec![0xAAu8; 8192]).unwrap();
        fs::write(root.join("nested/b.bin"), vec![0xBBu8; 8192]).unwrap();

        let expired = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .unwrap_or_else(Instant::now);
        assert!(
            measure_directory_bytes_until(&root, Some(expired)).is_none(),
            "expired deadline must defer without returning partial byte totals"
        );
        assert!(
            find_ignored_nonreproducible_assets_until(&root, Some(expired)).is_none(),
            "expired deadline must defer ignored-asset scanning without returning false-clean empty results"
        );

        let expected = measure_directory_bytes(&root);
        let within =
            measure_directory_bytes_until(&root, Some(Instant::now() + Duration::from_secs(30)))
                .expect("generous deadline must complete directory byte scan");
        assert_eq!(within, expected);
        assert_eq!(within.file_count, 2);
        assert!(within.apparent_bytes >= 16_384);
    }
}
