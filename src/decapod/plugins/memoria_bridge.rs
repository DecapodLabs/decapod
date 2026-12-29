//! Repository-owned Memoria project knowledge store under `<repository-root>/.decapod/memoria/`,
//! thin standalone `memoria` CLI adapter, branch reconciliation, and bounded predecessor
//! migration/rollback (`DecapodLabs/decapod#2622`, `#2623`, `#2624`).
//!
//! ## Let the Agent Work (LTAW) Architecture & Deletion Record
//!
//! ### Redundant Machinery Deleted from `#2608`
//! - Deleted the duplicate 256-byte binary `MemoriaDatagram` wire encoder/writer
//!   (`MemoriaDatagram::encode`, `append_frame_locked`, `datagrams.bin`/`aux.bin` writer,
//!   `recover_partial_tail` binary-log writer, `FLAG_*`, `DatagramKind` writer) and the
//!   non-portable `<data_root>/memoria_knowledge` storage location.
//! - Standalone Memoria (`memoria-ai` Cargo package, `memoria` executable) owns the
//!   256-byte wire format and Git object storage. Decapod does not duplicate it.
//!
//! ### Enduring Invariants Justifying Remaining Adapters
//! 1. **Checkout Boundary Resolver (`resolve_project_memoria_root`)**: Resolves
//!    `<repository-root>/.decapod/memoria/` explicitly from any nested directory or linked
//!    Git worktree (`.git` file), rejects path escapes, symlink redirection, nested `.git`
//!    repositories, bare/absent checkouts, and ambient `~/.memoria` or cross-repo access.
//! 2. **Thin Standalone Memoria CLI Adapter (`MemoriaCliAdapter`)**: Resolves a verified
//!    installed `memoria` executable outside the checkout (never executing a checkout-supplied
//!    binary), verifies version/contract via `memoria discover` before any write, invokes
//!    `memoria capture|status|query|lookup|verify|redact` against the project's own Git repo
//!    without creating a nested repository, and fails closed on missing/incompatible CLI or
//!    corrupt data.
//! 3. **Repository-Tracked Canonical Store (`RepoMemoriaStore`)**: Persists portable,
//!    per-record canonical JSON under `<repository-root>/.decapod/memoria/{manifest.json,entries/,events/,revocations/}`
//!    with disposable local indexes/locks/caches/snapshots/restricted-holding isolated under
//!    gitignored `.decapod/memoria/.local/`. Enables clean offline Git clones, index rebuilds,
//!    and conflict-aware 3-way branch reconciliation without binary-log concatenation.
//! 4. **Bounded Predecessor Migration & Rollback**: Migrates both predecessor formats
//!    (legacy SQLite `decapod.db`/`knowledge.db` and `#2608` `<data_root>/memoria_knowledge`)
//!    with content-addressed snapshots, writer exclusion, idempotent restart, crash-boundary
//!    resilience, materialized + query parity verification, atomic single-writer switch, and
//!    verified rollback preserving post-cutover writes and revocations.
//!
//! ### Temporary Migration Retirement Plan
//! Once rollback qualification is complete across target repositories:
//! 1. Delete `LegacyBridge2608Reader` (read-only parser for `#2608` `datagrams.bin`/`aux.bin`).
//! 2. Delete `snapshot_legacy_sqlite`, `migrate_from_predecessors`, `shadow_read_compare`,
//!    and `rollback_to_legacy_sqlite`.
//! 3. Remove legacy SQLite `knowledge` table read/write fallbacks in `plugins/knowledge.rs`.

use crate::core::broker::DbBroker;
use crate::core::db::{OptionalExtension, params};
use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::store::Store;
use crate::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, KnowledgeEntry, LessonQuery, SearchOptions,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// Schema version for the repository-owned `.decapod/memoria/` canonical store.
pub const REPO_MEMORIA_SCHEMA_VERSION: &str = "decapod.memoria.repo-store.v2";
/// Schema version for the migration state machine and compatibility inventory.
pub const MIGRATION_SCHEMA_VERSION: &str = "decapod.knowledge-memoria-migration.v2";
/// Expected standalone `memoria` CLI wire/protocol version (`memoria discover`).
pub const EXPECTED_MEMORIA_CLI_VERSION: u8 = 2;
/// Expected standalone `memoria` max datagram size (`memoria discover`).
pub const EXPECTED_MEMORIA_MAX_DATAGRAM_BYTES: usize = 256;
/// Project-local Git ref prefix used by `memoria capture` inside the governed repository.
pub const MEMORIA_PROJECT_BRANCH_NAME: &str = "decapod-project";
/// Full project-local Git ref maintained by standalone `memoria capture`.
pub const MEMORIA_PROJECT_GIT_REF: &str = "refs/heads/memoria/decapod-project";
/// Required standalone `memoria` CLI commands checked before any write.
const REQUIRED_MEMORIA_CLI_COMMANDS: &[&str] = &[
    "discover",
    "status REV",
    "capture",
    "query",
    "lookup REV LABEL HOPS",
    "verify BASE CANDIDATE",
];

/// Relative paths under `<repository-root>/.decapod/memoria/` that are tracked in Git.
pub const TRACKED_MEMORIA_SUBDIRS: &[&str] = &["entries", "events", "revocations"];
/// Relative paths under `<repository-root>/.decapod/memoria/` that are disposable & gitignored.
pub const IGNORED_MEMORIA_LOCAL_SUBDIRS: &[&str] = &[
    ".local",
    ".local/snapshots",
    ".local/recovery",
    ".local/restricted",
    ".local/cache",
];

// ============================================================================
// 1. Compatibility Inventory & LTAW Audit Surface (#2608 / #2622 / #2623)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueParityMapping {
    pub issue_id: String,
    pub capability: String,
    pub legacy_surface: String,
    pub memoria_mapping: String,
    pub parity_fixture: String,
    pub gap_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnowledgeCompatibilityInventory {
    pub schema_version: String,
    pub primary_module: String,
    pub canonical_store_boundary: String,
    pub standalone_cli_package: String,
    pub standalone_cli_executable: String,
    pub deleted_redundant_machinery: Vec<String>,
    pub retirement_plan: Vec<String>,
    pub legacy_tables: Vec<String>,
    pub direct_sql_surfaces: Vec<String>,
    pub transaction_boundaries: Vec<String>,
    pub projections: Vec<String>,
    pub backup_and_recovery_surfaces: Vec<String>,
    pub agent_facing_contracts: Vec<String>,
    pub issue_mappings: Vec<IssueParityMapping>,
    pub retained_in_decapod: Vec<String>,
}

/// Return the source-grounded compatibility inventory, deleted redundant code record,
/// and retirement plan for `#2622` / `#2623` / `#2624`.
pub fn compatibility_inventory() -> KnowledgeCompatibilityInventory {
    KnowledgeCompatibilityInventory {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        primary_module: "src/decapod/plugins/knowledge.rs".to_string(),
        canonical_store_boundary: "<repository-root>/.decapod/memoria/".to_string(),
        standalone_cli_package: "memoria-ai".to_string(),
        standalone_cli_executable: "memoria".to_string(),
        deleted_redundant_machinery: vec![
            "MemoriaDatagram::encode (duplicate 256-byte binary wire encoder)".to_string(),
            "MemoriaRepoStore::append_frame_locked (duplicate binary datagram/aux log writer)".to_string(),
            "data_root/memoria_knowledge/datagrams.bin & aux.bin writer path".to_string(),
            "recover_partial_tail binary-log truncation writer".to_string(),
        ],
        retirement_plan: vec![
            "After rollback qualification passes, delete LegacyBridge2608Reader (read-only #2608 predecessor importer).".to_string(),
            "Delete snapshot_legacy_sqlite, migrate_from_predecessors, shadow_read_compare, and rollback_to_legacy_sqlite.".to_string(),
            "Remove legacy SQLite knowledge-table fallback branches in src/decapod/plugins/knowledge.rs.".to_string(),
        ],
        legacy_tables: vec![
            "decapod.db:knowledge".to_string(),
            "decapod.db:events (stream='knowledge')".to_string(),
            "legacy knowledge.db (pre-consolidation migration input only)".to_string(),
            ".decapod/data/memoria_knowledge (#2608 bridge predecessor only)".to_string(),
        ],
        direct_sql_surfaces: vec![
            "src/decapod/plugins/knowledge.rs (routes to <repo>/.decapod/memoria/ once authoritative; legacy SQLite only pre-cutover)".to_string(),
            "src/decapod/core/context_capsule.rs (resolve_context via plugins/knowledge.rs)".to_string(),
            "src/decapod/core/context_bundle.rs (resolve_context via plugins/knowledge.rs)".to_string(),
            "src/decapod/core/migration.rs (legacy knowledge.db -> decapod.db consolidation)".to_string(),
            "src/decapod/core/schemas.rs (KNOWLEDGE_DB_SCHEMA)".to_string(),
        ],
        transaction_boundaries: vec![
            "RepoMemoriaStore::with_writer_lock — exclusive .local/writer.lock + atomic write-and-rename".to_string(),
            "MemoriaCliAdapter::verify_contract + capture — verified standalone CLI write to refs/heads/memoria/decapod-project".to_string(),
            "cutover_to_memoria — atomic single-writer switch in manifest.json after parity verification".to_string(),
        ],
        projections: vec![
            "KnowledgeContext (resolve_context) — active records, conflicts, excluded counters, historical_references, unattributed_feedback".to_string(),
            "LessonRetrievalResult (resolve_applicable_lessons) — bounded capsule, selected lessons, omitted diagnostics, pre-truncation conflicts".to_string(),
            "DeterministicContextCapsule.knowledge (src/decapod/core/context_capsule.rs)".to_string(),
            "Local disposable index (.decapod/memoria/.local/index.json) rebuilt deterministically from tracked canonical records".to_string(),
        ],
        backup_and_recovery_surfaces: vec![
            "Content-addressed predecessor snapshot under .decapod/memoria/.local/snapshots/".to_string(),
            "Tracked per-entry canonical JSON + immutable event/revocation files in project Git history".to_string(),
            "Verified rollback reconciling post-cutover writes & revocations back to SQLite without resurrecting revoked entries".to_string(),
        ],
        agent_facing_contracts: vec![
            "decapod data knowledge add|search|show|promote".to_string(),
            "decapod rpc --op store.upsert|store.query (entity=knowledge)".to_string(),
            "decapod rpc --op context.resolve".to_string(),
            "decapod govern capsule query".to_string(),
            "Standalone memoria CLI (memoria-ai) operating on project Git repo + .decapod/memoria/".to_string(),
        ],
        issue_mappings: vec![
            IssueParityMapping {
                issue_id: "#657".to_string(),
                capability: "Write-time source attestation, explicit supersession, secret rejection, promotion firewall".to_string(),
                legacy_surface: "add_attested_knowledge, supersede_knowledge, record_promotion_event".to_string(),
                memoria_mapping: ".decapod/memoria/entries/*.json + events/*.json".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2023".to_string(),
                capability: "Epistemic claim boundaries, non-authoritative retrieval, evidence-backed provenance".to_string(),
                legacy_surface: "resolve_context authority & provenance_class, claim_id linkage".to_string(),
                memoria_mapping: "RepoMemoriaStore + resolve_context production path".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2040".to_string(),
                capability: "Scoped knowledge applicability, conflict policies, conditional expected_supersedes_id".to_string(),
                legacy_surface: "add_scoped_knowledge_conditional, supersede_knowledge_conditional".to_string(),
                memoria_mapping: "RepoMemoriaStore::upsert_entry under exclusive writer lock + CAS".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2045".to_string(),
                capability: "Ambient context resolution without new routine commands; bounded retrieval".to_string(),
                legacy_surface: "resolve_context, context_capsule::query_embedded_capsule".to_string(),
                memoria_mapping: "Production plugins/knowledge.rs + context_capsule.rs reading .decapod/memoria/ + standalone memoria CLI".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2051".to_string(),
                capability: "Separated temporal facets, lineage, decision revocation".to_string(),
                legacy_surface: "record_temporal_metadata, revoke_knowledge_decision, TemporalFacets".to_string(),
                memoria_mapping: ".decapod/memoria/revocations/*.json + events/*.json".to_string(),
                parity_fixture: "tests/memoria_git_portability_2624.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2401".to_string(),
                capability: "Reusable evidence-backed engineering lessons & verification recipes, guarded promotion".to_string(),
                legacy_surface: "add_engineering_lesson, resolve_applicable_lessons, admit_lesson_promotion".to_string(),
                memoria_mapping: "Lossless canonical JSON entry bodies under .decapod/memoria/entries/".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2493".to_string(),
                capability: "Per-item vs unattributed feedback, path-boundary scope matching, pre-truncation conflict detection".to_string(),
                legacy_surface: "log_retrieval_feedback_with_item_ratings, resolve_applicable_lessons".to_string(),
                memoria_mapping: ".decapod/memoria/events/*.json replayed into resolve_context".to_string(),
                parity_fixture: "tests/memoria_repo_store_2622_2623.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2557".to_string(),
                capability: "Cross-session durability, cold continuation, non-resurrection of revoked/superseded knowledge".to_string(),
                legacy_surface: "knowledge_history, status lifecycle, decay_knowledge".to_string(),
                memoria_mapping: "Immutable revocations/*.json tombstones + 3-way reconciliation".to_string(),
                parity_fixture: "tests/memoria_git_portability_2624.rs".to_string(),
                gap_status: "covered_in_repo_memoria".to_string(),
            },
        ],
        retained_in_decapod: vec![
            "governance.json (plans, trajectories, claims, spec reviews)".to_string(),
            "todo.db / task leases / ownership / handoff".to_string(),
            "custody, proof gates, publication readiness, decapod validate".to_string(),
            "unrelated SQLite state (sessions, broker dedupe, automation, federation)".to_string(),
        ],
    }
}

// ============================================================================
// 2. Canonical Checkout Resolution, Path Isolation & Symlink Guards (#2622/#2624)
// ============================================================================

/// Explicit, validated binding of a project's Memoria store to `<repository-root>/.decapod/memoria/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedMemoriaLocation {
    /// Canonical working-tree root of the governed Git checkout.
    pub repo_root: PathBuf,
    /// `<repo_root>/.decapod/memoria`
    pub memoria_dir: PathBuf,
    /// Portable repository identity (derived from Git root commit or repo-relative marker,
    /// NEVER a machine-local filesystem path).
    pub repo_id: String,
    /// Whether this checkout is a linked Git worktree (`.git` is a regular file).
    pub is_linked_worktree: bool,
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn is_symlink_path(path: &Path) -> Result<bool, DecapodError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_symlink()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(DecapodError::IoError(e)),
    }
}

