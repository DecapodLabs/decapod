//! Central runtime routing helpers for canonical `[repo] backend = "local"` (`<repo>.decapod`
//! Git-native Memoria sidecar state repo + Plane 4 host-local `witnesses.db`), legacy SQLite
//! compatibility detection, and hosted Darkmatter (`cloud`).
//!
//! Resolves 3-way physical backend detection (`Sidecar` | `Sqlite` | `Cloud`), preserves
//! zero-data-loss compatibility for existing unmigrated `.decapod/data/decapod.db` repos
//! until `decapod state migrate`, opens or lazily initializes `<parent>/<repo>.decapod` via
//! `state_migrate::resolve_project_state_target`, attaches `[state].remote_url` when explicitly
//! configured, and ensures Plane 4 `HostWitnessStore` runs strictly isolated without touching
//! `decapod.db`.

#![forbid(unsafe_code)]

use crate::cli::{BackendType, DecapodProjectConfig};
use crate::core::error::DecapodError;
use crate::core::schemas;
use crate::core::sidecar_state::SidecarStateRepo;
use crate::core::state_backend::{ResolvedStateRepoTarget, StateBackendKind, StateRepoConfig};
use crate::core::state_migrate::resolve_project_state_target;
use crate::core::witness_store::{HostWitnessStore, WITNESS_DB_NAME};
use std::path::{Path, PathBuf};

/// Resolve the repository project root corresponding to a store/data root path
/// (typically `<repo>/.decapod/data` or `<repo>`).
pub fn project_root_from_store_root(store_root: &Path) -> PathBuf {
    if store_root.file_name().and_then(|s| s.to_str()) == Some("data")
        && store_root
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            == Some(".decapod")
        && let Some(project) = store_root.parent().and_then(|p| p.parent())
    {
        return project.to_path_buf();
    }
    if store_root.join(".decapod").is_dir() || store_root.join(".git").exists() {
        return store_root.to_path_buf();
    }
    find_bounded_decapod_project_root(store_root).unwrap_or_else(|| store_root.to_path_buf())
}

