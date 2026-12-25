//! Central runtime routing helpers for Memoria-backed Decapod state & knowledge:
//! - `[repo] backend = "state"`: `<repo>.decapod` Git-native sidecar state repo + Plane 4 host-local `witnesses.db`.
//! - `[repo] backend = "darkmatter"`: Supabase/Propodus PostgreSQL native Memoria backend
//!   (`propodus.memoria_objects` / `memoria_refs` / `memoria_record_index` / `memoria_edges`),
//!   removing Git-style storage gates and operating with zero `.decapod/data/decapod.db` fallback.

#![forbid(unsafe_code)]

use crate::cli::{BackendType, DecapodProjectConfig};
use crate::core::error::DecapodError;
use crate::core::sidecar_state::SidecarStateRepo;
use crate::core::state_backend::{ResolvedStateRepoTarget, StateBackendKind, StateRepoConfig};
use crate::core::state_migrate::resolve_project_state_target;
use crate::core::store::find_decapod_project_root;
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
    if store_root.join(".decapod").join("config.toml").is_file() {
        return store_root.to_path_buf();
    }
    find_decapod_project_root(store_root).unwrap_or_else(|_| store_root.to_path_buf())
}

/// Resolve the effective 3-way logical backend (`Local`, `Cloud`, or `State`)
/// for a project root.
///
/// Enforces fail-closed non-downgrade when the accepted base branch selects
/// `Cloud` or `State`, while honoring fresh `init` or in-progress cutover
/// (`state migrate` / cloud cutover) declared in `project_root/.decapod/config.toml`.
pub fn effective_backend_for_project(project_root: &Path) -> BackendType {
    let accepted = crate::core::db_maintenance::resolve_accepted_project_config(project_root)
        .ok()
        .map(|(_main, cfg, _)| cfg.repo.effective_backend());

    if matches!(accepted, Some(BackendType::Cloud)) {
        return BackendType::Cloud;
    }
    if matches!(accepted, Some(BackendType::State)) {
        return BackendType::State;
    }
    if let Ok(cfg) = DecapodProjectConfig::load(project_root) {
        return cfg.repo.effective_backend();
    }
    accepted.unwrap_or(BackendType::Local)
}

/// Return `true` when `path` belongs to a repository whose effective backend is `State`.
pub fn is_state_project(path: &Path) -> bool {
    let project_root = if path.join(".decapod").join("config.toml").is_file() {
        path.to_path_buf()
    } else {
        find_decapod_project_root(path).unwrap_or_else(|_| path.to_path_buf())
    };
    effective_backend_for_project(&project_root).is_state()
}

/// Return `true` when `store_root` (e.g. `<repo>/.decapod/data`) belongs to a
/// repository whose effective backend is `State`.
pub fn is_state_store_root(store_root: &Path) -> bool {
    let project_root = project_root_from_store_root(store_root);
    effective_backend_for_project(&project_root).is_state()
}

/// Return `true` when `path` uses Memoria as its primary state/knowledge engine
/// (`[repo] backend = "state"` via Git OR `[repo] backend = "darkmatter"` via Supabase).
pub fn is_memoria_backed_project(path: &Path) -> bool {
    let project_root = if path.join(".decapod").join("config.toml").is_file() {
        path.to_path_buf()
    } else {
        find_decapod_project_root(path).unwrap_or_else(|_| path.to_path_buf())
    };
    let backend = effective_backend_for_project(&project_root);
    backend.is_state() || backend.is_cloud()
}

/// Return `true` when `store_root` uses Memoria as its primary state/knowledge engine
/// (`[repo] backend = "state"` via Git OR `[repo] backend = "darkmatter"` via Supabase).
pub fn is_memoria_backed_store_root(store_root: &Path) -> bool {
    let project_root = project_root_from_store_root(store_root);
    let backend = effective_backend_for_project(&project_root);
    backend.is_state() || backend.is_cloud()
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
        cfg.backend = Some(StateBackendKind::Sidecar);
    }
    cfg
}

/// Resolve the sibling `<parent>/<repo>.decapod` state repository target for `project_root`.
pub fn resolve_target_for_project(
    project_root: &Path,
) -> Result<ResolvedStateRepoTarget, DecapodError> {
    let project = if project_root.join(".decapod").join("config.toml").is_file() {
        project_root.to_path_buf()
    } else {
        find_decapod_project_root(project_root).unwrap_or_else(|_| project_root.to_path_buf())
    };
    let state_cfg = resolve_state_config_for_project(&project);
    resolve_project_state_target(&project, &state_cfg)
}

/// Open the active Memoria state engine for `project_root`:
/// - For `[repo] backend = "darkmatter"` (`BackendType::Cloud`), opens the Supabase/Propodus
///   PostgreSQL native Memoria backend (`SidecarStateRepo::open_supabase_native`) with zero
///   Git-style storage gates and zero local SQLite.
/// - For `[repo] backend = "state"`, opens or lazily initializes `<parent>/<repo>.decapod`.
pub fn open_memoria_state_for_project(
    project_root: &Path,
) -> Result<SidecarStateRepo, DecapodError> {
    let project = if project_root.join(".decapod").join("config.toml").is_file() {
        project_root.to_path_buf()
    } else {
        find_decapod_project_root(project_root).unwrap_or_else(|_| project_root.to_path_buf())
    };

    if effective_backend_for_project(&project).is_cloud() {
        let driver =
            crate::core::supabase_memoria::SupabaseMemoriaDriver::open_for_project(&project)?;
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
        return SidecarStateRepo::open_supabase_native(driver, &project_repo_name);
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
    };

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

/// Compatibility alias routing both `[repo] backend = "state"` (Git sidecar) and
/// `[repo] backend = "darkmatter"` (Supabase-native Memoria) cleanly.
pub fn open_sidecar_for_project(project_root: &Path) -> Result<SidecarStateRepo, DecapodError> {
    open_memoria_state_for_project(project_root)
}

/// Compatibility alias routing both `[repo] backend = "state"` (Git sidecar) and
/// `[repo] backend = "darkmatter"` (Supabase-native Memoria) cleanly.
pub fn open_sidecar_for_store(store_root: &Path) -> Result<SidecarStateRepo, DecapodError> {
    open_memoria_state_for_store(store_root)
}

/// Open the Plane 4 host-local `HostWitnessStore` for `store_root`, enforcing
/// strict isolation (`open_isolated`, zero `decapod.db` fallback) in Memoria-backed modes.
pub fn open_witness_store_for_store(store_root: &Path) -> Result<HostWitnessStore, DecapodError> {
    if is_memoria_backed_store_root(store_root) {
        HostWitnessStore::open_isolated(&store_root.join(WITNESS_DB_NAME))
    } else {
        HostWitnessStore::open(store_root)
    }
}