/// Reject any `..` component or symlink redirection on `<repo_root>/.decapod` or
/// `<repo_root>/.decapod/memoria` (and any relative subpath within it).
pub fn validate_confined_memoria_path(
    repo_root: &Path,
    candidate: &Path,
) -> Result<(), DecapodError> {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_PATH_ESCAPE_FORBIDDEN: path '{}' contains parent traversal '..'",
            candidate.display()
        )));
    }
    validate_no_ambient_personal_store(candidate)?;

    let canonical_root = fs::canonicalize(repo_root).map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_CHECKOUT_INVALID: cannot canonicalize repository root '{}': {e}",
            repo_root.display()
        ))
    })?;

    // Check `.decapod` and `.decapod/memoria` directly for symlink redirection before walking.
    let decapod_dir = canonical_root.join(".decapod");
    if is_symlink_path(&decapod_dir)? {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_SYMLINK_FORBIDDEN: '{}' must not be a symlink",
            decapod_dir.display()
        )));
    }
    let memoria_dir = decapod_dir.join("memoria");
    if is_symlink_path(&memoria_dir)? {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_SYMLINK_FORBIDDEN: '{}' must not be a symlink",
            memoria_dir.display()
        )));
    }

    // Walk candidate components from canonical_root if candidate is under repo_root.
    let resolved_candidate = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        canonical_root.join(candidate)
    };

    // Check every existing prefix of resolved_candidate starting from canonical_root for symlinks.
    if let Ok(rel) = resolved_candidate.strip_prefix(&canonical_root) {
        let mut cursor = canonical_root.clone();
        for comp in rel.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_PATH_ESCAPE_FORBIDDEN: path '{}' escapes repository root",
                    candidate.display()
                )));
            }
            cursor.push(comp);
            if is_symlink_path(&cursor)? {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_SYMLINK_FORBIDDEN: symlink redirection rejected at '{}'",
                    cursor.display()
                )));
            }
        }
    } else if let Ok(canon_cand) = fs::canonicalize(&resolved_candidate) {
        if !canon_cand.starts_with(&canonical_root) {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_PATH_ESCAPE_FORBIDDEN: '{}' resolves outside governed checkout '{}'",
                candidate.display(),
                canonical_root.display()
            )));
        }
    } else {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_PATH_ESCAPE_FORBIDDEN: '{}' is outside governed checkout '{}'",
            candidate.display(),
            canonical_root.display()
        )));
    }

    // Reject nested Git repository inside `.decapod/memoria/`.
    if memoria_dir.join(".git").exists() || is_symlink_path(&memoria_dir.join(".git"))? {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_NESTED_GIT_FORBIDDEN: nested Git repository at '{}/.git' is prohibited; canonical records must live in the project's Git history",
            memoria_dir.display()
        )));
    }

    Ok(())
}

/// Reject any attempt to point repository knowledge at ambient `~/.memoria` or personal stores.
pub fn validate_no_ambient_personal_store(candidate_dir: &Path) -> Result<(), DecapodError> {
    let normalized = candidate_dir.to_string_lossy();
    if normalized.contains("/.memoria") || normalized.ends_with(".memoria") {
        return Err(DecapodError::ValidationError(format!(
            "AMBIENT_PERSONAL_STORE_FORBIDDEN: repository knowledge store '{}' must not access ambient ~/.memoria",
            normalized
        )));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let personal_memoria = PathBuf::from(&home).join(".memoria");
        if candidate_dir.starts_with(&personal_memoria) {
            return Err(DecapodError::ValidationError(format!(
                "AMBIENT_PERSONAL_STORE_FORBIDDEN: repository knowledge store '{}' must not access personal Memoria store '{}'",
                normalized,
                personal_memoria.display()
            )));
        }
        if let (Ok(c_dir), Ok(c_pers)) = (
            fs::canonicalize(candidate_dir),
            fs::canonicalize(&personal_memoria),
        ) && c_dir.starts_with(&c_pers)
        {
            return Err(DecapodError::ValidationError(format!(
                "AMBIENT_PERSONAL_STORE_FORBIDDEN: repository knowledge store '{}' resolves into personal Memoria store '{}'",
                normalized,
                personal_memoria.display()
            )));
        }
    }
    Ok(())
}

/// Derive a portable repository identity without embedding machine-local filesystem paths.
///
/// Uses the repository's oldest Git root commit SHA when available (shared across clones,
/// linked worktrees, and forks that share tracked history), falling back to a deterministic
/// hash of the repository's `.decapod/config.toml` or Git initial ref when unborn.
pub fn canonical_repo_identity(repo_root: &Path) -> Result<String, DecapodError> {
    let canon = fs::canonicalize(repo_root).map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_CHECKOUT_INVALID: cannot resolve repository root '{}': {e}",
            repo_root.display()
        ))
    })?;

    // Check if inside a bare repository or non-git directory.
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(&canon)
        .args(["rev-parse", "--is-bare-repository"])
        .output()
        && out.status.success()
        && String::from_utf8_lossy(&out.stdout).trim() == "true"
    {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_BARE_REPO_UNSUPPORTED: bare repository '{}' has no governed working tree for .decapod/memoria/",
            canon.display()
        )));
    }

    // Prefer root commit OID (100% portable across clones, worktrees, and machines).
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(&canon)
        .args(["rev-list", "--max-parents=0", "--reverse", "HEAD"])
        .output()
        && out.status.success()
    {
        let first_root = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !first_root.is_empty() && first_root.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(format!("git-root:{first_root}"));
        }
    }

    // Unborn Git repository (initialized via `git init`, no commits yet):
    // derive a portable identity from `.decapod/config.toml` if present, otherwise a
    // repo-scoped fallback without leaking absolute host path into tracked files.
    let cfg_path = canon.join(".decapod/config.toml");
    if cfg_path.is_file()
        && let Ok(bytes) = fs::read(&cfg_path)
    {
        return Ok(format!("unborn-config:{}", &sha256_hex(&bytes)[..16]));
    }
    let dir_name = canon.file_name().and_then(|s| s.to_str()).unwrap_or("repo");
    Ok(format!(
        "unborn-repo:{}",
        &sha256_hex(dir_name.as_bytes())[..16]
    ))
}

/// Resolve `<repository-root>/.decapod/memoria/` explicitly from any directory inside a
/// governed checkout (including nested subdirectories and linked Git worktrees).
///
/// Rejects bare repositories, absent checkouts (outside any Git working tree), path escapes,
/// symlink redirection, nested `.git` directories, and ambient `~/.memoria` paths.
pub fn resolve_project_memoria_root(
    start_dir: &Path,
) -> Result<ResolvedMemoriaLocation, DecapodError> {
    if !start_dir.exists() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CHECKOUT_MISSING: start path '{}' does not exist",
            start_dir.display()
        )));
    }
    if start_dir
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_PATH_ESCAPE_FORBIDDEN: start path '{}' contains '..'",
            start_dir.display()
        )));
    }
    let probe_dir = if start_dir.is_file() {
        start_dir.parent().unwrap_or(start_dir)
    } else {
        start_dir
    };

    // `[repo].backend = "darkmatter"` / `"cloud"` runs natively over Memoria Cloud
    // (`memoria-core` `CloudObjectStoreBackend` -> `dactyl-db` -> Propodus) with ZERO
    // Git checkout / `<repo>.decapod` sidecar / `.decapod/memoria/` repo gates.
    if crate::core::state_runtime::effective_backend_for_project(probe_dir).is_cloud() {
        let raw_root = if probe_dir.join(".decapod").join("config.toml").is_file() {
            probe_dir.to_path_buf()
        } else {
            crate::core::store::find_decapod_project_root(probe_dir)
                .unwrap_or_else(|_| probe_dir.to_path_buf())
        };
        let repo_root = fs::canonicalize(&raw_root).map_err(DecapodError::IoError)?;
        let memoria_dir = repo_root.join(".decapod").join("memoria");
        validate_no_ambient_personal_store(&memoria_dir)?;
        let dm = crate::core::memoria_cloud::resolve_darkmatter_identity(&repo_root)?;
        return Ok(ResolvedMemoriaLocation {
            repo_root,
            memoria_dir,
            repo_id: format!("darkmatter:{}", dm.canonical_name),
            is_linked_worktree: false,
        });
    }

    // Check bare repo explicitly before show-toplevel.
    let bare_check = Command::new("git")
        .arg("-C")
        .arg(probe_dir)
        .args(["rev-parse", "--is-bare-repository"])
        .output()
        .map_err(|e| DecapodError::ValidationError(format!("git invocation failed: {e}")))?;
    if !bare_check.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CHECKOUT_MISSING: '{}' is not inside a governed Git working tree",
            start_dir.display()
        )));
    }
    if String::from_utf8_lossy(&bare_check.stdout).trim() == "true" {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_BARE_REPO_UNSUPPORTED: bare repository '{}' cannot host .decapod/memoria/",
            start_dir.display()
        )));
    }

    let top_out = Command::new("git")
        .arg("-C")
        .arg(probe_dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| DecapodError::ValidationError(format!("git rev-parse failed: {e}")))?;
    if !top_out.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CHECKOUT_MISSING: '{}' is not inside a governed Git working tree",
            start_dir.display()
        )));
    }
    let raw_top = String::from_utf8_lossy(&top_out.stdout).trim().to_string();
    if raw_top.is_empty() {
        return Err(DecapodError::ValidationError(
            "MEMORIA_CHECKOUT_MISSING: git rev-parse --show-toplevel returned empty path".into(),
        ));
    }
    let repo_root = fs::canonicalize(Path::new(&raw_top)).map_err(DecapodError::IoError)?;
    let dot_git = repo_root.join(".git");
    let is_linked_worktree = fs::symlink_metadata(&dot_git)
        .map(|m| m.is_file())
        .unwrap_or(false);

    let memoria_dir = repo_root.join(".decapod").join("memoria");
    validate_confined_memoria_path(&repo_root, &memoria_dir)?;
    let repo_id = canonical_repo_identity(&repo_root)?;

    Ok(ResolvedMemoriaLocation {
        repo_root,
        memoria_dir,
        repo_id,
        is_linked_worktree,
    })
}

/// Derive the repository root from a `Store` whose `root` is `<repo_root>/.decapod/data`
/// (or a linked worktree sharing the same governance root).
pub fn repo_root_from_store(store: &Store) -> Option<PathBuf> {
    if store.kind != crate::core::store::StoreKind::Repo {
        return None;
    }
    let parent = store.root.parent()?;
    if parent.file_name().and_then(|s| s.to_str()) == Some(".decapod") {
        parent.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

// ============================================================================
// 3. Thin Standalone Memoria CLI Adapter (#2622 / #2623)
// ============================================================================

/// Verified identity of the installed standalone `memoria` (`memoria-ai`) executable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaCliBinary {
    pub executable_path: PathBuf,
    pub binary_sha256: String,
    pub protocol_version: u8,
    pub package_version: String,
    pub max_datagram_bytes: usize,
}

/// Receipt returned when standalone `memoria capture` records a commit on the project Git repo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaCaptureReceipt {
    pub binary_sha256: String,
    pub commit: String,
    pub branch: String,
    pub base: String,
    pub node_id: u32,
}

/// Thin adapter invoking a verified installed standalone `memoria` CLI executable.
///
/// Security & correctness invariants:
/// - NEVER executes a checkout-supplied binary (rejects any path inside `repo_root` or relative).
/// - Verifies `memoria discover` contract/version BEFORE any write.
/// - Fails closed with typed errors on missing CLI, incompatible contract, or corrupt output.
/// - Never contacts ambient `~/.memoria` or any remote/personal GitHub repo.
#[derive(Debug, Clone)]
pub struct MemoriaCliAdapter {
    pub binary: MemoriaCliBinary,
}