/// Walk upward from `start` to locate an enclosing `.decapod/config.toml` without ever
/// crossing a `.git` repository boundary or matching an unrelated ancestor `.decapod/`
/// directory that lacks `config.toml`.
pub(crate) fn find_bounded_decapod_project_root(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    loop {
        if cur.join(".decapod").join("config.toml").is_file() {
            return Some(cur);
        }
        // Never escape past a Git repository boundary into an unrelated ancestor directory.
        if cur.join(".git").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn canonical_project_and_main_roots(project_root: &Path) -> (PathBuf, PathBuf) {
    let project = project_root.to_path_buf();
    let main_root =
        crate::core::workspace::get_main_repo_root(&project).unwrap_or_else(|_| project.clone());
    (project, main_root)
}

fn file_present_or_permission_denied(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file(),
        // Never mask EACCES on `.decapod/data/decapod.db` as file absence, which
        // would silently misclassify an unreadable legacy SQLite repo as Sidecar (#2881).
        Err(err) => err.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

fn has_file_in_project_or_main(project: &Path, main_root: &Path, rel: &str) -> bool {
    file_present_or_permission_denied(&project.join(rel))
        || (main_root != project && file_present_or_permission_denied(&main_root.join(rel)))
}

fn sidecar_repo_initialized_for_project(project: &Path, state_cfg: &StateRepoConfig) -> bool {
    resolve_project_state_target(project, state_cfg)
        .ok()
        .is_some_and(|target| {
            memoria_core::git_transport::is_git_repository(&target.local_state_dir)
        })
}

fn is_linked_candidate_worktree(project: &Path, main_root: &Path) -> bool {
    let canon_project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let canon_main = main_root
        .canonicalize()
        .unwrap_or_else(|_| main_root.to_path_buf());
    canon_project != canon_main
        || crate::core::workspace::is_canonical_decapod_workspace_path(&canon_project)
}

/// Return `true` when `project_root` is an existing unmigrated repository carrying a
/// pre-migration `.decapod/data/decapod.db` on disk with NO `[state] backend = "sidecar"`,
/// NO `migration_receipt.json`, and NO initialized `<parent>/<project>.decapod`.
pub fn has_legacy_unmigrated_sqlite_db(project_root: &Path) -> bool {
    let (project, main_root) = canonical_project_and_main_roots(project_root);
    let local_cfg = DecapodProjectConfig::load(&project).ok();
    let accepted_cfg = crate::core::db_maintenance::resolve_accepted_project_config(&project)
        .ok()
        .map(|(_main, cfg, _)| cfg);

    if local_cfg
        .as_ref()
        .is_some_and(|c| c.state.backend == Some(StateBackendKind::Sidecar))
        || accepted_cfg
            .as_ref()
            .is_some_and(|c| c.state.backend == Some(StateBackendKind::Sidecar))
    {
        return false;
    }

    if crate::core::state_migrate::has_migration_receipt(&project)
        || (main_root != project && crate::core::state_migrate::has_migration_receipt(&main_root))
    {
        return false;
    }

    let db_rel = format!(".decapod/data/{}", schemas::LOCAL_DB_NAME);
    // Cold-interrupted migration guard: a partially seeded `<parent>/<project>.decapod`
    // created before crash/completion MUST NEVER flip the repository into active sidecar
    // mode ahead of verified migration receipt + atomic config cutover.
    if (crate::core::state_migrate::has_migration_checkpoint(&project)
        || (main_root != project
            && crate::core::state_migrate::has_migration_checkpoint(&main_root)))
        && has_file_in_project_or_main(&project, &main_root, &db_rel)
    {
        return true;
    }

    let state_cfg = local_cfg
        .as_ref()
        .or(accepted_cfg.as_ref())
        .map(|c| c.state.clone())
        .unwrap_or_default();
    if sidecar_repo_initialized_for_project(&project, &state_cfg) {
        return false;
    }

    has_file_in_project_or_main(&project, &main_root, &db_rel)
}

/// Resolve the effective 3-way logical backend (`Local`, `Cloud`, or `Sqlite`)
/// for a project root.
///
/// Enforces fail-closed non-downgrade when the accepted base branch selects `Cloud`,
/// or when an isolated candidate worktree tries to downgrade an accepted sidecar base
/// to `Sqlite`.
pub fn effective_backend_for_project(project_root: &Path) -> BackendType {
    let (project, main_root) = canonical_project_and_main_roots(project_root);
    let accepted_cfg = crate::core::db_maintenance::resolve_accepted_project_config(&project)
        .ok()
        .map(|(_main, cfg, _)| cfg);
    let local_cfg = DecapodProjectConfig::load(&project).ok();

    if accepted_cfg
        .as_ref()
        .is_some_and(|c| c.repo.effective_backend().is_cloud())
    {
        return BackendType::Cloud;
    }

    if let Some(cfg) = local_cfg.as_ref() {
        let local_backend = cfg.repo.effective_backend();
        if local_backend.is_cloud() {
            return BackendType::Cloud;
        }
        if local_backend.is_sqlite() {
            let accepted_sidecar = accepted_cfg
                .as_ref()
                .is_some_and(|c| c.state.backend == Some(StateBackendKind::Sidecar));
            if accepted_sidecar && is_linked_candidate_worktree(&project, &main_root) {
                return BackendType::Local;
            }
            return BackendType::Sqlite;
        }
        return BackendType::Local;
    }

    accepted_cfg
        .map(|c| c.repo.effective_backend())
        .unwrap_or(BackendType::Local)
}

/// Resolve the active physical runtime backend (`Sidecar`, `Sqlite`, or `Cloud`) for
/// `project_root`, implementing zero-data-loss legacy SQLite detection for existing
/// unmigrated `[repo].backend = "local"` repositories:
///
/// - Hosted `darkmatter`/`cloud` (local or accepted base) -> `StateBackendKind::Cloud`.
/// - Explicit `[repo].backend = "sqlite"` or `[state].backend = "sqlite"` -> `StateBackendKind::Sqlite`
///   (unless an isolated candidate worktree attempts to downgrade an accepted `Sidecar` base).
/// - Explicit `[state].backend = "sidecar"` -> `StateBackendKind::Sidecar`.
/// - Canonical `[repo].backend = "local"` (or omitted):
///   - If `migration_receipt.json` exists OR `<parent>/<project>.decapod` is initialized -> `Sidecar`.
///   - Else if an existing pre-migration `.decapod/data/decapod.db` exists on disk -> `Sqlite`
///     (safe legacy compatibility mode until `decapod state migrate`).
///   - Else if `.decapod/config.toml` exists -> `Sidecar` (zero `decapod.db` created).
///   - Else (uninitialized bare scratch/unit-test directory) -> `Sqlite`.
pub fn effective_state_backend_for_project(project_root: &Path) -> StateBackendKind {
    let (project, main_root) = canonical_project_and_main_roots(project_root);
    let accepted_cfg = crate::core::db_maintenance::resolve_accepted_project_config(&project)
        .ok()
        .map(|(_main, cfg, _)| cfg);
    let local_cfg = DecapodProjectConfig::load(&project).ok();

    // 1. Hosted Cloud (fail-closed non-downgrade from accepted base).
    if accepted_cfg
        .as_ref()
        .is_some_and(|c| c.repo.effective_backend().is_cloud())
        || local_cfg
            .as_ref()
            .is_some_and(|c| c.repo.effective_backend().is_cloud())
    {
        return StateBackendKind::Cloud;
    }

    let accepted_explicit_sidecar = accepted_cfg
        .as_ref()
        .is_some_and(|c| c.state.backend == Some(StateBackendKind::Sidecar));
    let in_candidate_worktree = is_linked_candidate_worktree(&project, &main_root);

    // 2. Explicit SQLite opt-in or rollback (`[repo].backend = "sqlite"` or `[state].backend = "sqlite"`).
    if let Some(cfg) = local_cfg.as_ref() {
        if cfg.repo.backend == Some(BackendType::Sqlite)
            || cfg.state.backend == Some(StateBackendKind::Sqlite)
        {
            if accepted_explicit_sidecar && in_candidate_worktree {
                return StateBackendKind::Sidecar;
            }
            return StateBackendKind::Sqlite;
        }
    } else if let Some(cfg) = accepted_cfg.as_ref()
        && (cfg.repo.backend == Some(BackendType::Sqlite)
            || cfg.state.backend == Some(StateBackendKind::Sqlite))
    {
        return StateBackendKind::Sqlite;
    }

    // 3. Explicit `[state].backend = "sidecar"` (checkout or accepted base).
    if local_cfg
        .as_ref()
        .is_some_and(|c| c.state.backend == Some(StateBackendKind::Sidecar))
        || accepted_explicit_sidecar
    {
        return StateBackendKind::Sidecar;
    }

    // 4. Migrated receipt or initialized sibling `<parent>/<project>.decapod`.
    let db_rel = format!(".decapod/data/{}", schemas::LOCAL_DB_NAME);
    let has_receipt = crate::core::state_migrate::has_migration_receipt(&project)
        || (main_root != project && crate::core::state_migrate::has_migration_receipt(&main_root));
    if has_receipt {
        return StateBackendKind::Sidecar;
    }
    let has_interrupted_checkpoint = crate::core::state_migrate::has_migration_checkpoint(&project)
        || (main_root != project
            && crate::core::state_migrate::has_migration_checkpoint(&main_root));
    if has_interrupted_checkpoint && has_file_in_project_or_main(&project, &main_root, &db_rel) {
        // Keep legacy detection stable until `decapod state migrate` resumes or
        // `decapod state rollback` cleans up; mutators remain fenced by `MIGRATION_IN_PROGRESS`.
        return StateBackendKind::Sqlite;
    }
    let state_cfg = local_cfg
        .as_ref()
        .or(accepted_cfg.as_ref())
        .map(|c| c.state.clone())
        .unwrap_or_default();
    if sidecar_repo_initialized_for_project(&project, &state_cfg) {
        return StateBackendKind::Sidecar;
    }

    // 5. Existing pre-migration `.decapod/data/decapod.db` stays safely readable in
    //    legacy SQLite compatibility mode until `decapod state migrate`.
    if has_file_in_project_or_main(&project, &main_root, &db_rel) {
        return StateBackendKind::Sqlite;
    }

    // 6. Initialized repo with `[repo].backend = "local"` (or omitted) and no legacy
    //    `decapod.db` runs in active Memoria sidecar mode with zero `decapod.db` created.
    if local_cfg.is_some() || accepted_cfg.is_some() {
        return StateBackendKind::Sidecar;
    }

    // 7. Uninitialized bare directory (e.g., low-level storage tests without config.toml).
    StateBackendKind::Sqlite
}

/// Human-readable active resolved backend status label for `decapod state status`.
pub fn resolved_backend_status_label(project_root: &Path) -> &'static str {
    let (project, main_root) = canonical_project_and_main_roots(project_root);
    if crate::core::state_migrate::is_migration_in_progress(&project.join(".decapod").join("data"))
        || (main_root != project
            && crate::core::state_migrate::is_migration_in_progress(
                &main_root.join(".decapod").join("data"),
            ))
    {
        return "local (migration interrupted — resume with decapod state migrate or decapod state rollback)";
    }
    let logical = effective_backend_for_project(project_root);
    let physical = effective_state_backend_for_project(project_root);
    match (logical, physical) {
        (BackendType::Cloud, _) | (_, StateBackendKind::Cloud) => "cloud",
        (BackendType::Sqlite, _) => "sqlite",
        (BackendType::Local, StateBackendKind::Sidecar) => "local (memoria sidecar)",
        (BackendType::Local, StateBackendKind::Sqlite) => {
            "local (legacy sqlite — run decapod state migrate)"
        }
    }
}

/// Return `true` when `path` belongs to a repository whose active physical runtime is
/// Memoria sidecar (`StateBackendKind::Sidecar`).
pub fn is_state_project(path: &Path) -> bool {
    let project_root =
        find_bounded_decapod_project_root(path).unwrap_or_else(|| path.to_path_buf());
    effective_state_backend_for_project(&project_root) == StateBackendKind::Sidecar
}

/// Return `true` when `store_root` (e.g. `<repo>/.decapod/data`) belongs to a
/// repository whose active physical runtime is Memoria sidecar (`StateBackendKind::Sidecar`).
pub fn is_state_store_root(store_root: &Path) -> bool {
    let project_root = project_root_from_store_root(store_root);
    effective_state_backend_for_project(&project_root) == StateBackendKind::Sidecar
}

/// Return `true` when `path` uses Memoria as its primary state/knowledge engine
/// (either local Memoria sidecar OR hosted Darkmatter/Cloud Memoria).
pub fn is_memoria_backed_project(path: &Path) -> bool {
    let project_root =
        find_bounded_decapod_project_root(path).unwrap_or_else(|| path.to_path_buf());
    matches!(
        effective_state_backend_for_project(&project_root),
        StateBackendKind::Sidecar | StateBackendKind::Cloud
    )
}

/// Return `true` when `store_root` uses Memoria as its primary state/knowledge engine
/// (either local Memoria sidecar OR hosted Darkmatter/Cloud Memoria).
pub fn is_memoria_backed_store_root(store_root: &Path) -> bool {
    let project_root = project_root_from_store_root(store_root);
    matches!(
        effective_state_backend_for_project(&project_root),
        StateBackendKind::Sidecar | StateBackendKind::Cloud
    )
}

/// Return `true` when `path` belongs to a repository whose active physical runtime is
/// legacy SQLite (`StateBackendKind::Sqlite`).
pub fn is_sqlite_project(path: &Path) -> bool {
    let project_root =
        find_bounded_decapod_project_root(path).unwrap_or_else(|| path.to_path_buf());
    effective_state_backend_for_project(&project_root) == StateBackendKind::Sqlite
}

/// Return `true` when `store_root` (e.g. `<repo>/.decapod/data`) belongs to a
/// repository whose active physical runtime is legacy SQLite (`StateBackendKind::Sqlite`).
pub fn is_sqlite_store_root(store_root: &Path) -> bool {
    let project_root = project_root_from_store_root(store_root);
    effective_state_backend_for_project(&project_root) == StateBackendKind::Sqlite
}

/// Load effective `[state]` configuration for `project_root`, preferring the
/// checkout's `.decapod/config.toml` and falling back to accepted base config.
pub fn resolve_state_config_for_project(project_root: &Path) -> StateRepoConfig {
    let mut cfg = DecapodProjectConfig::load(project_root)
        .ok()
        .or_else(|| {
            crate::core::db_maintenance::resolve_accepted_project_config(project_root)
                .ok()
                .map(|(_main, accepted, _)| accepted)
        })
        .map(|c| c.state)
        .unwrap_or_default();
    if cfg.backend.is_none() {
        cfg.backend = Some(effective_state_backend_for_project(project_root));
    }
    cfg
}

/// Resolve the sibling `<parent>/<repo>.decapod` state repository target for `project_root`.
pub fn resolve_target_for_project(
    project_root: &Path,
) -> Result<ResolvedStateRepoTarget, DecapodError> {
    let project = find_bounded_decapod_project_root(project_root)
        .unwrap_or_else(|| project_root.to_path_buf());
    let state_cfg = resolve_state_config_for_project(&project);
    resolve_project_state_target(&project, &state_cfg)
}

/// Open the active Memoria state engine for `project_root`:
/// - For `[repo].backend = "darkmatter"` / `"cloud"` (`StateBackendKind::Cloud`), opens the
///   unified Memoria Cloud backend (`memoria-core` `CloudObjectStoreBackend` +
///   `DactylCloudTransport` -> `dactyl-db` -> Propodus Migration 136/137) with zero Git
///   storage gates and zero local SQLite.
/// - For local Memoria sidecar (`StateBackendKind::Sidecar`), opens or lazily initializes
///   the sibling `<parent>/<repo>.decapod` sidecar repository.
pub fn open_memoria_state_for_project(
    project_root: &Path,
) -> Result<SidecarStateRepo, DecapodError> {
    let project = find_bounded_decapod_project_root(project_root)
        .unwrap_or_else(|| project_root.to_path_buf());

    if effective_state_backend_for_project(&project) == StateBackendKind::Cloud {
        let driver = crate::core::memoria_cloud::MemoriaCloudDriver::open_for_project(&project)?;
        let project_repo_name = DecapodProjectConfig::load(&project)
            .ok()
            .and_then(|c| c.repo.product_name)
            .filter(|n| !n.trim().is_empty())
            .or_else(|| {
                project
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| driver.project_id().to_string());
        return SidecarStateRepo::open_cloud_memoria(driver, &project_repo_name);
    }

    let (_, main_root) = canonical_project_and_main_roots(&project);
    crate::core::state_migrate::assert_no_active_migration_for_mutation(
        &project.join(".decapod").join("data"),
    )?;
    if main_root != project {
        crate::core::state_migrate::assert_no_active_migration_for_mutation(
            &main_root.join(".decapod").join("data"),
        )?;
    }
    let state_cfg = resolve_state_config_for_project(&project);
    let target = resolve_project_state_target(&project, &state_cfg)?;
    let explicit_remote = state_cfg
        .remote_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let existed = memoria_core::git_transport::is_git_repository(&target.local_state_dir);
    let mut repo = if existed {
        SidecarStateRepo::open(&target.local_state_dir)?
    } else {
        SidecarStateRepo::init_or_open(&target.local_state_dir, &target.project_repo_name, true)?
    }
    .with_sync_interval_secs(state_cfg.sync_interval_secs);

    if let Some(url) = explicit_remote {
        let current_url = repo.remote_name().and_then(|r| {
            memoria_core::git_transport::git_in_dir(
                repo.repo_root(),
                &["remote", "get-url", r],
                &[],
            )
            .ok()
            .map(|b| String::from_utf8_lossy(&b).trim().to_string())
            .filter(|s| !s.is_empty())
        });
        if current_url.as_deref() != Some(url) {
            repo.attach_remote_url(url)?;
        }
        if !existed {
            let _ = repo.fetch_control_refs();
            let _ = repo.fetch_writer_refs();
        }
    }

    Ok(repo)
}

/// Open the active Memoria state engine given a store/data root (`<repo>/.decapod/data`).
pub fn open_memoria_state_for_store(store_root: &Path) -> Result<SidecarStateRepo, DecapodError> {
    let project_root = project_root_from_store_root(store_root);
    open_memoria_state_for_project(&project_root)
}

/// Open (or lazily initialize) the active Memoria state repository (`<parent>/<repo>.decapod`
/// sidecar for local mode, or Memoria Cloud for Darkmatter/Cloud mode) for `project_root`.
pub fn open_sidecar_for_project(project_root: &Path) -> Result<SidecarStateRepo, DecapodError> {
    open_memoria_state_for_project(project_root)
}

/// Open (or lazily initialize) the active Memoria state repository given a store/data root.
pub fn open_sidecar_for_store(store_root: &Path) -> Result<SidecarStateRepo, DecapodError> {
    open_memoria_state_for_store(store_root)
}

/// Resolve the bounded host-local state directory `<parent>/<project>.decapod/.local`
/// for `project_root`. Uses rollback-journal SQLite (`DELETE`) plus advisory flock
/// coordination (`witnesses.db` + `witnesses.db.lock`) with zero `-wal`/`-shm` mmap sidecars.
pub fn sidecar_local_dir_for_project(project_root: &Path) -> Result<PathBuf, DecapodError> {
    let target = resolve_target_for_project(project_root)?;
    Ok(target.local_state_dir.join(".local"))
}

/// Resolve the canonical `witnesses.db` path for `store_root`:
/// - In local sidecar mode: `<parent>/<project>.decapod/.local/witnesses.db`.
/// - In explicit legacy SQLite mode: `<store_root>/witnesses.db`.
pub fn witness_db_path_for_store(store_root: &Path) -> PathBuf {
    if is_state_store_root(store_root) {
        let project_root = project_root_from_store_root(store_root);
        if let Ok(local_dir) = sidecar_local_dir_for_project(&project_root) {
            return local_dir.join(WITNESS_DB_NAME);
        }
    }
    store_root.join(WITNESS_DB_NAME)
}

/// Open the Plane 4 host-local `HostWitnessStore` for `store_root`, enforcing
/// strict isolation (`open_isolated`, zero `decapod.db` fallback) in Memoria modes
/// at `<parent>/<project>.decapod/.local/witnesses.db`.
pub fn open_witness_store_for_store(store_root: &Path) -> Result<HostWitnessStore, DecapodError> {
    if is_memoria_backed_store_root(store_root) {
        HostWitnessStore::open_isolated(&witness_db_path_for_store(store_root))
    } else {
        HostWitnessStore::open(store_root)
    }
}
