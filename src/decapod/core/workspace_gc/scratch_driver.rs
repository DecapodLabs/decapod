//! OverlayFS-aware wrapper around [`dactyl_db::LocalScratchDriver`] for Linux
//! scratch retirement (`#2396`).
//!
//! `dactyl-db = "=0.26.0"` (through `0.29.0`) guards against filesystem mount
//! crossings by comparing POSIX `st_dev` of `authorized_root` (a directory)
//! against `st_dev` of every entry in the scratch subtree, including regular
//! files. On Linux OverlayFS mounts whose `lowerdir` and `upperdir` span
//! different backing devices (or have `xino=off`), the kernel reports the
//! overlayfs superblock `st_dev` for directories and the upper backing
//! filesystem's `st_dev` for regular files. That causes genuine owned scratch
//! directories containing `.dactyl-ownership.json` or build outputs to be
//! falsely refused with `RefusedPathBoundaryViolation` (`mount_crossing`).
//!
//! [`OverlayFsAwareLocalScratchDriver`] delegates every operation to
//! [`dactyl_db::LocalScratchDriver`] first. Only on Linux, and only when the
//! inner driver refuses with `RefusedPathBoundaryViolation` +
//! `reason_code == "mount_crossing"`, it verifies BOTH:
//! 1. `authorized_root` resides on genuine Linux OverlayFS (`OVERLAYFS_SUPER_MAGIC`), AND
//! 2. `authorized_root`, every path component, the ownership sidecar, and every
//!    directory and non-directory entry in the subtree share the exact same
//!    Linux kernel mount ID (`statx` `STATX_MNT_ID_UNIQUE` on Linux 6.8+,
//!    falling back to `STATX_MNT_ID` on Linux 5.8+, failing closed if neither
//!    is available).
//!
//! Real bind-mounted directories, bind-mounted files, same-filesystem bind
//! mounts, non-OverlayFS mount crossings, symlinks, `.git` metadata, active
//! locks, and ownership/retention mismatches remain strictly refused.