impl MemoriaCliAdapter {
    /// Resolve and verify an installed standalone `memoria` CLI binary.
    ///
    /// Lookup order:
    /// 1. `explicit_bin` if supplied
    /// 2. `DECAPOD_MEMORIA_BIN` or `MEMORIA_BIN` environment variable
    /// 3. `memoria` on `PATH`
    ///
    /// Rejects any binary inside `repo_root` (checkout-supplied binaries are forbidden) and
    /// verifies the `memoria discover` contract before returning.
    pub fn resolve_and_verify(
        repo_root: &Path,
        explicit_bin: Option<&Path>,
    ) -> Result<Self, DecapodError> {
        let candidate = if let Some(p) = explicit_bin {
            p.to_path_buf()
        } else if let Ok(env_bin) =
            std::env::var("DECAPOD_MEMORIA_BIN").or_else(|_| std::env::var("MEMORIA_BIN"))
            && !env_bin.trim().is_empty()
        {
            PathBuf::from(env_bin.trim())
        } else {
            find_executable_in_path("memoria").ok_or_else(|| {
                DecapodError::ValidationError(
                    "MEMORIA_CLI_UNAVAILABLE: standalone `memoria` executable (package `memoria-ai`) not found on PATH and MEMORIA_BIN is unset. Install `memoria` or configure MEMORIA_BIN to a verified executable outside the repository."
                        .into(),
                )
            })?
        };

        if !candidate.is_absolute() {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_UNTRUSTED_BINARY: memoria executable '{}' must be an absolute path outside the governed checkout",
                candidate.display()
            )));
        }
        if !candidate.is_file() {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_UNAVAILABLE: memoria executable '{}' does not exist or is not a regular file",
                candidate.display()
            )));
        }

        let canon_bin = fs::canonicalize(&candidate).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_CLI_UNAVAILABLE: cannot canonicalize '{}': {e}",
                candidate.display()
            ))
        })?;
        let canon_repo = fs::canonicalize(repo_root).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_CHECKOUT_INVALID: cannot canonicalize '{}': {e}",
                repo_root.display()
            ))
        })?;

        if canon_bin.starts_with(&canon_repo) {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_UNTRUSTED_BINARY: refusing to execute checkout-supplied binary '{}' inside governed repository '{}'",
                canon_bin.display(),
                canon_repo.display()
            )));
        }

        let bin_bytes = fs::read(&canon_bin).map_err(DecapodError::IoError)?;
        let binary_sha256 = format!("sha256:{}", sha256_hex(&bin_bytes));

        let output = Command::new(&canon_bin)
            .arg("discover")
            .current_dir(&canon_repo)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| {
                DecapodError::ValidationError(format!(
                    "MEMORIA_CLI_UNAVAILABLE: failed to execute '{} discover': {e}",
                    canon_bin.display()
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_INCOMPATIBLE: `memoria discover` exited with {}: {}",
                output.status,
                stderr.trim()
            )));
        }

        let discover: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_CLI_INCOMPATIBLE: `memoria discover` returned invalid JSON: {e}"
            ))
        })?;

        let version = discover
            .get("version")
            .and_then(|v| v.as_u64())
            .and_then(|v| u8::try_from(v).ok())
            .unwrap_or(0);
        if version != EXPECTED_MEMORIA_CLI_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_INCOMPATIBLE: expected Memoria protocol version {EXPECTED_MEMORIA_CLI_VERSION}, found {version}"
            )));
        }

        let max_dg = discover
            .get("max_datagram_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        if max_dg != EXPECTED_MEMORIA_MAX_DATAGRAM_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_INCOMPATIBLE: expected max_datagram_bytes={EXPECTED_MEMORIA_MAX_DATAGRAM_BYTES}, found {max_dg}"
            )));
        }

        let commands: BTreeSet<String> = discover
            .get("commands")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        for req in REQUIRED_MEMORIA_CLI_COMMANDS {
            if !commands.contains(*req) {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_CLI_INCOMPATIBLE: standalone `memoria` binary lacks required command '{req}'"
                )));
            }
        }

        let package_version = discover
            .get("package")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();

        Ok(Self {
            binary: MemoriaCliBinary {
                executable_path: canon_bin,
                binary_sha256,
                protocol_version: version,
                package_version,
                max_datagram_bytes: max_dg,
            },
        })
    }

    /// Execute a standalone `memoria` subcommand in `repo_root` with optional JSON stdin.
    pub fn run_json(
        &self,
        repo_root: &Path,
        args: &[&str],
        stdin_json: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, DecapodError> {
        let mut cmd = Command::new(&self.binary.executable_path);
        cmd.args(args)
            .current_dir(repo_root)
            .env("MEMORIA_AUTO_FETCH", "false")
            .env("MEMORIA_AUTO_MERGE", "false")
            .env("MEMORIA_AUTO_PUSH", "false")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = if let Some(val) = stdin_json {
            let bytes = serde_json::to_vec(val).map_err(|e| {
                DecapodError::ValidationError(format!("memoria request serialization failed: {e}"))
            })?;
            let mut child = cmd.stdin(Stdio::piped()).spawn().map_err(|e| {
                DecapodError::ValidationError(format!("failed to spawn memoria CLI: {e}"))
            })?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(&bytes).map_err(DecapodError::IoError)?;
            }
            child.wait_with_output().map_err(DecapodError::IoError)?
        } else {
            cmd.stdin(Stdio::null())
                .output()
                .map_err(DecapodError::IoError)?
        };

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CLI_FAILED: `memoria {}` failed ({}): {}",
                args.join(" "),
                output.status,
                stderr.trim()
            )));
        }

        serde_json::from_slice(&output.stdout).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_CLI_CORRUPT_OUTPUT: `memoria {}` returned non-JSON output: {e}",
                args.join(" ")
            ))
        })
    }

    /// Call `memoria status <rev>` on the governed repository.
    pub fn status(&self, repo_root: &Path, rev: &str) -> Result<serde_json::Value, DecapodError> {
        self.run_json(repo_root, &["status", rev], None)
    }

    /// Call `memoria query` by text or label against `<rev>`.
    pub fn query_by_label(
        &self,
        repo_root: &Path,
        rev: &str,
        label: &str,
    ) -> Result<serde_json::Value, DecapodError> {
        let req = serde_json::json!({
            "version": EXPECTED_MEMORIA_CLI_VERSION,
            "revision": rev,
            "label": label,
            "hops": 0,
            "filter": { "all": [] },
            "limit": 256
        });
        self.run_json(repo_root, &["query"], Some(&req))
    }

    /// Call `memoria query` by text against `<rev>`.
    pub fn query_by_text(
        &self,
        repo_root: &Path,
        rev: &str,
        text: &str,
    ) -> Result<serde_json::Value, DecapodError> {
        let req = serde_json::json!({
            "version": EXPECTED_MEMORIA_CLI_VERSION,
            "revision": rev,
            "text": text,
            "hops": 0,
            "filter": { "all": [] },
            "limit": 256
        });
        self.run_json(repo_root, &["query"], Some(&req))
    }

    /// Project the current active canonical entries into the project's Git ref
    /// (`refs/heads/memoria/decapod-project`) via standalone `memoria capture`.
    ///
    /// Never creates a nested `.git` repository; operates strictly on `repo_root`'s Git object
    /// store and local ref namespace.
    pub fn sync_entries_to_memoria_ref(
        &self,
        repo_root: &Path,
        entries: &[&MemoriaKnowledgeRecord],
    ) -> Result<Option<MemoriaCaptureReceipt>, DecapodError> {
        if entries.is_empty() {
            return Ok(None);
        }
        let head_out = Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .args(["rev-parse", "--verify", "HEAD^{commit}"])
            .output()
            .map_err(DecapodError::IoError)?;
        if !head_out.status.success() {
            // Unborn repository without an initial commit yet: canonical files in
            // `.decapod/memoria/` remain durable; Git ref projection activates once HEAD exists.
            return Ok(None);
        }
        let head_oid = String::from_utf8_lossy(&head_out.stdout).trim().to_string();

        // Remove stale pending branch ref so `memoria capture` atomically writes the fresh
        // canonical snapshot anchored to HEAD without creating a nested repo.
        let _ = Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .args(["update-ref", "-d", MEMORIA_PROJECT_GIT_REF])
            .output();

        let mut sources: BTreeMap<String, String> = BTreeMap::new();
        let mut times: BTreeMap<String, String> = BTreeMap::new();
        let mut labels: BTreeMap<String, String> = BTreeMap::new();
        labels.insert("1".to_string(), "decapod-knowledge".to_string());

        let mut next_source_id = 1u32;
        let mut source_map: BTreeMap<String, u32> = BTreeMap::new();
        let mut next_time_id = 1u32;
        let mut time_map: BTreeMap<String, u32> = BTreeMap::new();
        let mut next_label_id = 2u32;
        let mut label_map: BTreeMap<String, u32> = BTreeMap::new();
        label_map.insert("decapod-knowledge".to_string(), 1);

        let mut nodes = Vec::with_capacity(entries.len());
        let mut last_node_id = 0u32;
        for (idx, rec) in entries.iter().enumerate() {
            let node_id = (idx as u32) + 1;
            last_node_id = node_id;

            let prov = if rec.provenance.trim().is_empty() {
                "decapod:project".to_string()
            } else {
                rec.provenance.clone()
            };
            let src_id = *source_map.entry(prov.clone()).or_insert_with(|| {
                let id = next_source_id;
                next_source_id += 1;
                sources.insert(id.to_string(), prov.clone());
                id
            });

            let ts = if rec.created_at.trim().is_empty() {
                "0Z".to_string()
            } else {
                rec.created_at.clone()
            };
            let t_id = *time_map.entry(ts.clone()).or_insert_with(|| {
                let id = next_time_id;
                next_time_id += 1;
                times.insert(id.to_string(), ts.clone());
                id
            });

            let scope_label = format!("scope:{}", rec.scope);
            let scope_lid = *label_map
                .entry(scope_label.to_ascii_lowercase())
                .or_insert_with(|| {
                    let id = next_label_id;
                    next_label_id += 1;
                    labels.insert(id.to_string(), scope_label.clone());
                    id
                });

            // Memoria v2 datagram payload fits within 256-byte total wire budget (<= ~220 bytes UTF-8).
            let compact_payload = compact_datagram_payload(&rec.id, &rec.title, &rec.content);
            let maint = match rec.status.as_str() {
                "superseded" | "deprecated" => 3u8,
                "stale" => 2u8,
                _ => 0u8,
            };

            nodes.push(serde_json::json!({
                "id": node_id,
                "payload": compact_payload,
                "source": src_id,
                "time": t_id,
                "metadata": {
                    "maintenance_state": maint
                },
                "context": {
                    "provenance": prov,
                    "labels": [1, scope_lid],
                    "edges": []
                },
                "replaces": false
            }));
        }

        let capture_req = serde_json::json!({
            "version": EXPECTED_MEMORIA_CLI_VERSION,
            "base": head_oid,
            "branch": MEMORIA_PROJECT_BRANCH_NAME,
            "sources": sources,
            "times": times,
            "labels": labels,
            "nodes": nodes,
            "auto_fetch": false,
            "auto_merge": false,
            "auto_push": false
        });

        let resp = self.run_json(repo_root, &["capture"], Some(&capture_req))?;
        let commit = resp
            .get("commit")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let branch = resp
            .get("branch")
            .and_then(|v| v.as_str())
            .unwrap_or(MEMORIA_PROJECT_GIT_REF)
            .to_string();
        if commit.is_empty() {
            return Err(DecapodError::ValidationError(
                "MEMORIA_CLI_CORRUPT_OUTPUT: `memoria capture` did not return a commit OID".into(),
            ));
        }
        Ok(Some(MemoriaCaptureReceipt {
            binary_sha256: self.binary.binary_sha256.clone(),
            commit,
            branch,
            base: head_oid,
            node_id: last_node_id,
        }))
    }

    /// Read permitted advisory facts captured directly via standalone `memoria` CLI on
    /// project-local `refs/heads/memoria/*` refs (excluding Decapod's own projection ref).
    pub fn read_external_memoria_advisory_records(
        &self,
        repo_root: &Path,
        query: Option<&str>,
    ) -> Result<Vec<MemoriaKnowledgeRecord>, DecapodError> {
        let refs_out = Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .args(["for-each-ref", "--format=%(refname)", "refs/heads/memoria/"])
            .output()
            .map_err(DecapodError::IoError)?;
        if !refs_out.status.success() {
            return Ok(Vec::new());
        }

        let mut records = Vec::new();
        let mut seen_ids = BTreeSet::new();
        for refname in String::from_utf8_lossy(&refs_out.stdout)
            .lines()
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != MEMORIA_PROJECT_GIT_REF)
        {
            let status_val = match self.status(repo_root, refname) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if status_val.get("empty").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let query_res = if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
                self.query_by_text(repo_root, refname, q)
                    .or_else(|_| self.query_by_label(repo_root, refname, "decapod-knowledge"))
            } else {
                // Discover any nodes via label or status
                self.query_by_label(repo_root, refname, "decapod-knowledge")
            };
            let val = match query_res {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(nodes) = val.get("nodes").and_then(|v| v.as_array()) else {
                continue;
            };
            for node in nodes {
                let node_id = node.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                let payload = node
                    .get("payload")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if payload.is_empty() || payload == "[REDACTED]" {
                    continue;
                }
                let maint = node
                    .get("metadata")
                    .and_then(|m| m.get("maintenance_state"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if maint == 3 {
                    // Superseded / redacted in Memoria -> do not surface as active.
                    continue;
                }
                let provenance = node
                    .get("provenance")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("memoria:cli")
                    .to_string();
                let created_at = node
                    .get("time")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(crate::core::time::now_epoch_z);

                let ref_slug = refname
                    .strip_prefix("refs/heads/memoria/")
                    .unwrap_or(refname)
                    .replace('/', "_");
                let entry_id = format!("memoria/{ref_slug}/node-{node_id}");
                if !seen_ids.insert(entry_id.clone()) {
                    continue;
                }

                records.push(MemoriaKnowledgeRecord {
                    id: entry_id,
                    title: format!("Memoria advisory node #{node_id} ({ref_slug})"),
                    content: payload,
                    provenance,
                    claim_id: None,
                    tags: "memoria-cli,advisory".to_string(),
                    created_at,
                    updated_at: None,
                    dir_path: ".decapod/memoria".to_string(),
                    scope: "repo".to_string(),
                    status: "active".to_string(),
                    merge_key: String::new(),
                    supersedes_id: None,
                    ttl_policy: "persistent".to_string(),
                    expires_ts: None,
                    post_cutover_write: true,
                    restricted: false,
                    semantic: None,
                });
            }
        }
        Ok(records)
    }
}

fn compact_datagram_payload(id: &str, title: &str, content: &str) -> String {
    let raw = format!("[{id}] {title}: {content}");
    const MAX_BYTES: usize = 200;
    if raw.len() <= MAX_BYTES {
        return raw;
    }
    let mut end = MAX_BYTES;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    raw[..end].to_string()
}

fn find_executable_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

// ============================================================================
// 4. Canonical Repository-Owned Memoria Store (<repo>/.decapod/memoria/)
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MigrationStage {
    LegacySqliteAuthoritative,
    ShadowReadActive,
    MemoriaAuthoritative,
    RolledBackToLegacy,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthoritativeWriter {
    LegacySqlite,
    Memoria,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationState {
    pub schema_version: String,
    pub repo_id: String,
    pub stage: MigrationStage,
    pub authoritative_writer: AuthoritativeWriter,
    pub generation: u64,
    pub last_snapshot_id: Option<String>,
    pub last_snapshot_sha256: Option<String>,
    pub last_shadow_equivalent: bool,
    pub cutover_sequence: Option<u64>,
    #[serde(default)]
    pub require_standalone_cli: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_cli_binary_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_memoria_ref_commit: Option<String>,
    pub updated_at: String,
}

/// Canonical 8-class epistemic taxonomy (#2626).
/// Repetition, ranking, model confidence, or direct edits to a note can never
/// elevate a record's epistemic class; only an explicit bound promotion event can.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicClass {
    #[default]
    Observation,
    Inference,
    Unknown,
    DisputedClaim,
    OneOffCorrection,
    CandidateLesson,
    ApprovedConvention,
    BindingPolicy,
}

impl EpistemicClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observation => "observation",
            Self::Inference => "inference",
            Self::Unknown => "unknown",
            Self::DisputedClaim => "disputed_claim",
            Self::OneOffCorrection => "one_off_correction",
            Self::CandidateLesson => "candidate_lesson",
            Self::ApprovedConvention => "approved_convention",
            Self::BindingPolicy => "binding_policy",
        }
    }

    pub fn is_binding_or_approved(self) -> bool {
        matches!(self, Self::ApprovedConvention | Self::BindingPolicy)
    }

    pub fn authority_rank(self) -> u8 {
        match self {
            Self::BindingPolicy => 0,
            Self::ApprovedConvention => 1,
            Self::CandidateLesson => 2,
            Self::OneOffCorrection => 3,
            Self::Observation => 4,
            Self::Inference => 5,
            Self::DisputedClaim => 6,
            Self::Unknown => 7,
        }
    }
}

/// Structured epistemic, temporal, scope, and dependency metadata persisted losslessly
/// alongside each canonical `.decapod/memoria/entries/<sha256>.json` record (#2625/#2626).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct KnowledgeSemanticMeta {
    #[serde(default)]
    pub epistemic_class: EpistemicClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supporting_evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependency_conditions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_effective_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_alternatives: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reconsider_if: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symptom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_id: Option<String>,
}

/// Lossless canonical knowledge record stored under `.decapod/memoria/entries/<sha256>.json`
/// (or `.decapod/memoria/.local/restricted/<sha256>.json` when `restricted == true`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaKnowledgeRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    pub provenance: String,
    pub claim_id: Option<String>,
    #[serde(default)]
    pub tags: String,
    pub created_at: String,
    pub updated_at: Option<String>,
    #[serde(default)]
    pub dir_path: String,
    pub scope: String,
    pub status: String,
    #[serde(default)]
    pub merge_key: String,
    pub supersedes_id: Option<String>,
    pub ttl_policy: String,
    pub expires_ts: Option<String>,
    #[serde(default)]
    pub post_cutover_write: bool,
    /// Restricted entries are kept out of tracked Git history under `.local/restricted/`
    /// until explicitly eligible.
    #[serde(default)]
    pub restricted: bool,
    /// Optional epistemic/temporal/dependency/scope metadata (#2625/#2626).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<KnowledgeSemanticMeta>,
}

impl MemoriaKnowledgeRecord {
    pub fn to_knowledge_entry(&self) -> KnowledgeEntry {
        KnowledgeEntry {
            id: self.id.clone(),
            title: self.title.clone(),
            content: self.content.clone(),
            provenance: self.provenance.clone(),
            claim_id: self.claim_id.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            status: self.status.clone(),
            merge_key: if self.merge_key.is_empty() {
                None
            } else {
                Some(self.merge_key.clone())
            },
            ttl_policy: self.ttl_policy.clone(),
            expires_ts: self.expires_ts.clone(),
            supersedes_id: self.supersedes_id.clone(),
            recency_score: None,
        }
    }

    pub fn is_restricted_for_git(&self) -> bool {
        if self.restricted {
            return true;
        }
        let scope_lc = self.scope.to_ascii_lowercase();
        if scope_lc == "restricted" || scope_lc == "private" || scope_lc == "local-only" {
            return true;
        }
        self.tags.split(',').any(|t| {
            matches!(
                t.trim().to_ascii_lowercase().as_str(),
                "restricted" | "private" | "local-only"
            )
        })
    }
}

/// Immutable knowledge event stored under `.decapod/memoria/events/<event_id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaKnowledgeEvent {
    pub event_id: String,
    pub ts: String,
    pub event_type: String,
    pub actor: String,
    pub subject_kind: Option<String>,
    pub subject_id: Option<String>,
    pub payload: serde_json::Value,
    #[serde(default)]
    pub post_cutover_write: bool,
}

/// Immutable revocation tombstone stored under `.decapod/memoria/revocations/<sha256>.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaRevocationRecord {
    pub entry_id: String,
    pub revoked_at: String,
    pub actor: String,
    pub reason: String,
    pub event_id: String,
    #[serde(default)]
    pub post_cutover_write: bool,
}

#[derive(Debug, Clone)]
pub struct MaterializedMemoriaState {
    pub entries: BTreeMap<String, MemoriaKnowledgeRecord>,
    pub events: Vec<MemoriaKnowledgeEvent>,
    /// entry_id -> (revoked_at, actor, reason, post_cutover_write)
    pub revoked_ids: BTreeMap<String, (String, String, String, bool)>,
    pub last_sequence: u64,
}

/// Disposable local index stored under `.decapod/memoria/.local/index.json` (gitignored).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalMemoriaIndex {
    pub schema_version: String,
    pub repo_id: String,
    pub entry_count: usize,
    pub active_entry_ids: Vec<String>,
    pub revoked_entry_ids: Vec<String>,
    pub event_count: usize,
    pub canonical_digest_sha256: String,
}

/// Repository-owned Memoria store bound strictly to `<repository-root>/.decapod/memoria/`.
#[derive(Debug, Clone)]
pub struct RepoMemoriaStore {
    pub repo_root: PathBuf,
    pub dir: PathBuf,
    pub repo_id: String,
    pub is_linked_worktree: bool,
}

/// Backwards-compatible type alias for existing callers/tests.
pub type MemoriaRepoStore = RepoMemoriaStore;

/// Bounded read-only project Memoria trace payload (#2737).
pub(crate) struct ProjectTraceData {
    pub source_digest: String,
    pub support_state: String,
    pub visible_corrections: Vec<serde_json::Value>,
    pub derived_dependents: Vec<serde_json::Value>,
    pub withheld_intermediate_detected: bool,
    pub events: Vec<(String, serde_json::Value)>,
}

/// Only an explicit legacy manifest permits a read from the legacy stream.
/// Missing, unreadable, inconsistent, and concurrently replaced stores are unavailable.
pub(crate) enum TraceSource {
    Legacy,
    Project(ProjectTraceData),
}

impl RepoMemoriaStore {
    /// Read a single visible item, visible local correction paths, bounded two-hop derivations,
    /// and a bounded set of stage-observation event envelopes without initializing a store,
    /// taking a writer lock, or reading private/revoked entries (#2737).
    pub(crate) fn trace_source(
        loc: ResolvedMemoriaLocation,
        id: &str,
        scope: &str,
    ) -> Option<TraceSource> {
        let store = Self {
            repo_root: loc.repo_root,
            dir: loc.memoria_dir,
            repo_id: loc.repo_id,
            is_linked_worktree: loc.is_linked_worktree,
        };
        let mut remaining = 4_u64 * 1024 * 1024;
        let mut read = |path: &Path| -> Option<Vec<u8>> {
            validate_confined_memoria_path(&store.repo_root, path).ok()?;
            if !fs::symlink_metadata(path).ok()?.is_file() {
                return None;
            }
            let mut buf = Vec::new();
            File::open(path)
                .ok()?
                .take(remaining.min(256 * 1024) + 1)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() > 256 * 1024 {
                return None;
            }
            remaining = remaining.checked_sub(buf.len() as u64)?;
            Some(buf)
        };
        let manifest = read(&store.state_path())?;
        let state: MigrationState = serde_json::from_slice(&manifest).ok()?;
        if state.repo_id != store.repo_id || state.schema_version != REPO_MEMORIA_SCHEMA_VERSION {
            return None;
        }
        if state.authoritative_writer == AuthoritativeWriter::LegacySqlite {
            return (state.stage != MigrationStage::MemoriaAuthoritative)
                .then_some(TraceSource::Legacy);
        }
        if state.stage != MigrationStage::MemoriaAuthoritative || state.require_standalone_cli {
            return None;
        }
        let entry_path = store.entry_file_path(id, false);
        let entry = read(&entry_path)?;
        let record: MemoriaKnowledgeRecord = serde_json::from_slice(&entry).ok()?;
        // Preserve storage movement (`archived`) and recall suppression (`suppressed`) as visible
        // lifecycle states while strictly hiding restricted, expired, or revoked/withdrawn records.
        if record.id != id
            || record.scope != scope
            || record.is_restricted_for_git()
            || !matches!(
                record.status.as_str(),
                "active" | "superseded" | "archived" | "suppressed"
            )
            || record.expires_ts.is_some()
        {
            return None;
        }
        let events_dir = store.events_dir();
        validate_confined_memoria_path(&store.repo_root, &events_dir).ok()?;
        let mut events = Vec::new();
        for (index, file) in fs::read_dir(&events_dir).ok()?.enumerate() {
            if index >= 2048 {
                return None;
            }
            let path = file.ok()?.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let event: MemoriaKnowledgeEvent = serde_json::from_slice(&read(&path)?).ok()?;
            if event.event_type == "knowledge.decision_revoked" && event.payload["entry_id"] == id {
                return None;
            }
            if event.event_type == "knowledge.stage_observation"
                && event.subject_id.as_deref() == Some(id)
            {
                events.push((event.event_id, event.payload));
            }
        }
        for path in [
            store.entry_file_path(id, true),
            store.revocation_file_path(id),
        ] {
            validate_confined_memoria_path(&store.repo_root, &path).ok()?;
            if path.try_exists().ok()? {
                return None;
            }
        }

        // Bounded scan of visible entries in `.decapod/memoria/entries/` for:
        // (1) visible local correction paths (`supersedes_id == Some(id)` or `record.supersedes_id`)
        // (2) two-hop summary derivations (`semantic.depends_on_ids`) and withheld intermediates.
        let mut visible_entries: BTreeMap<String, MemoriaKnowledgeRecord> = BTreeMap::new();
        let mut withheld_ids: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        let entries_dir = store.entries_dir();
        if entries_dir.is_dir()
            && validate_confined_memoria_path(&store.repo_root, &entries_dir).is_ok()
        {
            for (idx, file) in fs::read_dir(&entries_dir).ok()?.enumerate() {
                if idx >= 2048 {
                    break;
                }
                let path = file.ok()?.path();
                if path.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                let Some(raw) = read(&path) else {
                    break;
                };
                if let Ok(other) = serde_json::from_slice::<MemoriaKnowledgeRecord>(&raw) {
                    if other.scope != scope {
                        continue;
                    }
                    let rev_path = store.revocation_file_path(&other.id);
                    let is_revoked = validate_confined_memoria_path(&store.repo_root, &rev_path)
                        .ok()
                        .and_then(|_| rev_path.try_exists().ok())
                        .unwrap_or(false);
                    if other.is_restricted_for_git() || is_revoked || other.expires_ts.is_some() {
                        withheld_ids.insert(other.id);
                    } else {
                        visible_entries.insert(other.id.clone(), other);
                    }
                }
            }
        }
        // Also detect restricted entries under `.local/restricted/` without ever reading their payloads!
        let restricted_dir = store.restricted_dir();
        let restricted_dir_has_entries = restricted_dir.is_dir()
            && fs::read_dir(&restricted_dir)
                .ok()
                .is_some_and(|mut it| it.next().is_some());

        let mut visible_corrections = Vec::new();
        if let Some(ref prev_id) = record.supersedes_id {
            visible_corrections.push(serde_json::json!({
                "direction": "supersedes",
                "target_item_id": prev_id,
                "target_revision": visible_entries
                    .get(prev_id)
                    .and_then(|r| r.semantic.as_ref().and_then(|s| s.revision_id.clone())),
            }));
        }
        for other in visible_entries.values() {
            if other.supersedes_id.as_deref() == Some(id) {
                visible_corrections.push(serde_json::json!({
                    "direction": "superseded_by",
                    "target_item_id": other.id,
                    "target_revision": other.semantic.as_ref().and_then(|s| s.revision_id.clone()),
                    "status": other.status,
                }));
            }
        }

        // Two-hop derivation trace over `semantic.depends_on_ids`:
        // Hop 1: visible items directly citing `id`
        // Hop 2: visible items citing a Hop-1 item (or a withheld intermediate!)
        let mut hop1_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut derived_dependents = Vec::new();
        let mut withheld_intermediate_detected = false;

        for other in visible_entries.values() {
            if other.id == id {
                continue;
            }
            let deps = other
                .semantic
                .as_ref()
                .map(|s| s.depends_on_ids.as_slice())
                .unwrap_or(&[]);
            if deps.iter().any(|d| d == id) {
                hop1_ids.insert(other.id.clone());
                let other_grounds: Vec<&String> =
                    deps.iter().filter(|d| d.as_str() != id).collect();
                let independently_supported = other_grounds.iter().any(|g| {
                    visible_entries
                        .get(g.as_str())
                        .is_some_and(|e| e.status == "active")
                });
                derived_dependents.push(serde_json::json!({
                    "item_id": other.id,
                    "item_revision": other.semantic.as_ref().and_then(|s| s.revision_id.clone()),
                    "hop": 1,
                    "sole_ground": other_grounds.is_empty(),
                    "independently_supported": independently_supported,
                }));
            }
        }
        for other in visible_entries.values() {
            if other.id == id || hop1_ids.contains(&other.id) {
                continue;
            }
            let deps = other
                .semantic
                .as_ref()
                .map(|s| s.depends_on_ids.as_slice())
                .unwrap_or(&[]);
            let via_hop1 = deps.iter().any(|d| hop1_ids.contains(d));
            let cites_withheld_or_missing = deps.iter().any(|d| {
                withheld_ids.contains(d)
                    || (!visible_entries.contains_key(d) && d != id && restricted_dir_has_entries)
            });
            if cites_withheld_or_missing {
                withheld_intermediate_detected = true;
            }
            if via_hop1 {
                let extra_active = deps.iter().any(|d| {
                    !hop1_ids.contains(d)
                        && d != id
                        && visible_entries.get(d).is_some_and(|e| e.status == "active")
                });
                derived_dependents.push(serde_json::json!({
                    "item_id": other.id,
                    "item_revision": other.semantic.as_ref().and_then(|s| s.revision_id.clone()),
                    "hop": 2,
                    "sole_ground": !extra_active && deps.len() == 1,
                    "independently_supported": extra_active,
                }));
            }
        }

        if read(&entry_path)? != entry || read(&store.state_path())? != manifest {
            return None;
        }
        Some(TraceSource::Project(ProjectTraceData {
            source_digest: sha256_hex(&entry),
            support_state: record.status,
            visible_corrections,
            derived_dependents,
            withheld_intermediate_detected,
            events,
        }))
    }

    /// Open or initialize the repository-owned Memoria store at `<repo_root>/.decapod/memoria/`.
    ///
    /// Resolves the active governed checkout explicitly (including nested directories and
    /// linked Git worktrees) and enforces path/symlink/no-nested-git/no-personal-store guards.
    pub fn open_project(start_dir: &Path) -> Result<Self, DecapodError> {
        let loc = resolve_project_memoria_root(start_dir)?;
        Self::open_validated(loc)
    }

    /// Backwards-compatible constructor (`open(repo_root, _data_root)`): ALWAYS binds to
    /// `<repo_root>/.decapod/memoria/` rather than `<data_root>/memoria_knowledge`.
    pub fn open(repo_root: &Path, _data_root: &Path) -> Result<Self, DecapodError> {
        Self::open_project(repo_root)
    }

    /// Open at an explicit directory inside `repo_root` (validating confinement & symlink safety).
    pub fn open_at(repo_root: &Path, dir: &Path) -> Result<Self, DecapodError> {
        validate_confined_memoria_path(repo_root, dir)?;
        let repo_id = canonical_repo_identity(repo_root)?;
        let dot_git = repo_root.join(".git");
        let is_linked_worktree = fs::symlink_metadata(&dot_git)
            .map(|m| m.is_file())
            .unwrap_or(false);
        Self::open_validated(ResolvedMemoriaLocation {
            repo_root: fs::canonicalize(repo_root).map_err(DecapodError::IoError)?,
            memoria_dir: dir.to_path_buf(),
            repo_id,
            is_linked_worktree,
        })
    }

    /// Idempotent initialization used by `decapod init` / `scaffold_project_entrypoints`.
    pub fn init_idempotent(repo_root: &Path) -> Result<Self, DecapodError> {
        // Only initialize when `repo_root` is a valid Git working tree.
        Self::open_project(repo_root)
    }