use memoria_core::data_handler::{
    CleanupDriverFault, CleanupEffectOutcome, CleanupTarget, DactylError, LocalScratchDriver,
    ObservedResourceState, OwnershipTag, ReclaimedBytesReport, ResourceOwnerScope, RetentionClass,
    RunnerBackendDriver, RunnerBackendKind, RunnerHeadroomStatus, RunnerStoreScope,
    SCRATCH_ACTIVE_LOCK_FILE, SCRATCH_OWNERSHIP_SIDECAR,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Kernel mount identity observed without following symlinks (`AT_SYMLINK_NOFOLLOW`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KernelMountId {
    /// Linux 6.8+ `statx(STATX_MNT_ID_UNIQUE)`: globally unique 64-bit mount ID.
    Unique(u64),
    /// Linux 5.8+ `statx(STATX_MNT_ID)`: 32-bit kernel mount ID.
    Legacy(u32),
}

/// Abstracts kernel filesystem/mount identity inspection so Linux OverlayFS
/// mount-crossing logic is unit-testable on all host platforms while executing
/// real kernel `statfs` + `statx` syscalls on Linux.
pub(super) trait MountBoundaryInspector: Send + Sync {
    /// Returns `true` only when `canon_root` resides on Linux OverlayFS.
    fn is_overlayfs_root(&self, canon_root: &Path) -> bool;

    /// Returns the non-symlink-following kernel mount ID for `path`, or `None`
    /// if unavailable (callers always fail closed on `None`).
    fn path_mount_id(&self, path: &Path) -> Option<KernelMountId>;
}

/// Production mount inspector backed by Linux `statfs` + `SYS_statx` syscalls.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct LinuxKernelMountInspector;

#[cfg(target_os = "linux")]
mod linux_sys {
    use super::KernelMountId;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    const OVERLAYFS_SUPER_MAGIC: u64 = 0x794c_7630;
    const STATX_BASIC_STATS: u32 = 0x0000_07ff;
    const STATX_MNT_ID: u32 = 0x0000_1000;
    const STATX_MNT_ID_UNIQUE: u32 = 0x0000_4000;

    /// Linux UAPI `struct statx_timestamp` (`include/uapi/linux/stat.h`).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LinuxStatxTimestamp {
        tv_sec: i64,
        tv_nsec: u32,
        __reserved: i32,
    }

    /// Linux UAPI `struct statx` (`include/uapi/linux/stat.h`).
    ///
    /// Defined explicitly rather than relying on `libc::statx` so this compiles
    /// identically across glibc and all musl targets regardless of `musl_v1_2_3`
    /// build-script detection.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct LinuxStatx {
        pub(super) stx_mask: u32,
        stx_blksize: u32,
        stx_attributes: u64,
        stx_nlink: u32,
        stx_uid: u32,
        stx_gid: u32,
        stx_mode: u16,
        __spare0: [u16; 1],
        stx_ino: u64,
        stx_size: u64,
        stx_blocks: u64,
        stx_attributes_mask: u64,
        stx_atime: LinuxStatxTimestamp,
        stx_btime: LinuxStatxTimestamp,
        stx_ctime: LinuxStatxTimestamp,
        stx_mtime: LinuxStatxTimestamp,
        stx_rdev_major: u32,
        stx_rdev_minor: u32,
        pub(super) stx_dev_major: u32,
        pub(super) stx_dev_minor: u32,
        pub(super) stx_mnt_id: u64,
        stx_dio_mem_align: u32,
        stx_dio_offset_align: u32,
        stx_subvol: u64,
        stx_atomic_write_unit_min: u32,
        stx_atomic_write_unit_max: u32,
        stx_atomic_write_segments_max: u32,
        stx_dio_read_offset_align: u32,
        __spare3: [u64; 9],
    }

    const _: () = {
        assert!(std::mem::size_of::<LinuxStatx>() == 256);
        assert!(std::mem::offset_of!(LinuxStatx, stx_dev_major) == 136);
        assert!(std::mem::offset_of!(LinuxStatx, stx_dev_minor) == 140);
        assert!(std::mem::offset_of!(LinuxStatx, stx_mnt_id) == 144);
    };

    pub(super) fn is_overlayfs_root(path: &Path) -> bool {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c_path` is a valid NUL-terminated path and `st` points to a
        // properly aligned `libc::statfs` buffer.
        let rc = unsafe { libc::statfs(c_path.as_ptr(), &mut st) };
        rc == 0 && (st.f_type as u64) == OVERLAYFS_SUPER_MAGIC
    }

    fn statx_query(c_path: &CString, mask: u32) -> Option<LinuxStatx> {
        let mut buf: LinuxStatx = unsafe { std::mem::zeroed() };
        // SAFETY: `SYS_statx` takes `(dirfd, pathname, flags, mask, statxbuf)`.
        // `c_path` is NUL-terminated and `buf` is a 256-byte UAPI `struct statx`.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_statx,
                libc::AT_FDCWD as libc::c_long,
                c_path.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW as libc::c_long,
                mask as libc::c_ulong,
                &mut buf as *mut LinuxStatx,
            )
        };
        if rc == 0 { Some(buf) } else { None }
    }

    pub(super) fn path_mount_id(path: &Path) -> Option<KernelMountId> {
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        if let Some(stx) = statx_query(&c_path, STATX_BASIC_STATS | STATX_MNT_ID_UNIQUE)
            && (stx.stx_mask & STATX_MNT_ID_UNIQUE) != 0
        {
            return Some(KernelMountId::Unique(stx.stx_mnt_id));
        }
        if let Some(stx) = statx_query(&c_path, STATX_BASIC_STATS | STATX_MNT_ID)
            && (stx.stx_mask & STATX_MNT_ID) != 0
        {
            return Some(KernelMountId::Legacy(stx.stx_mnt_id as u32));
        }
        None
    }
}

impl MountBoundaryInspector for LinuxKernelMountInspector {
    fn is_overlayfs_root(&self, canon_root: &Path) -> bool {
        #[cfg(target_os = "linux")]
        {
            linux_sys::is_overlayfs_root(canon_root)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = canon_root;
            false
        }
    }

    fn path_mount_id(&self, path: &Path) -> Option<KernelMountId> {
        #[cfg(target_os = "linux")]
        {
            linux_sys::path_mount_id(path)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = path;
            None
        }
    }
}

/// Returns a sanitized, non-path diagnostic summary for mount-crossing refusals.
pub(super) fn mount_boundary_diagnostic(root: &Path, target: &Path) -> String {
    let inspector = LinuxKernelMountInspector;
    let overlayfs = inspector.is_overlayfs_root(root);
    let root_mnt = inspector.path_mount_id(root);
    let target_mnt = inspector.path_mount_id(target);
    let same_mount = root_mnt.is_some() && root_mnt == target_mnt;
    format!(
        "overlayfs_root={overlayfs} root_mnt_id_present={} target_mnt_id_present={} root_target_same_mnt={same_mount}",
        root_mnt.is_some(),
        target_mnt.is_some(),
    )
}

/// Production [`RunnerBackendDriver`] wrapping [`LocalScratchDriver`] with
/// Linux OverlayFS kernel mount-ID verification on `mount_crossing` refusals.
pub(super) type OverlayFsAwareLocalScratchDriver =
    OverlayFsAwareScratchDriver<LocalScratchDriver, LinuxKernelMountInspector>;

impl OverlayFsAwareLocalScratchDriver {
    pub(super) fn new(authorized_scratch_roots: Vec<PathBuf>) -> Result<Self, DactylError> {
        let inner = LocalScratchDriver::new(authorized_scratch_roots)?;
        let roots = inner.authorized_scratch_roots().to_vec();
        Ok(Self {
            inner,
            authorized_scratch_roots: roots,
            mount_inspector: LinuxKernelMountInspector,
        })
    }
}

/// Generic driver wrapper parameterized over inner driver and mount inspector
/// for deterministic cross-platform unit testing.
pub(super) struct OverlayFsAwareScratchDriver<D, M> {
    inner: D,
    authorized_scratch_roots: Vec<PathBuf>,
    mount_inspector: M,
}

impl<D, M> OverlayFsAwareScratchDriver<D, M>
where
    D: RunnerBackendDriver,
    M: MountBoundaryInspector,
{
    #[cfg(test)]
    fn with_inspector(
        inner: D,
        authorized_scratch_roots: Vec<PathBuf>,
        mount_inspector: M,
    ) -> Self {
        let canonical = authorized_scratch_roots
            .into_iter()
            .filter_map(|p| fs::canonicalize(p).ok())
            .collect();
        Self {
            inner,
            authorized_scratch_roots: canonical,
            mount_inspector,
        }
    }

    fn is_mount_crossing_refusal(fault: &CleanupDriverFault) -> bool {
        matches!(
            fault,
            CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code,
                ..
            } if reason_code == "mount_crossing"
        )
    }

    fn mount_crossing_refusal(detail: &str) -> CleanupDriverFault {
        CleanupDriverFault::Refused {
            outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
            reason_code: "mount_crossing".to_owned(),
            detail: detail.to_owned(),
        }
    }

    fn require_same_mount(
        &self,
        root_mount_id: KernelMountId,
        path: &Path,
        detail: &str,
    ) -> Result<(), CleanupDriverFault> {
        match self.mount_inspector.path_mount_id(path) {
            Some(entry_mount_id) if entry_mount_id == root_mount_id => Ok(()),
            _ => Err(Self::mount_crossing_refusal(detail)),
        }
    }

    fn resolve_and_guard_target_overlayfs(
        &self,
        target: &CleanupTarget,
        original_fault: CleanupDriverFault,
    ) -> Result<(PathBuf, KernelMountId, PathBuf), CleanupDriverFault> {
        let Some(ref raw_root) = target.authorized_root else {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "missing_authorized_root".to_owned(),
                detail: "LocalScratchFs target missing authorized_root".to_owned(),
            });
        };
        let raw_root_path = Path::new(raw_root);
        let raw_target_path = Path::new(&target.target_id);
        if !raw_root_path.is_absolute() || !raw_target_path.is_absolute() {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "relative_path_refused".to_owned(),
                detail: "target_id and authorized_root must be absolute paths".to_owned(),
            });
        }
        for comp in raw_target_path.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(CleanupDriverFault::Refused {
                    outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                    reason_code: "parent_dir_traversal".to_owned(),
                    detail: "target path contains forbidden '..' traversal component".to_owned(),
                });
            }
            if let Component::Normal(os_name) = comp
                && os_name == ".git"
            {
                return Err(CleanupDriverFault::Refused {
                    outcome: CleanupEffectOutcome::RefusedProtectedRetention,
                    reason_code: "git_metadata_protected".to_owned(),
                    detail: "refusing cleanup of .git metadata path".to_owned(),
                });
            }
        }
        for comp in raw_root_path.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(CleanupDriverFault::Refused {
                    outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                    reason_code: "parent_dir_traversal".to_owned(),
                    detail: "authorized_root contains forbidden '..' component".to_owned(),
                });
            }
        }

        let canon_root =
            fs::canonicalize(raw_root_path).map_err(|_| CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "unauthorized_scratch_root".to_owned(),
                detail: "authorized_root does not exist or cannot be canonicalized".to_owned(),
            })?;
        if !self
            .authorized_scratch_roots
            .iter()
            .any(|r| r == &canon_root)
        {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "unauthorized_scratch_root".to_owned(),
                detail: "target authorized_root is not in LocalScratchDriver allowlist".to_owned(),
            });
        }

        // Only handle the OverlayFS st_dev quirk when the authorized root is
        // genuinely Linux OverlayFS AND the kernel supplies a concrete mount ID.
        if !self.mount_inspector.is_overlayfs_root(&canon_root) {
            return Err(original_fault);
        }
        let Some(root_mount_id) = self.mount_inspector.path_mount_id(&canon_root) else {
            return Err(original_fault);
        };

        let rel = raw_target_path
            .strip_prefix(&canon_root)
            .or_else(|_| raw_target_path.strip_prefix(raw_root_path))
            .map_err(|_| CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "path_outside_authorized_root".to_owned(),
                detail: "target path is outside authorized_root".to_owned(),
            })?;

        if rel.as_os_str().is_empty() {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "cannot_delete_scratch_root_itself".to_owned(),
                detail: "refusing to delete authorized_root directory itself".to_owned(),
            });
        }

        let mut cursor = canon_root.clone();
        let rel_components: Vec<Component<'_>> = rel.components().collect();
        for (idx, comp) in rel_components.iter().enumerate() {
            match comp {
                Component::Normal(seg) => {
                    if *seg == ".git" {
                        return Err(CleanupDriverFault::Refused {
                            outcome: CleanupEffectOutcome::RefusedProtectedRetention,
                            reason_code: "git_metadata_protected".to_owned(),
                            detail: "refusing cleanup inside or targeting .git".to_owned(),
                        });
                    }
                    cursor.push(seg);
                    match fs::symlink_metadata(&cursor) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() {
                                return Err(CleanupDriverFault::Refused {
                                    outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                                    reason_code: "symlink_escape".to_owned(),
                                    detail: "symlink encountered along scratch target path"
                                        .to_owned(),
                                });
                            }
                            self.require_same_mount(
                                root_mount_id,
                                &cursor,
                                "target crosses filesystem mount boundary",
                            )?;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                            if idx + 1 == rel_components.len() {
                                return Ok((canon_root, root_mount_id, cursor));
                            }
                            let joined = canon_root.join(rel);
                            return Ok((canon_root, root_mount_id, joined));
                        }
                        Err(err) => {
                            return Err(CleanupDriverFault::Failed {
                                reason_code: "scratch_stat_failed".to_owned(),
                                detail: format!("failed to inspect scratch path: {err}"),
                            });
                        }
                    }
                }
                Component::CurDir => {}
                _ => {
                    return Err(CleanupDriverFault::Refused {
                        outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                        reason_code: "invalid_path_component".to_owned(),
                        detail: "unexpected path component inside scratch root".to_owned(),
                    });
                }
            }
        }
        Ok((canon_root, root_mount_id, cursor))
    }

    fn verify_sidecar_and_locks(
        &self,
        root_mount_id: KernelMountId,
        target_path: &Path,
        target: &CleanupTarget,
    ) -> Result<(), CleanupDriverFault> {
        let meta = fs::symlink_metadata(target_path).map_err(|e| CleanupDriverFault::Failed {
            reason_code: "scratch_stat_failed".to_owned(),
            detail: format!("failed to stat scratch target: {e}"),
        })?;
        let (lock_path, sidecar_path) = if meta.is_dir() {
            (
                target_path.join(SCRATCH_ACTIVE_LOCK_FILE),
                target_path.join(SCRATCH_OWNERSHIP_SIDECAR),
            )
        } else {
            let parent = target_path.parent().unwrap_or(target_path);
            let file_name = target_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("target");
            (
                parent.join(format!("{file_name}{SCRATCH_ACTIVE_LOCK_FILE}")),
                parent.join(SCRATCH_OWNERSHIP_SIDECAR),
            )
        };

        if fs::symlink_metadata(&lock_path).is_ok() {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedActiveLock,
                reason_code: "active_lock_present".to_owned(),
                detail: "active scratch lock file present; refusing deletion".to_owned(),
            });
        }

        let sidecar_meta =
            fs::symlink_metadata(&sidecar_path).map_err(|_| CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedOwnershipMismatch,
                reason_code: "ownership_sidecar_missing".to_owned(),
                detail: "required .dactyl-ownership.json sidecar is missing".to_owned(),
            })?;
        if sidecar_meta.file_type().is_symlink() || !sidecar_meta.is_file() {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "symlink_escape".to_owned(),
                detail: "ownership sidecar must be a regular non-symlink file".to_owned(),
            });
        }
        self.require_same_mount(
            root_mount_id,
            &sidecar_path,
            "ownership sidecar crosses filesystem mount boundary",
        )?;

        let raw = fs::read(&sidecar_path).map_err(|_| CleanupDriverFault::Refused {
            outcome: CleanupEffectOutcome::RefusedOwnershipMismatch,
            reason_code: "ownership_sidecar_unreadable".to_owned(),
            detail: "failed to read ownership sidecar".to_owned(),
        })?;
        let observed_tag: OwnershipTag =
            serde_json::from_slice(&raw).map_err(|_| CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedOwnershipMismatch,
                reason_code: "ownership_sidecar_malformed".to_owned(),
                detail: "ownership sidecar JSON was malformed".to_owned(),
            })?;
        if observed_tag.owner_scope != ResourceOwnerScope::TaskExclusive {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedSharedOrExternal,
                reason_code: "sidecar_non_exclusive_scope".to_owned(),
                detail: "sidecar owner_scope is not task_exclusive".to_owned(),
            });
        }
        if observed_tag.retention_class == RetentionClass::DurableEvidence {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedProtectedRetention,
                reason_code: "durable_evidence_protected".to_owned(),
                detail: "sidecar marks durable_evidence retention class".to_owned(),
            });
        }
        if observed_tag != target.ownership {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedOwnershipMismatch,
                reason_code: "ownership_sidecar_mismatch".to_owned(),
                detail: "ownership sidecar did not match expected target ownership tag".to_owned(),
            });
        }
        Ok(())
    }

    fn scan_subtree_and_guard_overlayfs(
        &self,
        root_mount_id: KernelMountId,
        target_path: &Path,
    ) -> Result<(u64, u64, u64), CleanupDriverFault> {
        let mut seen_inodes: HashSet<(u64, u64)> = HashSet::new();
        let mut physical_bytes: u64 = 0;
        let mut logical_bytes: u64 = 0;
        let mut entry_count: u64 = 0;
        let mut stack: Vec<PathBuf> = vec![target_path.to_path_buf()];

        while let Some(current) = stack.pop() {
            let meta = fs::symlink_metadata(&current).map_err(|e| CleanupDriverFault::Failed {
                reason_code: "scratch_scan_failed".to_owned(),
                detail: format!("failed to stat scratch entry: {e}"),
            })?;
            self.require_same_mount(
                root_mount_id,
                &current,
                "scratch subtree crosses filesystem mount boundary",
            )?;
            if let Some(name) = current.file_name().and_then(|n| n.to_str()) {
                if name == ".git" {
                    return Err(CleanupDriverFault::Refused {
                        outcome: CleanupEffectOutcome::RefusedProtectedRetention,
                        reason_code: "git_metadata_protected".to_owned(),
                        detail: "scratch subtree contains protected .git metadata".to_owned(),
                    });
                }
                if name == SCRATCH_ACTIVE_LOCK_FILE {
                    return Err(CleanupDriverFault::Refused {
                        outcome: CleanupEffectOutcome::RefusedActiveLock,
                        reason_code: "active_lock_present".to_owned(),
                        detail: "active scratch lock found inside target subtree".to_owned(),
                    });
                }
            }

            entry_count = entry_count.saturating_add(1);
            let is_symlink = meta.file_type().is_symlink();
            let count_bytes = match metadata_dev_ino(&meta) {
                Some(key) => seen_inodes.insert(key),
                None => true,
            };
            if count_bytes {
                physical_bytes = physical_bytes.saturating_add(metadata_physical_bytes(&meta));
                if meta.is_file() {
                    logical_bytes = logical_bytes.saturating_add(meta.len());
                }
            }

            if !is_symlink && meta.is_dir() {
                let entries = fs::read_dir(&current).map_err(|e| CleanupDriverFault::Failed {
                    reason_code: "scratch_scan_failed".to_owned(),
                    detail: format!("failed to read scratch directory: {e}"),
                })?;
                for entry in entries {
                    let entry = entry.map_err(|e| CleanupDriverFault::Failed {
                        reason_code: "scratch_scan_failed".to_owned(),
                        detail: format!("failed to read directory entry: {e}"),
                    })?;
                    stack.push(entry.path());
                }
            }
        }
        Ok((physical_bytes, logical_bytes, entry_count))
    }

    fn safe_remove_tree_overlayfs(
        &self,
        root_mount_id: KernelMountId,
        target_path: &Path,
    ) -> Result<(), CleanupDriverFault> {
        let meta = match fs::symlink_metadata(target_path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(CleanupDriverFault::Failed {
                    reason_code: "scratch_delete_failed".to_owned(),
                    detail: format!("failed to stat target before delete: {e}"),
                });
            }
        };
        if meta.file_type().is_symlink() {
            return Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "symlink_escape".to_owned(),
                detail: "refusing to delete symlink target".to_owned(),
            });
        }
        self.require_same_mount(
            root_mount_id,
            target_path,
            "refusing delete across filesystem mount boundary",
        )?;
        if !meta.is_dir() {
            fs::remove_file(target_path).map_err(|e| CleanupDriverFault::Failed {
                reason_code: "scratch_delete_failed".to_owned(),
                detail: format!("failed to remove scratch file: {e}"),
            })?;
            return Ok(());
        }

        // Depth-first post-order traversal without ever following symlinks,
        // re-verifying kernel mount identity before touching each child.
        let mut dirs_to_visit: Vec<PathBuf> = vec![target_path.to_path_buf()];
        let mut dirs_to_remove: Vec<PathBuf> = Vec::new();
        while let Some(dir) = dirs_to_visit.pop() {
            dirs_to_remove.push(dir.clone());
            let entries = fs::read_dir(&dir).map_err(|e| CleanupDriverFault::Failed {
                reason_code: "scratch_delete_failed".to_owned(),
                detail: format!("failed to enumerate scratch directory: {e}"),
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| CleanupDriverFault::Failed {
                    reason_code: "scratch_delete_failed".to_owned(),
                    detail: format!("failed to read scratch entry: {e}"),
                })?;
                let path = entry.path();
                let child_meta =
                    fs::symlink_metadata(&path).map_err(|e| CleanupDriverFault::Failed {
                        reason_code: "scratch_delete_failed".to_owned(),
                        detail: format!("failed to stat child entry: {e}"),
                    })?;
                self.require_same_mount(
                    root_mount_id,
                    &path,
                    "mount crossing detected during scratch deletion",
                )?;
                if child_meta.file_type().is_symlink() || !child_meta.is_dir() {
                    fs::remove_file(&path).map_err(|e| CleanupDriverFault::Failed {
                        reason_code: "scratch_delete_failed".to_owned(),
                        detail: format!("failed to remove child file: {e}"),
                    })?;
                } else {
                    dirs_to_visit.push(path);
                }
            }
        }
        while let Some(dir) = dirs_to_remove.pop() {
            fs::remove_dir(&dir).map_err(|e| CleanupDriverFault::Failed {
                reason_code: "scratch_delete_failed".to_owned(),
                detail: format!("failed to remove scratch directory: {e}"),
            })?;
        }
        Ok(())
    }

    fn inspect_target_overlayfs(
        &self,
        target: &CleanupTarget,
        original_fault: CleanupDriverFault,
    ) -> Result<ObservedResourceState, CleanupDriverFault> {
        let (_canon_root, root_mount_id, resolved) =
            self.resolve_and_guard_target_overlayfs(target, original_fault)?;
        match fs::symlink_metadata(&resolved) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ObservedResourceState {
                    exists: false,
                    running: None,
                    physical_bytes: Some(0),
                    logical_bytes: Some(0),
                    entry_count: Some(0),
                    ownership_verified: None,
                    store_scope_observed: Some(RunnerStoreScope::HostFs),
                    mount_summary: None,
                });
            }
            Err(err) => {
                return Err(CleanupDriverFault::Failed {
                    reason_code: "scratch_stat_failed".to_owned(),
                    detail: format!("failed to inspect scratch target: {err}"),
                });
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(CleanupDriverFault::Refused {
                        outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                        reason_code: "symlink_escape".to_owned(),
                        detail: "scratch target is a symlink".to_owned(),
                    });
                }
            }
        }

        self.verify_sidecar_and_locks(root_mount_id, &resolved, target)?;
        let (physical_bytes, logical_bytes, entry_count) =
            self.scan_subtree_and_guard_overlayfs(root_mount_id, &resolved)?;

        Ok(ObservedResourceState {
            exists: true,
            running: None,
            physical_bytes: Some(physical_bytes),
            logical_bytes: Some(logical_bytes),
            entry_count: Some(entry_count),
            ownership_verified: Some(true),
            store_scope_observed: Some(RunnerStoreScope::HostFs),
            mount_summary: None,
        })
    }

    fn delete_target_overlayfs(
        &self,
        target: &CleanupTarget,
        pre_state: &ObservedResourceState,
        original_fault: CleanupDriverFault,
    ) -> Result<ReclaimedBytesReport, CleanupDriverFault> {
        let (_canon_root, root_mount_id, resolved) =
            self.resolve_and_guard_target_overlayfs(target, original_fault)?;
        if fs::symlink_metadata(&resolved).is_err() {
            return Ok(ReclaimedBytesReport::zero_no_change(Some(
                "scratch target absent before delete".to_owned(),
            )));
        }
        self.verify_sidecar_and_locks(root_mount_id, &resolved, target)?;
        let (physical_bytes, logical_bytes, _) =
            self.scan_subtree_and_guard_overlayfs(root_mount_id, &resolved)?;
        self.safe_remove_tree_overlayfs(root_mount_id, &resolved)?;
        let verified_physical = pre_state
            .physical_bytes
            .unwrap_or(physical_bytes)
            .max(physical_bytes);
        let verified_logical = pre_state
            .logical_bytes
            .unwrap_or(logical_bytes)
            .max(logical_bytes);
        Ok(ReclaimedBytesReport::host_verified(
            verified_physical,
            Some(verified_logical),
            Some("host overlayfs scratch tree deleted; statx mount ID verified".to_owned()),
        ))
    }
}

impl<D, M> RunnerBackendDriver for OverlayFsAwareScratchDriver<D, M>
where
    D: RunnerBackendDriver,
    M: MountBoundaryInspector,
{
    fn backend_kind(&self) -> RunnerBackendKind {
        self.inner.backend_kind()
    }

    fn inspect_target(
        &self,
        target: &CleanupTarget,
    ) -> Result<ObservedResourceState, CleanupDriverFault> {
        match self.inner.inspect_target(target) {
            Ok(state) => Ok(state),
            Err(fault) if Self::is_mount_crossing_refusal(&fault) => {
                self.inspect_target_overlayfs(target, fault)
            }
            Err(fault) => Err(fault),
        }
    }

    fn stop_target(
        &self,
        target: &CleanupTarget,
        timeout_secs: u64,
    ) -> Result<bool, CleanupDriverFault> {
        self.inner.stop_target(target, timeout_secs)
    }

    fn delete_target(
        &self,
        target: &CleanupTarget,
        pre_state: &ObservedResourceState,
    ) -> Result<ReclaimedBytesReport, CleanupDriverFault> {
        match self.inner.delete_target(target, pre_state) {
            Ok(report) => Ok(report),
            Err(fault) if Self::is_mount_crossing_refusal(&fault) => {
                self.delete_target_overlayfs(target, pre_state, fault)
            }
            Err(fault) => Err(fault),
        }
    }

    fn check_storage_headroom(
        &self,
        target: &CleanupTarget,
    ) -> Result<RunnerHeadroomStatus, DactylError> {
        self.inner.check_storage_headroom(target)
    }
}

#[cfg(unix)]
fn metadata_dev_ino(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn metadata_dev_ino(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn metadata_physical_bytes(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn metadata_physical_bytes(meta: &fs::Metadata) -> u64 {
    meta.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memoria_core::data_handler::{
        RunnerCleanupRequest, retire_owned_resource, write_scratch_ownership_sidecar,
    };
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MountCrossingInnerDriver {
        /// Once the target is deleted, post-delete readback should observe
        /// `exists: false` just like `LocalScratchDriver::inspect_target`.
        allow_absent_readback: bool,
    }

    impl RunnerBackendDriver for MountCrossingInnerDriver {
        fn backend_kind(&self) -> RunnerBackendKind {
            RunnerBackendKind::LocalScratchFs
        }

        fn inspect_target(
            &self,
            target: &CleanupTarget,
        ) -> Result<ObservedResourceState, CleanupDriverFault> {
            if self.allow_absent_readback && !Path::new(&target.target_id).exists() {
                return Ok(ObservedResourceState {
                    exists: false,
                    running: None,
                    physical_bytes: Some(0),
                    logical_bytes: Some(0),
                    entry_count: Some(0),
                    ownership_verified: None,
                    store_scope_observed: Some(RunnerStoreScope::HostFs),
                    mount_summary: None,
                });
            }
            Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "mount_crossing".to_owned(),
                detail: "simulated overlayfs st_dev mismatch".to_owned(),
            })
        }

        fn stop_target(
            &self,
            _target: &CleanupTarget,
            _timeout_secs: u64,
        ) -> Result<bool, CleanupDriverFault> {
            Ok(true)
        }

        fn delete_target(
            &self,
            _target: &CleanupTarget,
            _pre_state: &ObservedResourceState,
        ) -> Result<ReclaimedBytesReport, CleanupDriverFault> {
            Err(CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "mount_crossing".to_owned(),
                detail: "simulated overlayfs st_dev mismatch".to_owned(),
            })
        }

        fn check_storage_headroom(
            &self,
            _target: &CleanupTarget,
        ) -> Result<RunnerHeadroomStatus, DactylError> {
            Ok(RunnerHeadroomStatus {
                backend: RunnerBackendKind::LocalScratchFs,
                store_scope: RunnerStoreScope::HostFs,
                measurement_truth:
                    memoria_core::data_handler::ReclaimMeasurementTruth::UnmeasurableOrUnsupported,
                available_bytes: None,
                total_bytes: None,
                used_bytes: None,
                detail: None,
            })
        }
    }

    struct StubMountInspector {
        overlayfs: bool,
        default_mount_id: Option<KernelMountId>,
        overrides: Mutex<HashMap<PathBuf, Option<KernelMountId>>>,
    }

    impl StubMountInspector {
        fn overlayfs_uniform(id: KernelMountId) -> Self {
            Self {
                overlayfs: true,
                default_mount_id: Some(id),
                overrides: Mutex::new(HashMap::new()),
            }
        }

        fn set_override(&self, path: &Path, id: Option<KernelMountId>) {
            let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            self.overrides.lock().unwrap().insert(key, id);
        }
    }

    impl MountBoundaryInspector for StubMountInspector {
        fn is_overlayfs_root(&self, _canon_root: &Path) -> bool {
            self.overlayfs
        }

        fn path_mount_id(&self, path: &Path) -> Option<KernelMountId> {
            let overrides = self.overrides.lock().unwrap();
            if let Some(found) = overrides.get(path) {
                return *found;
            }
            if let Ok(canon) = fs::canonicalize(path)
                && let Some(found) = overrides.get(&canon)
            {
                return *found;
            }
            self.default_mount_id
        }
    }

    fn sample_tag() -> OwnershipTag {
        OwnershipTag {
            repo_id: "repo-2396".to_owned(),
            task_id: "bugs-2396".to_owned(),
            agent_id: "agent-test".to_owned(),
            lease_id: "lease-2396".to_owned(),
            run_id: "run-2396".to_owned(),
            owner_scope: ResourceOwnerScope::TaskExclusive,
            retention_class: RetentionClass::BuildCache,
        }
    }

    fn cleanup_request(root: &Path, target: &Path, tag: OwnershipTag) -> RunnerCleanupRequest {
        RunnerCleanupRequest::new(
            CleanupTarget {
                backend: RunnerBackendKind::LocalScratchFs,
                store_scope: RunnerStoreScope::HostFs,
                target_kind: memoria_core::data_handler::CleanupTargetKind::ScratchDirectory,
                target_id: target.to_string_lossy().into_owned(),
                ownership: tag,
                authorized_root: Some(root.to_string_lossy().into_owned()),
            },
            "workspace.gc.repo-2396",
            "nonce-1",
            "attempt-1",
            "decapod.workspace_gc",
            "policy:decapod.workspace_gc.v1",
            "2026-12-16T00:00:00Z",
            "decapod:test",
        )
    }

    #[test]
    fn overlayfs_uniform_kernel_mount_id_retires_owned_scratch_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-ok");
        fs::create_dir_all(target.join("nested")).unwrap();
        fs::write(target.join("worker-output"), b"owned bytes").unwrap();
        fs::write(target.join("nested/artifact.rlib"), b"nested bytes").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            StubMountInspector::overlayfs_uniform(KernelMountId::Unique(2_150_406_798)),
        );
        let receipt = retire_owned_resource(&driver, &cleanup_request(&root, &target, tag))
            .expect("retirement must seal receipt");
        assert_eq!(receipt.outcome, CleanupEffectOutcome::CompletedVerified);
        assert!(receipt.independent_readback_performed);
        assert!(!target.exists(), "owned overlayfs scratch must be removed");
        assert!(root.exists(), "authorized scratch parent must remain");
    }

    #[test]
    fn overlayfs_refuses_bind_mounted_file_with_distinct_mount_id() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-bind-file");
        fs::create_dir_all(&target).unwrap();
        let bind_file = target.join("bind-file");
        fs::write(&bind_file, b"external file").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let inspector = StubMountInspector::overlayfs_uniform(KernelMountId::Unique(2_150_406_798));
        inspector.set_override(&bind_file, Some(KernelMountId::Unique(2_150_406_811)));
        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            inspector,
        );
        let receipt =
            retire_owned_resource(&driver, &cleanup_request(&root, &target, tag)).unwrap();
        assert_eq!(
            receipt.outcome,
            CleanupEffectOutcome::RefusedPathBoundaryViolation
        );
        assert_eq!(receipt.reason_code.as_deref(), Some("mount_crossing"));
        assert!(
            bind_file.exists(),
            "bind-mounted file must never be deleted"
        );
    }

    #[test]
    fn overlayfs_refuses_bind_mounted_subdirectory_with_distinct_mount_id() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-bind-dir");
        let bind_dir = target.join("bind-dir");
        fs::create_dir_all(&bind_dir).unwrap();
        fs::write(bind_dir.join("precious.txt"), b"external").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let inspector = StubMountInspector::overlayfs_uniform(KernelMountId::Unique(2_150_406_798));
        inspector.set_override(&bind_dir, Some(KernelMountId::Unique(2_150_406_824)));
        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            inspector,
        );
        let receipt =
            retire_owned_resource(&driver, &cleanup_request(&root, &target, tag)).unwrap();
        assert_eq!(
            receipt.outcome,
            CleanupEffectOutcome::RefusedPathBoundaryViolation
        );
        assert_eq!(receipt.reason_code.as_deref(), Some("mount_crossing"));
        assert!(bind_dir.join("precious.txt").exists());
    }

    #[test]
    fn non_overlayfs_root_never_overrides_mount_crossing_refusal() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-ext4");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("worker-output"), b"keep").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            StubMountInspector {
                overlayfs: false,
                default_mount_id: Some(KernelMountId::Unique(100)),
                overrides: Mutex::new(HashMap::new()),
            },
        );
        let receipt =
            retire_owned_resource(&driver, &cleanup_request(&root, &target, tag)).unwrap();
        assert_eq!(
            receipt.outcome,
            CleanupEffectOutcome::RefusedPathBoundaryViolation
        );
        assert_eq!(receipt.reason_code.as_deref(), Some("mount_crossing"));
        assert!(target.join("worker-output").exists());
    }

    #[test]
    fn overlayfs_fails_closed_when_kernel_mount_id_is_unavailable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-no-mnt-id");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("worker-output"), b"keep").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            StubMountInspector {
                overlayfs: true,
                default_mount_id: None,
                overrides: Mutex::new(HashMap::new()),
            },
        );
        let receipt =
            retire_owned_resource(&driver, &cleanup_request(&root, &target, tag)).unwrap();
        assert_eq!(
            receipt.outcome,
            CleanupEffectOutcome::RefusedPathBoundaryViolation
        );
        assert_eq!(receipt.reason_code.as_deref(), Some("mount_crossing"));
        assert!(target.join("worker-output").exists());
    }

    #[test]
    fn overlayfs_preserves_git_lock_ownership_and_sidecar_mount_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        fs::create_dir_all(&root).unwrap();

        // 1. `.git` inside subtree -> RefusedProtectedRetention.
        let git_target = root.join("decapod-rust-target-git");
        fs::create_dir_all(git_target.join(".git")).unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&git_target, &tag).unwrap();
        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            StubMountInspector::overlayfs_uniform(KernelMountId::Legacy(42)),
        );
        let res = retire_owned_resource(&driver, &cleanup_request(&root, &git_target, tag.clone()))
            .unwrap();
        assert_eq!(res.outcome, CleanupEffectOutcome::RefusedProtectedRetention);
        assert!(git_target.join(".git").exists());

        // 2. Active lock -> RefusedActiveLock.
        let lock_target = root.join("decapod-rust-target-lock");
        fs::create_dir_all(&lock_target).unwrap();
        write_scratch_ownership_sidecar(&lock_target, &tag).unwrap();
        fs::write(lock_target.join(SCRATCH_ACTIVE_LOCK_FILE), b"locked").unwrap();
        let res =
            retire_owned_resource(&driver, &cleanup_request(&root, &lock_target, tag.clone()))
                .unwrap();
        assert_eq!(res.outcome, CleanupEffectOutcome::RefusedActiveLock);
        assert!(lock_target.exists());

        // 3. Bind-mounted ownership sidecar -> RefusedPathBoundaryViolation (mount_crossing).
        let sidecar_target = root.join("decapod-rust-target-sidecar-mnt");
        fs::create_dir_all(&sidecar_target).unwrap();
        write_scratch_ownership_sidecar(&sidecar_target, &tag).unwrap();
        let inspector = StubMountInspector::overlayfs_uniform(KernelMountId::Legacy(42));
        inspector.set_override(
            &sidecar_target.join(SCRATCH_OWNERSHIP_SIDECAR),
            Some(KernelMountId::Legacy(99)),
        );
        let sidecar_driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            inspector,
        );
        let res = retire_owned_resource(
            &sidecar_driver,
            &cleanup_request(&root, &sidecar_target, tag),
        )
        .unwrap();
        assert_eq!(
            res.outcome,
            CleanupEffectOutcome::RefusedPathBoundaryViolation
        );
        assert_eq!(res.reason_code.as_deref(), Some("mount_crossing"));
        assert!(sidecar_target.exists());
    }

    #[test]
    fn overlayfs_delete_refuses_toctou_mount_crossing_and_preserves_target() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-toctou");
        fs::create_dir_all(&target).unwrap();
        let child = target.join("worker-output");
        fs::write(&child, b"precious").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let inspector = StubMountInspector::overlayfs_uniform(KernelMountId::Unique(700));
        let driver = OverlayFsAwareScratchDriver::with_inspector(
            MountCrossingInnerDriver {
                allow_absent_readback: true,
            },
            vec![root.clone()],
            inspector,
        );
        let cleanup_target = cleanup_request(&root, &target, tag).target;
        let pre_state = driver
            .inspect_target(&cleanup_target)
            .expect("pre-state inspect should pass while mount IDs match");
        assert!(pre_state.exists);

        // Simulate a bind mount appearing on `child` between inspect and delete.
        driver
            .mount_inspector
            .set_override(&child, Some(KernelMountId::Unique(701)));
        let err = driver
            .delete_target(&cleanup_target, &pre_state)
            .expect_err("delete must refuse TOCTOU mount crossing");
        assert_eq!(
            err,
            CleanupDriverFault::Refused {
                outcome: CleanupEffectOutcome::RefusedPathBoundaryViolation,
                reason_code: "mount_crossing".to_owned(),
                detail: "scratch subtree crosses filesystem mount boundary".to_owned(),
            }
        );
        assert!(child.exists(), "TOCTOU mounted file must remain untouched");
    }

    #[test]
    fn real_local_scratch_driver_retires_ordinary_host_scratch_through_wrapper() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-ordinary");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("worker-output"), b"ordinary").unwrap();
        let tag = sample_tag();
        write_scratch_ownership_sidecar(&target, &tag).unwrap();

        let driver = OverlayFsAwareLocalScratchDriver::new(vec![root.clone()]).unwrap();
        let receipt =
            retire_owned_resource(&driver, &cleanup_request(&root, &target, tag)).unwrap();
        assert_eq!(receipt.outcome, CleanupEffectOutcome::CompletedVerified);
        assert!(receipt.independent_readback_performed);
        assert!(!target.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_statx_reports_consistent_mount_id_across_dirs_and_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("compilation");
        let target = root.join("decapod-rust-target-live");
        fs::create_dir_all(&target).unwrap();
        let file = target.join("worker-output");
        fs::write(&file, b"owned").unwrap();

        let inspector = LinuxKernelMountInspector;
        let root_mnt = inspector
            .path_mount_id(&root)
            .expect("Linux kernel statx must expose STATX_MNT_ID or STATX_MNT_ID_UNIQUE");
        let target_mnt = inspector
            .path_mount_id(&target)
            .expect("target dir must expose mount ID");
        let file_mnt = inspector
            .path_mount_id(&file)
            .expect("regular file must expose mount ID");
        assert_eq!(root_mnt, target_mnt);
        assert_eq!(root_mnt, file_mnt);
    }
}