    fn open_validated(loc: ResolvedMemoriaLocation) -> Result<Self, DecapodError> {
        validate_confined_memoria_path(&loc.repo_root, &loc.memoria_dir)?;
        fs::create_dir_all(&loc.memoria_dir).map_err(DecapodError::IoError)?;
        for sub in TRACKED_MEMORIA_SUBDIRS {
            fs::create_dir_all(loc.memoria_dir.join(sub)).map_err(DecapodError::IoError)?;
        }
        for sub in IGNORED_MEMORIA_LOCAL_SUBDIRS {
            fs::create_dir_all(loc.memoria_dir.join(sub)).map_err(DecapodError::IoError)?;
        }

        let store = Self {
            repo_root: loc.repo_root,
            dir: loc.memoria_dir,
            repo_id: loc.repo_id,
            is_linked_worktree: loc.is_linked_worktree,
        };

        let manifest_path = store.state_path();
        if !manifest_path.exists() {
            let initial = MigrationState {
                schema_version: REPO_MEMORIA_SCHEMA_VERSION.to_string(),
                repo_id: store.repo_id.clone(),
                stage: MigrationStage::LegacySqliteAuthoritative,
                authoritative_writer: AuthoritativeWriter::LegacySqlite,
                generation: 0,
                last_snapshot_id: None,
                last_snapshot_sha256: None,
                last_shadow_equivalent: false,
                cutover_sequence: None,
                require_standalone_cli: false,
                last_cli_binary_sha256: None,
                last_memoria_ref_commit: None,
                updated_at: crate::core::time::now_epoch_z(),
            };
            store.write_state_atomic(&initial)?;
        } else {
            let existing = store.load_state()?;
            if existing.repo_id != store.repo_id
                && !existing.repo_id.starts_with("unborn-")
                && !store.repo_id.starts_with("unborn-")
            {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_FORK_ISOLATION_VIOLATION: store repo_id '{}' does not match repository '{}'",
                    existing.repo_id, store.repo_id
                )));
            }
        }
        Ok(store)
    }

    /// Check whether `<repo_root>/.decapod/memoria/` exists and is currently authoritative.
    ///
    /// Fails closed if `manifest.json` exists and is corrupt/unreadable or if `.decapod/memoria`
    /// violates confinement/symlink invariants — never silently falls back to legacy SQLite.
    pub fn is_authoritative_for_repo(repo_root: &Path) -> Result<bool, DecapodError> {
        let memoria_dir = repo_root.join(".decapod").join("memoria");
        if is_symlink_path(&repo_root.join(".decapod"))? || is_symlink_path(&memoria_dir)? {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_SYMLINK_FORBIDDEN: '{}' must not be a symlink",
                memoria_dir.display()
            )));
        }
        let manifest = memoria_dir.join("manifest.json");
        if !manifest.exists() {
            return Ok(false);
        }
        let raw = fs::read_to_string(&manifest).map_err(DecapodError::IoError)?;
        let state: MigrationState = serde_json::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_STORE_CORRUPT: invalid manifest '{}': {e}",
                manifest.display()
            ))
        })?;
        Ok(state.authoritative_writer == AuthoritativeWriter::Memoria)
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("manifest.json")
    }

    pub fn entries_dir(&self) -> PathBuf {
        self.dir.join("entries")
    }

    pub fn events_dir(&self) -> PathBuf {
        self.dir.join("events")
    }

    pub fn revocations_dir(&self) -> PathBuf {
        self.dir.join("revocations")
    }

    pub fn local_dir(&self) -> PathBuf {
        self.dir.join(".local")
    }

    pub fn restricted_dir(&self) -> PathBuf {
        self.local_dir().join("restricted")
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.local_dir().join("snapshots")
    }

    pub fn index_path(&self) -> PathBuf {
        self.local_dir().join("index.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.local_dir().join("writer.lock")
    }

    fn entry_file_path(&self, id: &str, restricted: bool) -> PathBuf {
        let slug = sha256_hex(id.as_bytes());
        if restricted {
            self.restricted_dir().join(format!("{slug}.json"))
        } else {
            self.entries_dir().join(format!("{slug}.json"))
        }
    }

    fn event_file_path(&self, event_id: &str) -> PathBuf {
        let safe: String = event_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.events_dir().join(format!("{safe}.json"))
    }

    fn revocation_file_path(&self, entry_id: &str) -> PathBuf {
        let slug = sha256_hex(entry_id.as_bytes());
        self.revocations_dir().join(format!("{slug}.json"))
    }

    pub(crate) fn with_writer_lock<T>(
        &self,
        f: impl FnOnce() -> Result<T, DecapodError>,
    ) -> Result<T, DecapodError> {
        fs::create_dir_all(self.local_dir()).map_err(DecapodError::IoError)?;
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.lock_path())
            .map_err(DecapodError::IoError)?;
        lock_file.lock_exclusive().map_err(DecapodError::IoError)?;
        let res = f();
        let _ = lock_file.unlock();
        res
    }

    pub fn load_state(&self) -> Result<MigrationState, DecapodError> {
        let raw = fs::read_to_string(self.state_path()).map_err(DecapodError::IoError)?;
        serde_json::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_STORE_CORRUPT: invalid manifest '{}': {e}",
                self.state_path().display()
            ))
        })
    }

    fn write_json_atomic<T: Serialize>(&self, path: &Path, val: &T) -> Result<(), DecapodError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(val).map_err(|e| {
            DecapodError::ValidationError(format!("failed to serialize memoria JSON: {e}"))
        })?;
        fs::write(&tmp, bytes).map_err(DecapodError::IoError)?;
        fs::rename(&tmp, path).map_err(DecapodError::IoError)?;
        Ok(())
    }

    pub(crate) fn write_state_atomic(&self, state: &MigrationState) -> Result<(), DecapodError> {
        self.write_json_atomic(&self.state_path(), state)
    }

    /// Enable or disable mandatory standalone `memoria` CLI enforcement on this store.
    pub fn set_require_standalone_cli(
        &self,
        required: bool,
    ) -> Result<MigrationState, DecapodError> {
        self.with_writer_lock(|| {
            let mut state = self.load_state()?;
            state.require_standalone_cli = required;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(state)
        })
    }

    /// Materialize the canonical state from tracked files in `.decapod/memoria/` (plus any
    /// local restricted holding files). Rejects corrupt or partial JSON files fail-closed.
    pub fn materialize_state(&self) -> Result<MaterializedMemoriaState, DecapodError> {
        validate_confined_memoria_path(&self.repo_root, &self.dir)?;

        let mut entries: BTreeMap<String, MemoriaKnowledgeRecord> = BTreeMap::new();
        for dir in [self.entries_dir(), self.restricted_dir()] {
            if !dir.exists() {
                continue;
            }
            for entry in fs::read_dir(&dir).map_err(DecapodError::IoError)? {
                let entry = entry.map_err(DecapodError::IoError)?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if is_symlink_path(&path)? {
                    return Err(DecapodError::ValidationError(format!(
                        "MEMORIA_SYMLINK_FORBIDDEN: entry file '{}' must not be a symlink",
                        path.display()
                    )));
                }
                let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
                let rec: MemoriaKnowledgeRecord = serde_json::from_str(&raw).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "MEMORIA_STORE_CORRUPT: invalid entry record '{}': {e}",
                        path.display()
                    ))
                })?;
                entries.insert(rec.id.clone(), rec);
            }
        }

        let mut events_by_id: BTreeMap<String, MemoriaKnowledgeEvent> = BTreeMap::new();
        let mut revoked_ids: BTreeMap<String, (String, String, String, bool)> = BTreeMap::new();

        if self.events_dir().exists() {
            for entry in fs::read_dir(self.events_dir()).map_err(DecapodError::IoError)? {
                let entry = entry.map_err(DecapodError::IoError)?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if is_symlink_path(&path)? {
                    return Err(DecapodError::ValidationError(format!(
                        "MEMORIA_SYMLINK_FORBIDDEN: event file '{}' must not be a symlink",
                        path.display()
                    )));
                }
                let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
                let ev: MemoriaKnowledgeEvent = serde_json::from_str(&raw).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "MEMORIA_STORE_CORRUPT: invalid event record '{}': {e}",
                        path.display()
                    ))
                })?;
                if ev.event_type == "knowledge.decision_revoked"
                    && let Some(eid) = ev.payload.get("entry_id").and_then(|v| v.as_str())
                {
                    let rev_at = ev
                        .payload
                        .get("decision_revoked_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&ev.ts)
                        .to_string();
                    let reason = ev
                        .payload
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("revoked")
                        .to_string();
                    revoked_ids.insert(
                        eid.to_string(),
                        (rev_at, ev.actor.clone(), reason, ev.post_cutover_write),
                    );
                }
                events_by_id.insert(ev.event_id.clone(), ev);
            }
        }

        if self.revocations_dir().exists() {
            for entry in fs::read_dir(self.revocations_dir()).map_err(DecapodError::IoError)? {
                let entry = entry.map_err(DecapodError::IoError)?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if is_symlink_path(&path)? {
                    return Err(DecapodError::ValidationError(format!(
                        "MEMORIA_SYMLINK_FORBIDDEN: revocation file '{}' must not be a symlink",
                        path.display()
                    )));
                }
                let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
                let rev: MemoriaRevocationRecord = serde_json::from_str(&raw).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "MEMORIA_STORE_CORRUPT: invalid revocation record '{}': {e}",
                        path.display()
                    ))
                })?;
                if let Some(existing) = entries.get_mut(&rev.entry_id) {
                    if existing.status != "deprecated" {
                        existing.status = "deprecated".to_string();
                        existing.updated_at = Some(rev.revoked_at.clone());
                    }
                    if rev.post_cutover_write {
                        existing.post_cutover_write = true;
                    }
                }
                revoked_ids.insert(
                    rev.entry_id.clone(),
                    (
                        rev.revoked_at.clone(),
                        rev.actor.clone(),
                        rev.reason.clone(),
                        rev.post_cutover_write,
                    ),
                );
                events_by_id
                    .entry(rev.event_id.clone())
                    .or_insert_with(|| MemoriaKnowledgeEvent {
                        event_id: rev.event_id.clone(),
                        ts: rev.revoked_at.clone(),
                        event_type: "knowledge.decision_revoked".to_string(),
                        actor: rev.actor.clone(),
                        subject_kind: Some("knowledge".to_string()),
                        subject_id: Some(rev.entry_id.clone()),
                        payload: serde_json::json!({
                            "event_id": rev.event_id,
                            "ts": rev.revoked_at,
                            "event_type": "knowledge.decision_revoked",
                            "actor": rev.actor,
                            "entry_id": rev.entry_id,
                            "decision_revoked_at": rev.revoked_at,
                            "authorized_by": rev.actor,
                            "reason": rev.reason,
                        }),
                        post_cutover_write: rev.post_cutover_write,
                    });
            }
        }

        let last_sequence = (entries.len() + events_by_id.len() + revoked_ids.len()) as u64;
        Ok(MaterializedMemoriaState {
            entries,
            events: events_by_id.into_values().collect(),
            revoked_ids,
            last_sequence,
        })
    }

    /// Rebuild the disposable local index (`.decapod/memoria/.local/index.json`) from
    /// tracked canonical files (e.g., on a fresh offline clone).
    pub fn rebuild_index(&self) -> Result<LocalMemoriaIndex, DecapodError> {
        let mat = self.materialize_state()?;
        let active_entry_ids: Vec<String> = mat
            .entries
            .values()
            .filter(|e| e.status == "active" && !mat.revoked_ids.contains_key(&e.id))
            .map(|e| e.id.clone())
            .collect();
        let revoked_entry_ids: Vec<String> = mat.revoked_ids.keys().cloned().collect();
        let canonical_bytes = serde_json::to_vec(&(&mat.entries, &mat.events, &revoked_entry_ids))
            .map_err(|e| {
                DecapodError::ValidationError(format!("index canonicalization failed: {e}"))
            })?;
        let index = LocalMemoriaIndex {
            schema_version: REPO_MEMORIA_SCHEMA_VERSION.to_string(),
            repo_id: self.repo_id.clone(),
            entry_count: mat.entries.len(),
            active_entry_ids,
            revoked_entry_ids,
            event_count: mat.events.len(),
            canonical_digest_sha256: format!("sha256:{}", sha256_hex(&canonical_bytes)),
        };
        self.write_json_atomic(&self.index_path(), &index)?;
        Ok(index)
    }

    /// Resolve the standalone `memoria` CLI adapter if required by store policy or configured
    /// via `DECAPOD_MEMORIA_BIN` / `MEMORIA_BIN`.
    fn maybe_cli_adapter(
        &self,
        state: &MigrationState,
    ) -> Result<Option<MemoriaCliAdapter>, DecapodError> {
        let env_configured = std::env::var("DECAPOD_MEMORIA_BIN")
            .or_else(|_| std::env::var("MEMORIA_BIN"))
            .is_ok_and(|v| !v.trim().is_empty());
        if state.require_standalone_cli || env_configured {
            let adapter = MemoriaCliAdapter::resolve_and_verify(&self.repo_root, None)?;
            Ok(Some(adapter))
        } else {
            Ok(None)
        }
    }

    /// Write an entry when Memoria is the authoritative writer.
    /// Enforces single-writer stage discipline, optional generation CAS, restricted-data
    /// isolation, and standalone `memoria` CLI contract/capture when enabled.
    pub fn write_entry_authoritative(
        &self,
        mut record: MemoriaKnowledgeRecord,
        expected_generation: Option<u64>,
    ) -> Result<MigrationState, DecapodError> {
        self.with_writer_lock(|| {
            let mut state = self.load_state()?;
            if state.authoritative_writer != AuthoritativeWriter::Memoria {
                return Err(DecapodError::ValidationError(format!(
                    "SINGLE_WRITER_VIOLATION: Memoria is not the authoritative writer in stage {:?}",
                    state.stage
                )));
            }
            if let Some(exp) = expected_generation
                && state.generation != exp
            {
                return Err(DecapodError::ValidationError(format!(
                    "VERSION_SKEW_DETECTED: expected generation {exp}, found {}",
                    state.generation
                )));
            }
            // Verify CLI contract BEFORE mutating canonical state if CLI is required/configured.
            let cli = self.maybe_cli_adapter(&state)?;

            record.post_cutover_write = true;
            let restricted = record.is_restricted_for_git();
            record.restricted = restricted;
            let target_path = self.entry_file_path(&record.id, restricted);
            let other_path = self.entry_file_path(&record.id, !restricted);
            self.write_json_atomic(&target_path, &record)?;
            if other_path.exists() {
                let _ = fs::remove_file(&other_path);
            }

            if let Some(adapter) = cli {
                let mat = self.materialize_state()?;
                let public_entries: Vec<&MemoriaKnowledgeRecord> = mat
                    .entries
                    .values()
                    .filter(|r| !r.is_restricted_for_git())
                    .collect();
                if let Some(receipt) =
                    adapter.sync_entries_to_memoria_ref(&self.repo_root, &public_entries)?
                {
                    state.last_cli_binary_sha256 = Some(receipt.binary_sha256);
                    state.last_memoria_ref_commit = Some(receipt.commit);
                } else {
                    state.last_cli_binary_sha256 = Some(adapter.binary.binary_sha256);
                }
            }

            state.generation += 1;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(state)
        })
    }

    /// Append an immutable knowledge event when Memoria is authoritative.
    pub fn append_event_authoritative(
        &self,
        mut ev: MemoriaKnowledgeEvent,
    ) -> Result<MigrationState, DecapodError> {
        self.with_writer_lock(|| {
            let mut state = self.load_state()?;
            if state.authoritative_writer != AuthoritativeWriter::Memoria {
                return Err(DecapodError::ValidationError(format!(
                    "SINGLE_WRITER_VIOLATION: Memoria is not the authoritative writer in stage {:?}",
                    state.stage
                )));
            }
            ev.post_cutover_write = true;
            let path = self.event_file_path(&ev.event_id);
            self.write_json_atomic(&path, &ev)?;
            state.generation += 1;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(state)
        })
    }

    /// Revoke an entry when Memoria is authoritative. Writes an immutable revocation tombstone
    /// under `.decapod/memoria/revocations/` so stale branches can never reactivate it.
    pub fn revoke_entry_authoritative(
        &self,
        entry_id: &str,
        actor: &str,
        reason: &str,
        revoked_at: &str,
    ) -> Result<MigrationState, DecapodError> {
        self.with_writer_lock(|| {
            let mut state = self.load_state()?;
            if state.authoritative_writer != AuthoritativeWriter::Memoria {
                return Err(DecapodError::ValidationError(format!(
                    "SINGLE_WRITER_VIOLATION: Memoria is not the authoritative writer in stage {:?}",
                    state.stage
                )));
            }
            let cli = self.maybe_cli_adapter(&state)?;

            let event_id = crate::core::ulid::new_ulid();
            let rev = MemoriaRevocationRecord {
                entry_id: entry_id.to_string(),
                revoked_at: revoked_at.to_string(),
                actor: actor.to_string(),
                reason: reason.to_string(),
                event_id: event_id.clone(),
                post_cutover_write: true,
            };
            self.write_json_atomic(&self.revocation_file_path(entry_id), &rev)?;

            // Also update the entry status to deprecated if present.
            for restricted in [false, true] {
                let p = self.entry_file_path(entry_id, restricted);
                if p.exists() {
                    let raw = fs::read_to_string(&p).map_err(DecapodError::IoError)?;
                    let mut rec: MemoriaKnowledgeRecord = serde_json::from_str(&raw).map_err(|e| {
                        DecapodError::ValidationError(format!("MEMORIA_STORE_CORRUPT: {e}"))
                    })?;
                    rec.status = "deprecated".to_string();
                    rec.updated_at = Some(revoked_at.to_string());
                    rec.post_cutover_write = true;
                    self.write_json_atomic(&p, &rec)?;
                }
            }

            if let Some(adapter) = cli {
                let mat = self.materialize_state()?;
                let public_entries: Vec<&MemoriaKnowledgeRecord> = mat
                    .entries
                    .values()
                    .filter(|r| !r.is_restricted_for_git())
                    .collect();
                if let Some(receipt) =
                    adapter.sync_entries_to_memoria_ref(&self.repo_root, &public_entries)?
                {
                    state.last_cli_binary_sha256 = Some(receipt.binary_sha256);
                    state.last_memoria_ref_commit = Some(receipt.commit);
                }
            }

            state.generation += 1;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(state)
        })
    }

    /// Get a single entry by ID from `.decapod/memoria/`.
    pub fn get_entry(&self, id: &str) -> Result<Option<KnowledgeEntry>, DecapodError> {
        let mat = self.materialize_state()?;
        Ok(mat.entries.get(id).map(|r| r.to_knowledge_entry()))
    }

    /// Search active entries in `.decapod/memoria/` (plus permitted advisory records from
    /// standalone `memoria` CLI refs when configured) with the same substring semantics as
    /// legacy `search_knowledge`.
    pub fn search_entries(&self, query: &str) -> Result<Vec<KnowledgeEntry>, DecapodError> {
        let state = self.load_state()?;
        let mut mat = self.materialize_state()?;

        if let Some(adapter) = self.maybe_cli_adapter(&state)? {
            let ext = adapter.read_external_memoria_advisory_records(
                &self.repo_root,
                if query.trim().is_empty() {
                    None
                } else {
                    Some(query)
                },
            )?;
            for rec in ext {
                mat.entries.entry(rec.id.clone()).or_insert(rec);
            }
        }

        let q = query.to_ascii_lowercase();
        let mut results: Vec<KnowledgeEntry> = mat
            .entries
            .values()
            .filter(|rec| rec.status == "active" && !mat.revoked_ids.contains_key(&rec.id))
            .filter(|rec| {
                q.is_empty()
                    || rec.title.to_ascii_lowercase().contains(&q)
                    || rec.content.to_ascii_lowercase().contains(&q)
                    || rec.provenance.to_ascii_lowercase().contains(&q)
            })
            .map(|r| r.to_knowledge_entry())
            .collect();
        results.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(results)
    }

    /// Load materialized entries plus any permitted standalone `memoria` CLI advisory nodes
    /// for production `resolve_context`.
    pub fn load_for_resolve_context(
        &self,
        query: Option<&str>,
    ) -> Result<MaterializedMemoriaState, DecapodError> {
        let state = self.load_state()?;
        let mut mat = self.materialize_state()?;
        if let Some(adapter) = self.maybe_cli_adapter(&state)? {
            let ext = adapter.read_external_memoria_advisory_records(&self.repo_root, query)?;
            for rec in ext {
                mat.entries.entry(rec.id.clone()).or_insert(rec);
            }
        }
        Ok(mat)
    }
}

// ============================================================================
// 5. Semantic 3-Way Branch Reconciliation (#2624)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReconciliationConflict {
    pub entry_id: String,
    pub branch_a_title: String,
    pub branch_b_title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReconciliationReport {
    pub merged_entry_count: usize,
    pub merged_event_count: usize,
    pub retained_revocation_count: usize,
    pub conflicts: Vec<ReconciliationConflict>,
}

/// Semantic 3-way reconciliation of two divergent branches' `.decapod/memoria/` stores
/// sharing `base`.
///
/// Guarantees:
/// - Preserves independent entries added on either branch.
/// - Exposes conflicting edits to the same entry ID (`conflicts`) instead of silently picking
///   one side or concatenating binary logs.
/// - Unions all revocations/withdrawals so a stale branch can NEVER silently reactivate
///   revoked advice.
/// - Rejects partial or corrupt JSON frames fail-closed.
pub fn reconcile_branches(
    base: &RepoMemoriaStore,
    branch_a: &RepoMemoriaStore,
    branch_b: &RepoMemoriaStore,
    output: &RepoMemoriaStore,
) -> Result<ReconciliationReport, DecapodError> {
    let base_mat = base.materialize_state()?;
    let a_mat = branch_a.materialize_state()?;
    let b_mat = branch_b.materialize_state()?;

    let mut all_ids: BTreeSet<String> = BTreeSet::new();
    all_ids.extend(base_mat.entries.keys().cloned());
    all_ids.extend(a_mat.entries.keys().cloned());
    all_ids.extend(b_mat.entries.keys().cloned());

    // Union revocations across base, A, and B: revocations are monotonic tombstones.
    let mut merged_revocations: BTreeMap<String, MemoriaRevocationRecord> = BTreeMap::new();
    for src in [base, branch_a, branch_b] {
        if src.revocations_dir().exists() {
            for entry in fs::read_dir(src.revocations_dir()).map_err(DecapodError::IoError)? {
                let path = entry.map_err(DecapodError::IoError)?.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
                let rev: MemoriaRevocationRecord = serde_json::from_str(&raw).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "MEMORIA_STORE_CORRUPT: invalid revocation during reconciliation '{}': {e}",
                        path.display()
                    ))
                })?;
                merged_revocations
                    .entry(rev.entry_id.clone())
                    .or_insert(rev);
            }
        }
    }

    let mut merged_entries: BTreeMap<String, MemoriaKnowledgeRecord> = BTreeMap::new();
    let mut conflicts = Vec::new();

    for id in all_ids {
        let b_rec = base_mat.entries.get(&id);
        let a_rec = a_mat.entries.get(&id);
        let r_rec = b_mat.entries.get(&id);

        let chosen = match (b_rec, a_rec, r_rec) {
            (_, Some(a), Some(b)) if a == b => Some(a.clone()),
            (Some(base_r), Some(a), Some(b)) if a == base_r => Some(b.clone()),
            (Some(base_r), Some(a), Some(b)) if b == base_r => Some(a.clone()),
            (None, Some(a), None) => Some(a.clone()),
            (None, None, Some(b)) => Some(b.clone()),
            (Some(_), Some(a), None) => Some(a.clone()),
            (Some(_), None, Some(b)) => Some(b.clone()),
            (_, Some(a), Some(b)) => {
                // Both branches modified/created the same entry divergently -> expose conflict!
                conflicts.push(ReconciliationConflict {
                    entry_id: id.clone(),
                    branch_a_title: a.title.clone(),
                    branch_b_title: b.title.clone(),
                    reason: "divergent_modification_on_both_branches".to_string(),
                });
                let mut disputed = a.clone();
                disputed.status = "disputed".to_string();
                Some(disputed)
            }
            (Some(base_r), None, None) => Some(base_r.clone()),
            (None, None, None) => None,
        };

        if let Some(mut rec) = chosen {
            if let Some(rev) = merged_revocations.get(&id) {
                // Stale branch can NEVER reactivate revoked advice.
                rec.status = "deprecated".to_string();
                rec.updated_at = Some(rev.revoked_at.clone());
            }
            merged_entries.insert(id, rec);
        }
    }

    let mut merged_events: BTreeMap<String, MemoriaKnowledgeEvent> = BTreeMap::new();
    for ev in base_mat
        .events
        .into_iter()
        .chain(a_mat.events)
        .chain(b_mat.events)
    {
        merged_events.entry(ev.event_id.clone()).or_insert(ev);
    }

    output.with_writer_lock(|| {
        for rec in merged_entries.values() {
            let p = output.entry_file_path(&rec.id, rec.is_restricted_for_git());
            output.write_json_atomic(&p, rec)?;
        }
        for ev in merged_events.values() {
            let p = output.event_file_path(&ev.event_id);
            output.write_json_atomic(&p, ev)?;
        }
        for rev in merged_revocations.values() {
            let p = output.revocation_file_path(&rev.entry_id);
            output.write_json_atomic(&p, rev)?;
        }
        Ok(())
    })?;

    Ok(ReconciliationReport {
        merged_entry_count: merged_entries.len(),
        merged_event_count: merged_events.len(),
        retained_revocation_count: merged_revocations.len(),
        conflicts,
    })
}

// ============================================================================
// 6. Bounded Predecessor Migration, Parity, Cutover & Rollback (#2622/#2623)
//    RETIREMENT: Remove LegacyBridge2608Reader & rollback after qualification.
// ============================================================================

/// Crash-boundary injection points for verifying idempotent migration restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationCrashBoundary {
    AfterSnapshot,
    AfterEntryImport,
    AfterEventImport,
    BeforeAtomicSwitch,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PredecessorAuthority {
    Empty,
    LegacySqliteOnly,
    Bridge2608Shadow,
    Bridge2608Authoritative,
    RepoMemoriaExisting,
    InterruptedMigration,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PredecessorDetection {
    pub authority: PredecessorAuthority,
    pub sqlite_entry_count: usize,
    pub sqlite_event_count: usize,
    pub bridge_2608_present: bool,
    pub bridge_2608_entry_count: usize,
    pub bridge_2608_stage: Option<MigrationStage>,
    pub repo_memoria_entry_count: usize,
    pub repo_memoria_stage: MigrationStage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LegacyKnowledgeSnapshot {
    pub schema_version: String,
    pub snapshot_id: String,
    pub repo_id: String,
    pub captured_at: String,
    pub source_authority: PredecessorAuthority,
    pub entries: Vec<MemoriaKnowledgeRecord>,
    pub events: Vec<MemoriaKnowledgeEvent>,
    pub revocations: Vec<MemoriaRevocationRecord>,
    pub snapshot_sha256: String,
}

/// Read-only parser for predecessor `#2608` `<data_root>/memoria_knowledge` binary logs.
///
/// RETIREMENT: Delete this helper once rollback qualification completes.
struct LegacyBridge2608Reader;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Legacy2608AuxPayload {
    Entry(Box<MemoriaKnowledgeRecord>),
    Event(MemoriaKnowledgeEvent),
    Revocation {
        entry_id: String,
        revoked_at: String,
        actor: String,
        reason: String,
        event_id: String,
        #[serde(default)]
        post_cutover_write: bool,
    },
    SnapshotMarker {
        #[allow(dead_code)]
        snapshot_id: String,
    },
}

type LegacyBridge2608Data = (
    MigrationState,
    BTreeMap<String, MemoriaKnowledgeRecord>,
    BTreeMap<String, MemoriaKnowledgeEvent>,
    BTreeMap<String, MemoriaRevocationRecord>,
);

impl LegacyBridge2608Reader {
    const DATAGRAM_BYTES: usize = 256;
    const MAGIC: [u8; 4] = *b"MEMO";

    fn read_if_present(data_root: &Path) -> Result<Option<LegacyBridge2608Data>, DecapodError> {
        let dir = data_root.join("memoria_knowledge");
        let state_path = dir.join("migration_state.json");
        if !state_path.exists() {
            return Ok(None);
        }
        let raw_state = fs::read_to_string(&state_path).map_err(DecapodError::IoError)?;
        let state: MigrationState = serde_json::from_str(&raw_state).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_PREDECESSOR_CORRUPT: invalid #2608 migration_state.json: {e}"
            ))
        })?;

        let dg_path = dir.join("datagrams.bin");
        let aux_path = dir.join("aux.bin");
        let mut entries = BTreeMap::new();
        let mut events_map = BTreeMap::new();
        let mut revocations = BTreeMap::new();

        if dg_path.exists() {
            let dg_bytes = fs::read(&dg_path).map_err(DecapodError::IoError)?;
            if dg_bytes.len() % Self::DATAGRAM_BYTES != 0 {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_PREDECESSOR_CORRUPT: #2608 datagrams.bin length {} is not aligned to {}",
                    dg_bytes.len(),
                    Self::DATAGRAM_BYTES
                )));
            }
            let mut aux_file = if aux_path.exists() {
                Some(File::open(&aux_path).map_err(DecapodError::IoError)?)
            } else {
                None
            };
            for chunk in dg_bytes.chunks_exact(Self::DATAGRAM_BYTES) {
                if chunk[0..4] != Self::MAGIC {
                    return Err(DecapodError::ValidationError(
                        "MEMORIA_PREDECESSOR_CORRUPT: invalid #2608 datagram magic".into(),
                    ));
                }
                let expected_dg_sha = &chunk[224..256];
                if sha256_bytes(&chunk[0..224]) != expected_dg_sha {
                    return Err(DecapodError::ValidationError(
                        "MEMORIA_PREDECESSOR_CORRUPT: #2608 datagram checksum mismatch".into(),
                    ));
                }
                let aux_digest = &chunk[132..164];
                let aux_offset = u64::from_le_bytes(chunk[164..172].try_into().unwrap());
                let aux_len = u32::from_le_bytes(chunk[172..176].try_into().unwrap()) as usize;
                let Some(ref mut af) = aux_file else {
                    return Err(DecapodError::ValidationError(
                        "MEMORIA_PREDECESSOR_CORRUPT: missing #2608 aux.bin".into(),
                    ));
                };
                af.seek(SeekFrom::Start(aux_offset))
                    .map_err(DecapodError::IoError)?;
                let mut buf = vec![0u8; aux_len];
                af.read_exact(&mut buf).map_err(DecapodError::IoError)?;
                if sha256_bytes(&buf) != aux_digest {
                    return Err(DecapodError::ValidationError(
                        "MEMORIA_PREDECESSOR_CORRUPT: #2608 aux payload SHA-256 mismatch".into(),
                    ));
                }
                let payload: Legacy2608AuxPayload = serde_json::from_slice(&buf).map_err(|e| {
                    DecapodError::ValidationError(format!(
                        "MEMORIA_PREDECESSOR_CORRUPT: #2608 aux JSON decode failed: {e}"
                    ))
                })?;
                match payload {
                    Legacy2608AuxPayload::Entry(rec) => {
                        entries.insert(rec.id.clone(), *rec);
                    }
                    Legacy2608AuxPayload::Event(ev) => {
                        events_map.insert(ev.event_id.clone(), ev);
                    }
                    Legacy2608AuxPayload::Revocation {
                        entry_id,
                        revoked_at,
                        actor,
                        reason,
                        event_id,
                        post_cutover_write,
                    } => {
                        if let Some(rec) = entries.get_mut(&entry_id) {
                            rec.status = "deprecated".to_string();
                            rec.updated_at = Some(revoked_at.clone());
                        }
                        revocations.insert(
                            entry_id.clone(),
                            MemoriaRevocationRecord {
                                entry_id,
                                revoked_at,
                                actor,
                                reason,
                                event_id,
                                post_cutover_write,
                            },
                        );
                    }
                    Legacy2608AuxPayload::SnapshotMarker { .. } => {}
                }
            }
        }

        Ok(Some((state, entries, events_map, revocations)))
    }
}

/// Detect predecessor stores and select authority strictly from validated state (never mtime).
pub fn detect_predecessors(
    store: &Store,
    repo_root: &Path,
    target: &RepoMemoriaStore,
) -> Result<PredecessorDetection, DecapodError> {
    let sqlite_snap = snapshot_legacy_sqlite(store, repo_root)?;
    let bridge = LegacyBridge2608Reader::read_if_present(&store.root)?;
    let target_state = target.load_state()?;
    let target_mat = target.materialize_state()?;

    let (bridge_present, bridge_entries, bridge_stage) = match &bridge {
        Some((st, entries, _, _)) => (true, entries.len(), Some(st.stage)),
        None => (false, 0, None),
    };

    let authority = if target_state.stage == MigrationStage::MemoriaAuthoritative {
        PredecessorAuthority::RepoMemoriaExisting
    } else if target
        .local_dir()
        .join("recovery")
        .join("migration_in_progress.json")
        .exists()
    {
        PredecessorAuthority::InterruptedMigration
    } else if bridge_stage == Some(MigrationStage::MemoriaAuthoritative) {
        PredecessorAuthority::Bridge2608Authoritative
    } else if bridge_present {
        PredecessorAuthority::Bridge2608Shadow
    } else if !sqlite_snap.entries.is_empty() || !sqlite_snap.events.is_empty() {
        PredecessorAuthority::LegacySqliteOnly
    } else {
        PredecessorAuthority::Empty
    };

    Ok(PredecessorDetection {
        authority,
        sqlite_entry_count: sqlite_snap.entries.len(),
        sqlite_event_count: sqlite_snap.events.len(),
        bridge_2608_present: bridge_present,
        bridge_2608_entry_count: bridge_entries,
        bridge_2608_stage: bridge_stage,
        repo_memoria_entry_count: target_mat.entries.len(),
        repo_memoria_stage: target_state.stage,
    })
}

/// Capture a deterministic, content-addressed snapshot of the legacy SQLite `knowledge`
/// table and `events` (`stream='knowledge'`) without mutating SQLite.
pub fn snapshot_legacy_sqlite(
    store: &Store,
    repo_root: &Path,
) -> Result<LegacyKnowledgeSnapshot, DecapodError> {
    let repo_id = canonical_repo_identity(repo_root)?;
    let db_path = knowledge::knowledge_db_path(&store.root);
    let broker = DbBroker::new(&store.root);

    let (entries, k_events) = if db_path.is_file() {
        broker.with_conn(
            &db_path,
            "decapod",
            None,
            "knowledge.memoria.snapshot",
            |conn| {
                let has_knowledge = conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='knowledge'",
                        [],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|c| c == 1)?;
                let mut entries = Vec::new();
                if has_knowledge {
                    let mut stmt = conn.prepare(
                        "SELECT id, title, content, provenance, claim_id, tags, created_at, updated_at,
                                dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts
                         FROM knowledge ORDER BY id ASC",
                    )?;
                    let rows = stmt.query_map([], |row| {
                        let tags: String = row.get::<_, Option<String>>(5)?.unwrap_or_default();
                        let scope: String = row.get(9)?;
                        let mut rec = MemoriaKnowledgeRecord {
                            id: row.get(0)?,
                            title: row.get(1)?,
                            content: row.get(2)?,
                            provenance: row.get(3)?,
                            claim_id: row.get(4)?,
                            tags,
                            created_at: row.get(6)?,
                            updated_at: row.get(7)?,
                            dir_path: row.get(8)?,
                            scope,
                            status: row.get(10)?,
                            merge_key: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
                            supersedes_id: row.get(12)?,
                            ttl_policy: row.get(13)?,
                            expires_ts: row.get(14)?,
                            post_cutover_write: false,
                            restricted: false,
                            semantic: None,
                        };
                        rec.restricted = rec.is_restricted_for_git();
                        Ok(rec)
                    })?;
                    for r in rows {
                        entries.push(r?);
                    }
                }

                let has_events = conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='events'",
                        [],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|c| c == 1)?;
                let mut k_events = Vec::new();
                if has_events {
                    let mut stmt = conn.prepare(
                        "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
                         FROM events WHERE stream = 'knowledge' ORDER BY rowid ASC",
                    )?;
                    let rows = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, String>(6)?,
                        ))
                    })?;
                    for r in rows {
                        let (event_id, ts, event_type, actor, subject_kind, subject_id, raw) = r?;
                        let payload = events::reconstruct_stored_payload(
                            events::KNOWLEDGE,
                            &event_id,
                            &ts,
                            &event_type,
                            &actor,
                            subject_kind.as_deref(),
                            subject_id.as_deref(),
                            &raw,
                        )
                        .unwrap_or_else(|_| serde_json::json!({ "raw": raw }));
                        k_events.push(MemoriaKnowledgeEvent {
                            event_id,
                            ts,
                            event_type,
                            actor,
                            subject_kind,
                            subject_id,
                            payload,
                            post_cutover_write: false,
                        });
                    }
                }
                Ok((entries, k_events))
            },
        )?
    } else {
        (Vec::new(), Vec::new())
    };

    let revocations: Vec<MemoriaRevocationRecord> = k_events
        .iter()
        .filter(|ev| ev.event_type == "knowledge.decision_revoked")
        .filter_map(|ev| {
            let entry_id = ev.payload.get("entry_id")?.as_str()?.to_string();
            let revoked_at = ev
                .payload
                .get("decision_revoked_at")
                .and_then(|v| v.as_str())
                .unwrap_or(&ev.ts)
                .to_string();
            let reason = ev
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("revoked")
                .to_string();
            Some(MemoriaRevocationRecord {
                entry_id,
                revoked_at,
                actor: ev.actor.clone(),
                reason,
                event_id: ev.event_id.clone(),
                post_cutover_write: false,
            })
        })
        .collect();

    let canonical_payload =
        serde_json::to_vec(&(&entries, &k_events, &revocations)).map_err(|e| {
            DecapodError::ValidationError(format!("snapshot serialization failed: {e}"))
        })?;
    let snapshot_sha256 = format!("sha256:{}", sha256_hex(&canonical_payload));

    Ok(LegacyKnowledgeSnapshot {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        snapshot_id: crate::core::ulid::new_ulid(),
        repo_id,
        captured_at: crate::core::time::now_epoch_z(),
        source_authority: PredecessorAuthority::LegacySqliteOnly,
        entries,
        events: k_events,
        revocations,
        snapshot_sha256,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationRunReport {
    pub snapshot_id: String,
    pub snapshot_sha256: String,
    pub source_authority: PredecessorAuthority,
    pub entries_written: usize,
    pub entries_skipped_idempotent: usize,
    pub restricted_entries_isolated: usize,
    pub events_written: usize,
    pub events_skipped_idempotent: usize,
    pub revocations_written: usize,
    pub stage: MigrationStage,
}

/// Idempotently migrate from BOTH predecessor formats (SQLite `knowledge` AND `#2608`
/// `<data_root>/memoria_knowledge`) into `<repository-root>/.decapod/memoria/`.
///
/// Supports optional crash-boundary injection for restart-idempotency testing.
pub fn migrate_from_predecessors(
    store: &Store,
    repo_root: &Path,
    target: &RepoMemoriaStore,
    inject_crash: Option<MigrationCrashBoundary>,
) -> Result<MigrationRunReport, DecapodError> {
    let detection = detect_predecessors(store, repo_root, target)?;
    let sqlite_snap = snapshot_legacy_sqlite(store, repo_root)?;
    let bridge = LegacyBridge2608Reader::read_if_present(&store.root)?;

    // Build authoritative merged source records strictly from validated state (never file mtime).
    let mut source_entries: BTreeMap<String, MemoriaKnowledgeRecord> = BTreeMap::new();
    let mut source_events: BTreeMap<String, MemoriaKnowledgeEvent> = BTreeMap::new();
    let mut source_revocations: BTreeMap<String, MemoriaRevocationRecord> = BTreeMap::new();

    for rec in sqlite_snap.entries {
        source_entries.insert(rec.id.clone(), rec);
    }
    for ev in sqlite_snap.events {
        source_events.insert(ev.event_id.clone(), ev);
    }
    for rev in sqlite_snap.revocations {
        source_revocations.insert(rev.entry_id.clone(), rev);
    }

    if let Some((b_state, b_entries, b_events, b_revs)) = bridge {
        match b_state.stage {
            MigrationStage::MemoriaAuthoritative => {
                // Bridge was authoritative with potential post-switch writes: overlay bridge
                // entries & revocations on top of SQLite without destructive guessing.
                for (id, mut rec) in b_entries {
                    rec.restricted = rec.is_restricted_for_git();
                    source_entries.insert(id, rec);
                }
                for (eid, ev) in b_events {
                    source_events.insert(eid, ev);
                }
                for (rid, rev) in b_revs {
                    source_revocations.insert(rid, rev);
                }
            }
            MigrationStage::ShadowReadActive
            | MigrationStage::LegacySqliteAuthoritative
            | MigrationStage::RolledBackToLegacy => {
                // SQLite is authoritative; check for unexplained divergence in shadow bridge.
                for (id, b_rec) in &b_entries {
                    if b_rec.post_cutover_write
                        && source_entries
                            .get(id)
                            .is_some_and(|s| s.content != b_rec.content)
                    {
                        return Err(DecapodError::ValidationError(format!(
                            "MEMORIA_MIGRATION_DIVERGENT: entry '{id}' has unmerged post-cutover write in #2608 bridge while SQLite is authoritative; reconcile explicitly before migrating"
                        )));
                    }
                }
            }
        }
    }

    let entries_vec: Vec<MemoriaKnowledgeRecord> = source_entries.into_values().collect();
    let events_vec: Vec<MemoriaKnowledgeEvent> = source_events.into_values().collect();
    let revs_vec: Vec<MemoriaRevocationRecord> = source_revocations.into_values().collect();

    let canonical_payload =
        serde_json::to_vec(&(&entries_vec, &events_vec, &revs_vec)).map_err(|e| {
            DecapodError::ValidationError(format!("snapshot serialization failed: {e}"))
        })?;
    let snapshot_sha256 = format!("sha256:{}", sha256_hex(&canonical_payload));
    let snapshot = LegacyKnowledgeSnapshot {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        snapshot_id: crate::core::ulid::new_ulid(),
        repo_id: target.repo_id.clone(),
        captured_at: crate::core::time::now_epoch_z(),
        source_authority: detection.authority.clone(),
        entries: entries_vec,
        events: events_vec,
        revocations: revs_vec,
        snapshot_sha256: snapshot_sha256.clone(),
    };

    target.with_writer_lock(|| {
        let marker_path = target
            .local_dir()
            .join("recovery")
            .join("migration_in_progress.json");
        target.write_json_atomic(
            &marker_path,
            &serde_json::json!({
                "snapshot_id": snapshot.snapshot_id,
                "snapshot_sha256": snapshot.snapshot_sha256,
                "started_at": crate::core::time::now_epoch_z(),
            }),
        )?;

        // Persist content-addressed snapshot under gitignored `.local/snapshots/`.
        let snap_path = target
            .snapshots_dir()
            .join(format!("{}.json", snapshot.snapshot_id));
        target.write_json_atomic(&snap_path, &snapshot)?;

        if inject_crash == Some(MigrationCrashBoundary::AfterSnapshot) {
            return Err(DecapodError::ValidationError(
                "INJECTED_CRASH_AFTER_SNAPSHOT: simulated interruption after snapshot".into(),
            ));
        }

        let existing = target.materialize_state()?;
        let existing_event_ids: BTreeSet<String> =
            existing.events.iter().map(|e| e.event_id.clone()).collect();

        let mut entries_written = 0usize;
        let mut entries_skipped = 0usize;
        let mut restricted_isolated = 0usize;

        for rec in &snapshot.entries {
            let restricted = rec.is_restricted_for_git();
            if restricted {
                restricted_isolated += 1;
            }
            if existing.entries.get(&rec.id) == Some(rec) {
                entries_skipped += 1;
                continue;
            }
            let p = target.entry_file_path(&rec.id, restricted);
            target.write_json_atomic(&p, rec)?;
            entries_written += 1;
        }

        if inject_crash == Some(MigrationCrashBoundary::AfterEntryImport) {
            return Err(DecapodError::ValidationError(
                "INJECTED_CRASH_AFTER_ENTRY_IMPORT: simulated interruption after entry import"
                    .into(),
            ));
        }

        let mut events_written = 0usize;
        let mut events_skipped = 0usize;
        for ev in &snapshot.events {
            if existing_event_ids.contains(&ev.event_id) {
                events_skipped += 1;
                continue;
            }
            let p = target.event_file_path(&ev.event_id);
            target.write_json_atomic(&p, ev)?;
            events_written += 1;
        }

        if inject_crash == Some(MigrationCrashBoundary::AfterEventImport) {
            return Err(DecapodError::ValidationError(
                "INJECTED_CRASH_AFTER_EVENT_IMPORT: simulated interruption after event import"
                    .into(),
            ));
        }

        let mut revocations_written = 0usize;
        for rev in &snapshot.revocations {
            let p = target.revocation_file_path(&rev.entry_id);
            if !p.exists() {
                target.write_json_atomic(&p, rev)?;
                revocations_written += 1;
            }
        }

        if inject_crash == Some(MigrationCrashBoundary::BeforeAtomicSwitch) {
            return Err(DecapodError::ValidationError(
                "INJECTED_CRASH_BEFORE_ATOMIC_SWITCH: simulated interruption before manifest update"
                    .into(),
            ));
        }

        let mut state = target.load_state()?;
        if state.stage == MigrationStage::LegacySqliteAuthoritative
            || state.stage == MigrationStage::RolledBackToLegacy
        {
            state.stage = MigrationStage::ShadowReadActive;
            state.authoritative_writer = AuthoritativeWriter::LegacySqlite;
        }
        state.last_snapshot_id = Some(snapshot.snapshot_id.clone());
        state.last_snapshot_sha256 = Some(snapshot.snapshot_sha256.clone());
        state.generation += 1;
        state.updated_at = crate::core::time::now_epoch_z();
        target.write_state_atomic(&state)?;

        let _ = fs::remove_file(&marker_path);
        let _ = target.rebuild_index();

        Ok(MigrationRunReport {
            snapshot_id: snapshot.snapshot_id,
            snapshot_sha256: snapshot.snapshot_sha256,
            source_authority: snapshot.source_authority,
            entries_written,
            entries_skipped_idempotent: entries_skipped,
            restricted_entries_isolated: restricted_isolated,
            events_written,
            events_skipped_idempotent: events_skipped,
            revocations_written,
            stage: state.stage,
        })
    })
}

/// Convenience wrapper without crash injection (preserves `#2608` call shape).
pub fn migrate_idempotent(
    store: &Store,
    repo_root: &Path,
    memoria: &RepoMemoriaStore,
) -> Result<MigrationRunReport, DecapodError> {
    migrate_from_predecessors(store, repo_root, memoria, None)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShadowReadQueryDiff {
    pub query: String,
    pub legacy_ids: Vec<String>,
    pub memoria_ids: Vec<String>,
    pub equivalent: bool,
    pub legacy_latency_us: u64,
    pub memoria_latency_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShadowReadDiffReport {
    pub schema_version: String,
    pub equivalent: bool,
    pub legacy_entry_count: usize,
    pub memoria_entry_count: usize,
    pub legacy_event_count: usize,
    pub memoria_event_count: usize,
    pub missing_in_memoria: Vec<String>,
    pub extra_in_memoria: Vec<String>,
    pub field_mismatches: Vec<String>,
    pub query_diffs: Vec<ShadowReadQueryDiff>,
    pub lesson_parity_equivalent: bool,
}

/// Compare Legacy SQLite and `<repo>/.decapod/memoria/` across materialized state AND
/// query behavior, recording latency and exact diff diagnostics.
pub fn shadow_read_compare(
    store: &Store,
    repo_root: &Path,
    memoria: &RepoMemoriaStore,
    queries: &[&str],
    lesson_query: Option<&LessonQuery>,
) -> Result<ShadowReadDiffReport, DecapodError> {
    let legacy_snap = snapshot_legacy_sqlite(store, repo_root)?;
    let mat = memoria.materialize_state()?;

    let legacy_map: BTreeMap<String, &MemoriaKnowledgeRecord> = legacy_snap
        .entries
        .iter()
        .map(|e| (e.id.clone(), e))
        .collect();

    let mut missing_in_memoria = Vec::new();
    let mut extra_in_memoria = Vec::new();
    let mut field_mismatches = Vec::new();

    for (id, leg) in &legacy_map {
        match mat.entries.get(id) {
            None => missing_in_memoria.push(id.clone()),
            Some(mem) => {
                if leg.title != mem.title
                    || leg.content != mem.content
                    || leg.provenance != mem.provenance
                    || leg.scope != mem.scope
                    || leg.status != mem.status
                    || leg.supersedes_id != mem.supersedes_id
                    || leg.ttl_policy != mem.ttl_policy
                    || leg.expires_ts != mem.expires_ts
                {
                    field_mismatches.push(format!(
                        "entry '{}' diverged (legacy status={}, memoria status={})",
                        id, leg.status, mem.status
                    ));
                }
            }
        }
    }
    for id in mat.entries.keys() {
        if !legacy_map.contains_key(id) {
            extra_in_memoria.push(id.clone());
        }
    }

    let legacy_event_ids: BTreeSet<&str> = legacy_snap
        .events
        .iter()
        .map(|e| e.event_id.as_str())
        .collect();
    let memoria_event_ids: BTreeSet<&str> =
        mat.events.iter().map(|e| e.event_id.as_str()).collect();
    if legacy_event_ids != memoria_event_ids {
        field_mismatches.push(format!(
            "event stream diverged (legacy={}, memoria={})",
            legacy_event_ids.len(),
            memoria_event_ids.len()
        ));
    }

    let mut query_diffs = Vec::new();
    for q in queries {
        let t0 = std::time::Instant::now();
        let mut legacy_hits = knowledge::search_knowledge(
            store,
            q,
            SearchOptions {
                as_of: None,
                window_days: None,
                rank: "relevance",
            },
        )?;
        let legacy_us = t0.elapsed().as_micros() as u64;
        legacy_hits.retain(|e| !mat.revoked_ids.contains_key(&e.id));
        let mut legacy_ids: Vec<String> = legacy_hits.into_iter().map(|e| e.id).collect();
        legacy_ids.sort();

        let t1 = std::time::Instant::now();
        let memoria_hits = memoria.search_entries(q)?;
        let memoria_us = t1.elapsed().as_micros() as u64;
        let mut memoria_ids: Vec<String> = memoria_hits.into_iter().map(|e| e.id).collect();
        memoria_ids.sort();

        let eq = legacy_ids == memoria_ids;
        query_diffs.push(ShadowReadQueryDiff {
            query: (*q).to_string(),
            legacy_ids,
            memoria_ids,
            equivalent: eq,
            legacy_latency_us: legacy_us,
            memoria_latency_us: memoria_us,
        });
    }

    let lesson_parity_equivalent = if let Some(lq) = lesson_query {
        let legacy_lessons = knowledge::resolve_applicable_lessons(store, lq)?;
        let legacy_lesson_ids: BTreeSet<String> = legacy_lessons
            .selected
            .iter()
            .map(|s| s.entry_id.clone())
            .collect();
        let memoria_lesson_ids: BTreeSet<String> = mat
            .entries
            .values()
            .filter(|r| r.status == "active" && !mat.revoked_ids.contains_key(&r.id))
            .filter_map(|r| {
                knowledge::parse_lesson_from_entry(&r.to_knowledge_entry()).map(|_| r.id.clone())
            })
            .collect();
        legacy_lesson_ids.is_subset(&memoria_lesson_ids)
    } else {
        true
    };

    let equivalent = missing_in_memoria.is_empty()
        && extra_in_memoria.is_empty()
        && field_mismatches.is_empty()
        && query_diffs.iter().all(|d| d.equivalent)
        && lesson_parity_equivalent;

    memoria.with_writer_lock(|| {
        let mut state = memoria.load_state()?;
        state.last_shadow_equivalent = equivalent;
        state.updated_at = crate::core::time::now_epoch_z();
        memoria.write_state_atomic(&state)?;
        Ok(())
    })?;

    Ok(ShadowReadDiffReport {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        equivalent,
        legacy_entry_count: legacy_snap.entries.len(),
        memoria_entry_count: mat.entries.len(),
        legacy_event_count: legacy_snap.events.len(),
        memoria_event_count: mat.events.len(),
        missing_in_memoria,
        extra_in_memoria,
        field_mismatches,
        query_diffs,
        lesson_parity_equivalent,
    })
}

/// Atomically switch the single authoritative writer from Legacy SQLite to `<repo>/.decapod/memoria/`.
/// Refuses cutover unless `diff_report.equivalent` is `true` and CLI contract passes if required.
pub fn cutover_to_memoria(
    memoria: &RepoMemoriaStore,
    diff_report: &ShadowReadDiffReport,
) -> Result<MigrationState, DecapodError> {
    if !diff_report.equivalent {
        return Err(DecapodError::ValidationError(
            "CUTOVER_BLOCKED_SHADOW_MISMATCH: shadow-read comparison is not equivalent; cannot cut over to Memoria"
                .into(),
        ));
    }
    memoria.with_writer_lock(|| {
        let mat = memoria.materialize_state()?;
        let mut state = memoria.load_state()?;
        if !state.last_shadow_equivalent {
            return Err(DecapodError::ValidationError(
                "CUTOVER_BLOCKED_UNVERIFIED: run shadow_read_compare with verified equivalence first"
                    .into(),
            ));
        }
        if let Some(adapter) = memoria.maybe_cli_adapter(&state)? {
            let public_entries: Vec<&MemoriaKnowledgeRecord> = mat
                .entries
                .values()
                .filter(|r| !r.is_restricted_for_git())
                .collect();
            if let Some(receipt) =
                adapter.sync_entries_to_memoria_ref(&memoria.repo_root, &public_entries)?
            {
                state.last_cli_binary_sha256 = Some(receipt.binary_sha256);
                state.last_memoria_ref_commit = Some(receipt.commit);
            } else {
                state.last_cli_binary_sha256 = Some(adapter.binary.binary_sha256);
            }
        }
        state.stage = MigrationStage::MemoriaAuthoritative;
        state.authoritative_writer = AuthoritativeWriter::Memoria;
        state.cutover_sequence = Some(mat.last_sequence);
        state.generation += 1;
        state.updated_at = crate::core::time::now_epoch_z();
        memoria.write_state_atomic(&state)?;
        let _ = memoria.rebuild_index();
        Ok(state)
    })
}

/// Directly initialize a fresh empty repository with `<repo>/.decapod/memoria/` as authoritative
/// (zero legacy rows to migrate).
pub fn activate_fresh_repo_memoria(
    memoria: &RepoMemoriaStore,
    require_standalone_cli: bool,
) -> Result<MigrationState, DecapodError> {
    memoria.with_writer_lock(|| {
        let mut state = memoria.load_state()?;
        state.require_standalone_cli = require_standalone_cli;
        if let Some(adapter) = memoria.maybe_cli_adapter(&state)? {
            state.last_cli_binary_sha256 = Some(adapter.binary.binary_sha256);
        }
        state.stage = MigrationStage::MemoriaAuthoritative;
        state.authoritative_writer = AuthoritativeWriter::Memoria;
        state.last_shadow_equivalent = true;
        state.cutover_sequence = Some(0);
        state.generation += 1;
        state.updated_at = crate::core::time::now_epoch_z();
        memoria.write_state_atomic(&state)?;
        let _ = memoria.rebuild_index();
        Ok(state)
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RollbackReport {
    pub schema_version: String,
    pub post_cutover_entries_reconciled: usize,
    pub revocations_enforced: usize,
    pub resurrected_revoked_entries: usize,
    pub stage: MigrationStage,
    pub authoritative_writer: AuthoritativeWriter,
}

/// Verified rollback from `<repo>/.decapod/memoria/` back to Legacy SQLite.
/// Preserves ALL post-cutover writes while enforcing every revocation so NO revoked entry
/// is ever resurrected.
pub fn rollback_to_legacy_sqlite(
    store: &Store,
    memoria: &RepoMemoriaStore,
) -> Result<RollbackReport, DecapodError> {
    memoria.with_writer_lock(|| {
        let mut state = memoria.load_state()?;
        if state.stage != MigrationStage::MemoriaAuthoritative {
            return Err(DecapodError::ValidationError(format!(
                "ROLLBACK_INVALID_STAGE: expected MemoriaAuthoritative, got {:?}",
                state.stage
            )));
        }
        let mat = memoria.materialize_state()?;
        let db_path = knowledge::knowledge_db_path(&store.root);
        let broker = DbBroker::new(&store.root);

        let mut entries_reconciled = 0usize;
        let mut revocations_enforced = 0usize;

        broker.with_transaction(
            &db_path,
            "decapod",
            None,
            "knowledge.memoria.rollback",
            |conn| {
                for rec in mat.entries.values() {
                    if !rec.post_cutover_write && !mat.revoked_ids.contains_key(&rec.id) {
                        continue;
                    }
                    let effective_status = if mat.revoked_ids.contains_key(&rec.id) {
                        "deprecated"
                    } else {
                        rec.status.as_str()
                    };
                    let exists: bool = conn
                        .query_row(
                            "SELECT COUNT(*) FROM knowledge WHERE id = ?1",
                            params![&rec.id],
                            |r| r.get::<_, i64>(0),
                        )
                        .map(|c| c > 0)?;
                    if exists {
                        conn.execute(
                            "UPDATE knowledge
                             SET title = ?2, content = ?3, provenance = ?4, claim_id = ?5,
                                 tags = ?6, updated_at = ?7, scope = ?8, status = ?9,
                                 merge_key = ?10, supersedes_id = ?11, ttl_policy = ?12, expires_ts = ?13
                             WHERE id = ?1",
                            params![
                                &rec.id,
                                &rec.title,
                                &rec.content,
                                &rec.provenance,
                                &rec.claim_id,
                                &rec.tags,
                                rec.updated_at.as_deref().unwrap_or(&rec.created_at),
                                &rec.scope,
                                effective_status,
                                &rec.merge_key,
                                &rec.supersedes_id,
                                &rec.ttl_policy,
                                &rec.expires_ts,
                            ],
                        )?;
                    } else {
                        conn.execute(
                            "INSERT INTO knowledge(id, title, content, provenance, claim_id, tags, created_at, updated_at, dir_path, scope, status, merge_key, supersedes_id, ttl_policy, expires_ts)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                            params![
                                &rec.id,
                                &rec.title,
                                &rec.content,
                                &rec.provenance,
                                &rec.claim_id,
                                &rec.tags,
                                &rec.created_at,
                                rec.updated_at.as_deref().unwrap_or(&rec.created_at),
                                &rec.dir_path,
                                &rec.scope,
                                effective_status,
                                &rec.merge_key,
                                &rec.supersedes_id,
                                &rec.ttl_policy,
                                &rec.expires_ts,
                            ],
                        )?;
                    }
                    entries_reconciled += 1;
                }

                for (entry_id, (revoked_at, actor, reason, _)) in &mat.revoked_ids {
                    conn.execute(
                        "UPDATE knowledge SET status = 'deprecated', updated_at = ?2 WHERE id = ?1",
                        params![entry_id, revoked_at],
                    )?;
                    let already_logged: bool = conn
                        .query_row(
                            "SELECT COUNT(*) FROM events WHERE stream = 'knowledge' AND event_type = 'knowledge.decision_revoked' AND payload LIKE ?1",
                            params![format!("%\"{entry_id}\"%")],
                            |r| r.get::<_, i64>(0),
                        )
                        .optional()?
                        .unwrap_or(0)
                        > 0;
                    if !already_logged {
                        events::append_on_conn(
                            conn,
                            events::KNOWLEDGE,
                            &serde_json::json!({
                                "event_id": crate::core::ulid::new_ulid(),
                                "ts": revoked_at,
                                "event_type": "knowledge.decision_revoked",
                                "actor": actor,
                                "entry_id": entry_id,
                                "decision_revoked_at": revoked_at,
                                "authorized_by": actor,
                                "reason": reason,
                            }),
                        )?;
                    }
                    revocations_enforced += 1;
                }

                Ok(())
            },
        )?;

        let resurrected = broker.with_conn(
            &db_path,
            "decapod",
            None,
            "knowledge.memoria.rollback_verify",
            |conn| {
                let mut count = 0usize;
                for entry_id in mat.revoked_ids.keys() {
                    let status: Option<String> = conn
                        .query_row(
                            "SELECT status FROM knowledge WHERE id = ?1",
                            params![entry_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if status.as_deref() == Some("active") {
                        count += 1;
                    }
                }
                Ok(count)
            },
        )?;

        state.stage = MigrationStage::RolledBackToLegacy;
        state.authoritative_writer = AuthoritativeWriter::LegacySqlite;
        state.generation += 1;
        state.updated_at = crate::core::time::now_epoch_z();
        memoria.write_state_atomic(&state)?;

        Ok(RollbackReport {
            schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
            post_cutover_entries_reconciled: entries_reconciled,
            revocations_enforced,
            resurrected_revoked_entries: resurrected,
            stage: state.stage,
            authoritative_writer: state.authoritative_writer,
        })
    })
}

/// Convenience helper for inserting an entry via production `add_scoped_knowledge`.
#[allow(clippy::too_many_arguments)]
pub fn add_legacy_entry(
    store: &Store,
    id: &str,
    title: &str,
    content: &str,
    provenance: &str,
    scope: &str,
    merge_key: Option<&str>,
    conflict_policy: KnowledgeConflictPolicy,
) -> Result<knowledge::AddKnowledgeResult, DecapodError> {
    knowledge::add_scoped_knowledge(
        store,
        AddKnowledgeParams {
            id,
            title,
            content,
            provenance,
            claim_id: None,
            merge_key,
            conflict_policy,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        scope,
    )
}
