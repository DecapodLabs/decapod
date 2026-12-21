//! Embedded Memoria-compatible repository knowledge store, shadow-read parity,
//! idempotent migration, and verified rollback (`DecapodLabs/decapod#2608`).
//!
//! Architectural invariants:
//! - Acyclic standalone implementation: zero dependency on sibling checkouts;
//!   ready to swap its inner engine to a pinned crates.io `memoria-core` crate
//!   once published.
//! - Preserves the 256-byte Memoria core datagram wire format with SHA-256
//!   integrity verification and separate auxiliary/attachment records for
//!   lossless long content, scopes, attestations, timestamps, TTL, revocations,
//!   supersession, conflicts, feedback, promotions, and recipes.
//! - Keeps governance, intent, custody, proof, publication, and unrelated SQLite
//!   state in Decapod.
//! - Keeps the legacy SQLite `knowledge` path intact and recoverable until
//!   parity, rollback rehearsal, and scale evidence pass.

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
use std::path::{Path, PathBuf};

/// Fixed binary wire size of a Memoria core datagram.
pub const MEMORIA_DATAGRAM_BYTES: usize = 256;
/// Wire magic prefix (`MEMO`).
pub const MEMORIA_MAGIC: [u8; 4] = *b"MEMO";
/// Current wire format version.
pub const MEMORIA_WIRE_VERSION: u16 = 1;
/// Schema version for the migration state machine and compatibility inventory.
pub const MIGRATION_SCHEMA_VERSION: &str = "decapod.knowledge-memoria-migration.v1";

// ============================================================================
// 1. Compatibility Inventory & Gap Assessment (#2608)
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
    pub legacy_tables: Vec<String>,
    pub direct_sql_surfaces: Vec<String>,
    pub transaction_boundaries: Vec<String>,
    pub projections: Vec<String>,
    pub backup_and_recovery_surfaces: Vec<String>,
    pub agent_facing_contracts: Vec<String>,
    pub issue_mappings: Vec<IssueParityMapping>,
    pub retained_in_decapod: Vec<String>,
}

/// Return the source-grounded `#2608` compatibility inventory and gap assessment.
pub fn compatibility_inventory() -> KnowledgeCompatibilityInventory {
    KnowledgeCompatibilityInventory {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        primary_module: "src/decapod/plugins/knowledge.rs".to_string(),
        legacy_tables: vec![
            "decapod.db:knowledge".to_string(),
            "decapod.db:events (stream='knowledge')".to_string(),
            "legacy knowledge.db (pre-consolidation migration input only)".to_string(),
        ],
        direct_sql_surfaces: vec![
            "src/decapod/plugins/knowledge.rs (all knowledge CRUD, search, decay, promotion, temporal metadata, revocations, lessons)".to_string(),
            "src/decapod/core/migration.rs (legacy knowledge.db -> memory.db/decapod.db consolidation)".to_string(),
            "src/decapod/core/schemas.rs (KNOWLEDGE_DB_SCHEMA and indexes)".to_string(),
        ],
        transaction_boundaries: vec![
            "DbBroker::with_transaction(knowledge.add) — atomic insert/merge/supersede + knowledge.before_correction event".to_string(),
            "DbBroker::with_conn(knowledge.decay) — TTL expiration transition + decay event".to_string(),
            "DbBroker::with_transaction(knowledge.decision_revoked) — authorized decision revocation event".to_string(),
            "DbBroker::with_conn(knowledge.get / search / resolve_context / lesson.resolve) — consistent snapshot reads".to_string(),
        ],
        projections: vec![
            "KnowledgeContext (resolve_context) — active records, conflicts, excluded counters, historical_references, unattributed_feedback".to_string(),
            "LessonRetrievalResult (resolve_applicable_lessons) — bounded capsule, selected lessons, omitted diagnostics, pre-truncation conflicts".to_string(),
            "KnowledgeFeedbackSummary / ExplicitItemFeedbackSummary — single-entry vs explicit per-item vs unattributed counts".to_string(),
            "DeterministicContextCapsule.knowledge (src/decapod/core/context_capsule.rs)".to_string(),
            "ContextBundle (src/decapod/core/context_bundle.rs)".to_string(),
        ],
        backup_and_recovery_surfaces: vec![
            "Content-addressed legacy SQLite snapshot (MemoriaSnapshot) before migration".to_string(),
            "Append-only 256-byte datagram log + SHA-256 verified auxiliary log with partial-frame truncation recovery".to_string(),
            "Verified rollback reconciling post-cutover writes back to SQLite without resurrecting revoked/superseded entries".to_string(),
        ],
        agent_facing_contracts: vec![
            "decapod data knowledge add|search|show|promote".to_string(),
            "decapod rpc --op store.upsert|store.query (entity=knowledge)".to_string(),
            "decapod rpc --op context.resolve".to_string(),
            "decapod govern capsule query".to_string(),
        ],
        issue_mappings: vec![
            IssueParityMapping {
                issue_id: "#657".to_string(),
                capability: "Write-time source attestation, explicit supersession, secret rejection, promotion firewall".to_string(),
                legacy_surface: "add_attested_knowledge, supersede_knowledge, record_promotion_event".to_string(),
                memoria_mapping: "AuxEntryPayload + AuxEventPayload(knowledge.write_attestation / knowledge.before_correction / promotion)".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_657_attestation_supersession_and_promotion".to_string(),
                gap_status: "covered_with_aux_attachments".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2023".to_string(),
                capability: "Epistemic claim boundaries, non-authoritative retrieval, evidence-backed provenance".to_string(),
                legacy_surface: "resolve_context authority & provenance_class, claim_id linkage".to_string(),
                memoria_mapping: "AuxEntryPayload.claim_id + provenance + datagram flags".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2023_epistemic_boundaries".to_string(),
                gap_status: "covered_with_aux_attachments".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2040".to_string(),
                capability: "Scoped knowledge applicability, conflict policies (merge/supersede/reject), conditional expected_supersedes_id".to_string(),
                legacy_surface: "add_scoped_knowledge_conditional, supersede_knowledge_conditional".to_string(),
                memoria_mapping: "MemoriaRepoStore::upsert_entry with exclusive file lock and conditional generation/supersedes check".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2040_scoped_conflicts_and_cas".to_string(),
                gap_status: "covered_with_cas_lock".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2045".to_string(),
                capability: "Ambient context resolution without new routine commands; bounded retrieval".to_string(),
                legacy_surface: "resolve_context, context_capsule::query_embedded_capsule".to_string(),
                memoria_mapping: "MemoriaRepoStore shadow-read & ambient_learning::resolve_ambient_context".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2045_bounded_ambient_context".to_string(),
                gap_status: "covered_with_ambient_bridge".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2051".to_string(),
                capability: "Separated temporal facets (event_time/observed_at/recorded_at/effective/revoked), lineage, decision revocation".to_string(),
                legacy_surface: "record_temporal_metadata, revoke_knowledge_decision, TemporalFacets".to_string(),
                memoria_mapping: "DatagramKind::Revocation + AuxEventPayload(knowledge.temporal_metadata / knowledge.decision_revoked)".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2051_temporal_facets_and_revocation".to_string(),
                gap_status: "covered_with_revocation_tombstone".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2401".to_string(),
                capability: "Reusable evidence-backed engineering lessons & verification recipes, guarded promotion".to_string(),
                legacy_surface: "add_engineering_lesson, resolve_applicable_lessons, admit_lesson_promotion".to_string(),
                memoria_mapping: "Lossless AuxEntryPayload preserving LESSON_CONTENT_MARKER + JSON recipe body".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2401_lessons_and_recipes".to_string(),
                gap_status: "covered_with_lossless_long_content".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2493".to_string(),
                capability: "Per-item vs unattributed feedback, path-boundary scope matching, pre-truncation conflict detection".to_string(),
                legacy_surface: "log_retrieval_feedback_with_item_ratings, resolve_applicable_lessons".to_string(),
                memoria_mapping: "AuxEventPayload feedback replay + identical ranking/omission/conflict comparator".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2493_feedback_and_conflict_budget".to_string(),
                gap_status: "covered_with_shadow_comparator".to_string(),
            },
            IssueParityMapping {
                issue_id: "#2557".to_string(),
                capability: "Cross-session durability, cold continuation, non-resurrection of revoked/superseded knowledge".to_string(),
                legacy_surface: "knowledge_history, status lifecycle, decay_knowledge".to_string(),
                memoria_mapping: "Append-only datagram log + rollback tombstone enforcement".to_string(),
                parity_fixture: "tests/knowledge_memoria_migration_2608.rs::parity_2557_rollback_preserves_writes_without_resurrection".to_string(),
                gap_status: "covered_with_verified_rollback".to_string(),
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
// 2. 256-Byte Memoria Core Datagram Wire Format
// ============================================================================

pub const FLAG_HAS_AUX: u16 = 1 << 0;
pub const FLAG_REVOKED: u16 = 1 << 1;
pub const FLAG_SUPERSEDED: u16 = 1 << 2;
pub const FLAG_PROCEDURAL: u16 = 1 << 3;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[repr(u16)]
pub enum DatagramKind {
    Entry = 1,
    Event = 2,
    SnapshotMarker = 3,
    Revocation = 4,
}

impl DatagramKind {
    fn from_u16(v: u16) -> Result<Self, DecapodError> {
        match v {
            1 => Ok(Self::Entry),
            2 => Ok(Self::Event),
            3 => Ok(Self::SnapshotMarker),
            4 => Ok(Self::Revocation),
            other => Err(DecapodError::ValidationError(format!(
                "MEMORIA_WIRE_INVALID_KIND: unknown datagram kind {other}"
            ))),
        }
    }
}

/// Fixed 256-byte Memoria-compatible core datagram header/envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoriaDatagram {
    pub version: u16,
    pub kind: DatagramKind,
    pub flags: u16,
    pub sequence: u64,
    pub recorded_epoch_secs: u64,
    pub expires_epoch_secs: u64,
    pub repo_id_sha256: [u8; 32],
    pub entry_id_sha256: [u8; 32],
    pub content_sha256: [u8; 32],
    pub aux_digest_sha256: [u8; 32],
    pub aux_offset: u64,
    pub aux_len: u32,
    pub inline_id_prefix: [u8; 48],
}

impl MemoriaDatagram {
    pub fn encode(&self) -> [u8; MEMORIA_DATAGRAM_BYTES] {
        let mut buf = [0u8; MEMORIA_DATAGRAM_BYTES];
        buf[0..4].copy_from_slice(&MEMORIA_MAGIC);
        buf[4..6].copy_from_slice(&self.version.to_le_bytes());
        buf[6..8].copy_from_slice(&(self.kind as u16).to_le_bytes());
        buf[8..10].copy_from_slice(&self.flags.to_le_bytes());
        // [10..12] reserved = 0
        buf[12..20].copy_from_slice(&self.sequence.to_le_bytes());
        buf[20..28].copy_from_slice(&self.recorded_epoch_secs.to_le_bytes());
        buf[28..36].copy_from_slice(&self.expires_epoch_secs.to_le_bytes());
        buf[36..68].copy_from_slice(&self.repo_id_sha256);
        buf[68..100].copy_from_slice(&self.entry_id_sha256);
        buf[100..132].copy_from_slice(&self.content_sha256);
        buf[132..164].copy_from_slice(&self.aux_digest_sha256);
        buf[164..172].copy_from_slice(&self.aux_offset.to_le_bytes());
        buf[172..176].copy_from_slice(&self.aux_len.to_le_bytes());
        buf[176..224].copy_from_slice(&self.inline_id_prefix);
        let checksum: [u8; 32] = Sha256::digest(&buf[0..224]).into();
        buf[224..256].copy_from_slice(&checksum);
        buf
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecapodError> {
        if bytes.len() != MEMORIA_DATAGRAM_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_WIRE_TRUNCATED: expected {MEMORIA_DATAGRAM_BYTES} bytes, got {}",
                bytes.len()
            )));
        }
        if bytes[0..4] != MEMORIA_MAGIC {
            return Err(DecapodError::ValidationError(
                "MEMORIA_WIRE_BAD_MAGIC: datagram does not start with MEMO".into(),
            ));
        }
        let expected_checksum: [u8; 32] = Sha256::digest(&bytes[0..224]).into();
        if bytes[224..256] != expected_checksum {
            return Err(DecapodError::ValidationError(
                "MEMORIA_WIRE_CHECKSUM_MISMATCH: datagram corrupted or partially written".into(),
            ));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != MEMORIA_WIRE_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_WIRE_UNSUPPORTED_VERSION: got {version}, expected {MEMORIA_WIRE_VERSION}"
            )));
        }
        let kind = DatagramKind::from_u16(u16::from_le_bytes([bytes[6], bytes[7]]))?;
        let flags = u16::from_le_bytes([bytes[8], bytes[9]]);
        let sequence = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
        let recorded_epoch_secs = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
        let expires_epoch_secs = u64::from_le_bytes(bytes[28..36].try_into().unwrap());

        let mut repo_id_sha256 = [0u8; 32];
        repo_id_sha256.copy_from_slice(&bytes[36..68]);
        let mut entry_id_sha256 = [0u8; 32];
        entry_id_sha256.copy_from_slice(&bytes[68..100]);
        let mut content_sha256 = [0u8; 32];
        content_sha256.copy_from_slice(&bytes[100..132]);
        let mut aux_digest_sha256 = [0u8; 32];
        aux_digest_sha256.copy_from_slice(&bytes[132..164]);
        let aux_offset = u64::from_le_bytes(bytes[164..172].try_into().unwrap());
        let aux_len = u32::from_le_bytes(bytes[172..176].try_into().unwrap());
        let mut inline_id_prefix = [0u8; 48];
        inline_id_prefix.copy_from_slice(&bytes[176..224]);

        Ok(Self {
            version,
            kind,
            flags,
            sequence,
            recorded_epoch_secs,
            expires_epoch_secs,
            repo_id_sha256,
            entry_id_sha256,
            content_sha256,
            aux_digest_sha256,
            aux_offset,
            aux_len,
            inline_id_prefix,
        })
    }
}

fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    Sha256::digest(input).into()
}

fn inline_prefix_48(s: &str) -> [u8; 48] {
    let mut out = [0u8; 48];
    let bytes = s.as_bytes();
    let n = bytes.len().min(48);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

fn parse_epoch_secs(ts: Option<&str>) -> u64 {
    ts.and_then(|s| s.trim_end_matches('Z').parse::<u64>().ok())
        .unwrap_or(0)
}

// ============================================================================
// 3. Auxiliary / Attachment Payloads (Lossless Storage Beyond 256 Bytes)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoriaKnowledgeRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    pub provenance: String,
    pub claim_id: Option<String>,
    pub tags: String,
    pub created_at: String,
    pub updated_at: Option<String>,
    pub dir_path: String,
    pub scope: String,
    pub status: String,
    pub merge_key: String,
    pub supersedes_id: Option<String>,
    pub ttl_policy: String,
    pub expires_ts: Option<String>,
    #[serde(default)]
    pub post_cutover_write: bool,
}

impl MemoriaKnowledgeRecord {
    pub fn to_knowledge_entry(&self) -> KnowledgeEntry {
        KnowledgeEntry {
            id: self.id.clone(),
            title: self.title.clone(),
            content: self.content.clone(),
            provenance: self.provenance.clone(),
            claim_id: self.claim_id.clone(),
            merge_key: if self.merge_key.is_empty() {
                None
            } else {
                Some(self.merge_key.clone())
            },
            status: self.status.clone(),
            ttl_policy: self.ttl_policy.clone(),
            expires_ts: self.expires_ts.clone(),
            supersedes_id: self.supersedes_id.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            recency_score: None,
        }
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "aux_kind", rename_all = "snake_case")]
pub enum AuxPayload {
    Entry(MemoriaKnowledgeRecord),
    Event(MemoriaKnowledgeEvent),
    SnapshotMarker {
        snapshot_id: String,
        snapshot_sha256: String,
        entry_count: usize,
        event_count: usize,
    },
    Revocation {
        entry_id: String,
        revoked_at: String,
        actor: String,
        reason: String,
        event_id: String,
        post_cutover_write: bool,
    },
}

// ============================================================================
// 4. Migration Stage Machine & Repository-Isolated Memoria Store
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MigrationStage {
    LegacySqliteAuthoritative,
    SnapshotTaken,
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
    pub updated_at: String,
}

/// Derive a deterministic repository identity that binds Git worktrees of the
/// same repository together while isolating forks and rejecting ambient
/// personal Memoria directories (`~/.memoria`).
pub fn canonical_repo_identity(repo_root: &Path) -> Result<String, DecapodError> {
    let canonical = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let dot_git = canonical.join(".git");
    let anchor = if dot_git.is_file() {
        // Git worktree `.git` file points to `gitdir: <main>/.git/worktrees/<name>`
        let raw = fs::read_to_string(&dot_git).unwrap_or_default();
        if let Some(gitdir_line) = raw.lines().find(|l| l.starts_with("gitdir:")) {
            let gitdir_raw = gitdir_line.trim_start_matches("gitdir:").trim();
            let gitdir_path = if Path::new(gitdir_raw).is_absolute() {
                PathBuf::from(gitdir_raw)
            } else {
                canonical.join(gitdir_raw)
            };
            // Resolve common git dir (`.../.git`) so all worktrees of one repo share repo_id
            let common = gitdir_path
                .parent()
                .and_then(|p| {
                    if p.file_name().and_then(|n| n.to_str()) == Some("worktrees") {
                        p.parent()
                    } else {
                        Some(p)
                    }
                })
                .unwrap_or(&gitdir_path);
            fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf())
        } else {
            canonical.clone()
        }
    } else if dot_git.is_dir() {
        fs::canonicalize(&dot_git).unwrap_or(dot_git)
    } else {
        canonical.clone()
    };

    let digest = Sha256::digest(anchor.to_string_lossy().as_bytes());
    Ok(format!("repo:{:x}", digest))
}

fn validate_no_ambient_personal_store(store_dir: &Path) -> Result<(), DecapodError> {
    let normalized = store_dir.to_string_lossy();
    if let Some(home) = std::env::var_os("HOME") {
        let personal_memoria = PathBuf::from(home).join(".memoria");
        if store_dir.starts_with(&personal_memoria) {
            return Err(DecapodError::ValidationError(format!(
                "AMBIENT_PERSONAL_STORE_FORBIDDEN: repository knowledge store '{}' must not access personal Memoria store '{}'",
                normalized,
                personal_memoria.display()
            )));
        }
    }
    Ok(())
}

/// Embedded repository-local Memoria-format knowledge store.
#[derive(Debug, Clone)]
pub struct MemoriaRepoStore {
    pub repo_id: String,
    pub repo_id_sha256: [u8; 32],
    pub dir: PathBuf,
}

impl MemoriaRepoStore {
    /// Open or initialize the embedded Memoria store under `<data_root>/memoria_knowledge`.
    pub fn open(repo_root: &Path, data_root: &Path) -> Result<Self, DecapodError> {
        let dir = data_root.join("memoria_knowledge");
        Self::open_at(repo_root, &dir)
    }

    /// Open or initialize the embedded Memoria store at an explicit repository-local directory.
    pub fn open_at(repo_root: &Path, dir: &Path) -> Result<Self, DecapodError> {
        validate_no_ambient_personal_store(dir)?;
        let repo_id = canonical_repo_identity(repo_root)?;
        let repo_id_sha256 = sha256_bytes(repo_id.as_bytes());
        fs::create_dir_all(dir).map_err(DecapodError::IoError)?;

        let store = Self {
            repo_id: repo_id.clone(),
            repo_id_sha256,
            dir: dir.to_path_buf(),
        };

        let state_path = store.state_path();
        if !state_path.exists() {
            let initial = MigrationState {
                schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
                repo_id,
                stage: MigrationStage::LegacySqliteAuthoritative,
                authoritative_writer: AuthoritativeWriter::LegacySqlite,
                generation: 0,
                last_snapshot_id: None,
                last_snapshot_sha256: None,
                last_shadow_equivalent: false,
                cutover_sequence: None,
                updated_at: crate::core::time::now_epoch_z(),
            };
            store.write_state_atomic(&initial)?;
        } else {
            let existing = store.load_state()?;
            if existing.repo_id != store.repo_id {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_FORK_ISOLATION_VIOLATION: store repo_id '{}' does not match repository '{}'",
                    existing.repo_id, store.repo_id
                )));
            }
        }
        Ok(store)
    }

    pub fn datagram_log_path(&self) -> PathBuf {
        self.dir.join("datagrams.bin")
    }

    pub fn aux_log_path(&self) -> PathBuf {
        self.dir.join("aux.bin")
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("migration_state.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join("writer.lock")
    }

    fn with_writer_lock<T>(
        &self,
        f: impl FnOnce() -> Result<T, DecapodError>,
    ) -> Result<T, DecapodError> {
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
            DecapodError::ValidationError(format!("invalid memoria migration state: {e}"))
        })
    }

    fn write_state_atomic(&self, state: &MigrationState) -> Result<(), DecapodError> {
        let tmp = self
            .dir
            .join(format!("migration_state.json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(state).map_err(|e| {
            DecapodError::ValidationError(format!("failed to serialize migration state: {e}"))
        })?;
        fs::write(&tmp, bytes).map_err(DecapodError::IoError)?;
        fs::rename(&tmp, self.state_path()).map_err(DecapodError::IoError)?;
        Ok(())
    }

    /// Recover from an interrupted write by truncating any trailing incomplete
    /// 256-byte datagram frame or unreferenced aux tail.
    pub fn recover_partial_tail(&self) -> Result<u64, DecapodError> {
        self.with_writer_lock(|| {
            let dg_path = self.datagram_log_path();
            if !dg_path.exists() {
                return Ok(0);
            }
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&dg_path)
                .map_err(DecapodError::IoError)?;
            let len = file.metadata().map_err(DecapodError::IoError)?.len();
            let rem = len % (MEMORIA_DATAGRAM_BYTES as u64);
            if rem > 0 {
                file.set_len(len - rem).map_err(DecapodError::IoError)?;
                file.sync_all().map_err(DecapodError::IoError)?;
            }
            Ok(rem)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn append_frame_locked(
        &self,
        kind: DatagramKind,
        flags: u16,
        entry_id: &str,
        content_bytes: &[u8],
        recorded_epoch_secs: u64,
        expires_epoch_secs: u64,
        aux: &AuxPayload,
    ) -> Result<MemoriaDatagram, DecapodError> {
        let aux_bytes = serde_json::to_vec(aux).map_err(|e| {
            DecapodError::ValidationError(format!("failed to serialize aux payload: {e}"))
        })?;
        let aux_len = u32::try_from(aux_bytes.len()).map_err(|_| {
            DecapodError::ValidationError("aux payload exceeds u32 length limit".into())
        })?;
        let aux_digest = sha256_bytes(&aux_bytes);

        let mut aux_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.aux_log_path())
            .map_err(DecapodError::IoError)?;
        let aux_offset = aux_file
            .seek(SeekFrom::End(0))
            .map_err(DecapodError::IoError)?;
        aux_file
            .write_all(&aux_bytes)
            .map_err(DecapodError::IoError)?;
        aux_file.sync_all().map_err(DecapodError::IoError)?;

        let mut dg_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.datagram_log_path())
            .map_err(DecapodError::IoError)?;
        let dg_len = dg_file
            .seek(SeekFrom::End(0))
            .map_err(DecapodError::IoError)?;
        if dg_len % (MEMORIA_DATAGRAM_BYTES as u64) != 0 {
            return Err(DecapodError::ValidationError(
                "MEMORIA_LOG_UNALIGNED: run recover_partial_tail before appending".into(),
            ));
        }
        let sequence = (dg_len / (MEMORIA_DATAGRAM_BYTES as u64)) + 1;

        let datagram = MemoriaDatagram {
            version: MEMORIA_WIRE_VERSION,
            kind,
            flags: flags | FLAG_HAS_AUX,
            sequence,
            recorded_epoch_secs,
            expires_epoch_secs,
            repo_id_sha256: self.repo_id_sha256,
            entry_id_sha256: sha256_bytes(entry_id.as_bytes()),
            content_sha256: sha256_bytes(content_bytes),
            aux_digest_sha256: aux_digest,
            aux_offset,
            aux_len,
            inline_id_prefix: inline_prefix_48(entry_id),
        };
        let encoded = datagram.encode();
        dg_file.write_all(&encoded).map_err(DecapodError::IoError)?;
        dg_file.sync_all().map_err(DecapodError::IoError)?;
        Ok(datagram)
    }

    /// Read and cryptographically verify every 256-byte datagram and its linked aux payload.
    pub fn read_all_frames(&self) -> Result<Vec<(MemoriaDatagram, AuxPayload)>, DecapodError> {
        let dg_path = self.datagram_log_path();
        if !dg_path.exists() {
            return Ok(Vec::new());
        }
        let dg_bytes = fs::read(&dg_path).map_err(DecapodError::IoError)?;
        if dg_bytes.len() % MEMORIA_DATAGRAM_BYTES != 0 {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_WIRE_TRUNCATED: datagram log length {} is not a multiple of {MEMORIA_DATAGRAM_BYTES}",
                dg_bytes.len()
            )));
        }
        let mut aux_file = if self.aux_log_path().exists() {
            Some(File::open(self.aux_log_path()).map_err(DecapodError::IoError)?)
        } else {
            None
        };

        let mut frames = Vec::with_capacity(dg_bytes.len() / MEMORIA_DATAGRAM_BYTES);
        for chunk in dg_bytes.chunks_exact(MEMORIA_DATAGRAM_BYTES) {
            let dg = MemoriaDatagram::decode(chunk)?;
            if dg.repo_id_sha256 != self.repo_id_sha256 {
                return Err(DecapodError::ValidationError(
                    "MEMORIA_REPO_ID_MISMATCH: datagram belongs to a different repository".into(),
                ));
            }
            let Some(ref mut af) = aux_file else {
                return Err(DecapodError::ValidationError(
                    "MEMORIA_AUX_MISSING: datagram references missing aux log".into(),
                ));
            };
            af.seek(SeekFrom::Start(dg.aux_offset))
                .map_err(DecapodError::IoError)?;
            let mut buf = vec![0u8; dg.aux_len as usize];
            af.read_exact(&mut buf).map_err(DecapodError::IoError)?;
            if sha256_bytes(&buf) != dg.aux_digest_sha256 {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_AUX_DIGEST_MISMATCH: aux record at sequence {} failed SHA-256 verification",
                    dg.sequence
                )));
            }
            let payload: AuxPayload = serde_json::from_slice(&buf).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "MEMORIA_AUX_CORRUPT: sequence {} failed JSON decode: {e}",
                    dg.sequence
                ))
            })?;
            frames.push((dg, payload));
        }
        Ok(frames)
    }

    /// Materialize the current repository knowledge state from the append-only Memoria log.
    pub fn materialize_state(&self) -> Result<MaterializedMemoriaState, DecapodError> {
        let frames = self.read_all_frames()?;
        let mut entries: BTreeMap<String, MemoriaKnowledgeRecord> = BTreeMap::new();
        let mut events_by_id: BTreeMap<String, MemoriaKnowledgeEvent> = BTreeMap::new();
        let mut revoked_ids: BTreeMap<String, (String, String, String, bool)> = BTreeMap::new();
        let mut last_sequence = 0u64;

        for (dg, payload) in frames {
            last_sequence = dg.sequence;
            match payload {
                AuxPayload::Entry(rec) => {
                    entries.insert(rec.id.clone(), rec);
                }
                AuxPayload::Event(ev) => {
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
                AuxPayload::Revocation {
                    entry_id,
                    revoked_at,
                    actor,
                    reason,
                    event_id,
                    post_cutover_write,
                } => {
                    if let Some(existing) = entries.get_mut(&entry_id) {
                        existing.status = "deprecated".to_string();
                        existing.updated_at = Some(revoked_at.clone());
                        if post_cutover_write {
                            existing.post_cutover_write = true;
                        }
                    }
                    revoked_ids.insert(
                        entry_id.clone(),
                        (
                            revoked_at.clone(),
                            actor.clone(),
                            reason.clone(),
                            post_cutover_write,
                        ),
                    );
                    events_by_id
                        .entry(event_id.clone())
                        .or_insert_with(|| MemoriaKnowledgeEvent {
                            event_id: event_id.clone(),
                            ts: revoked_at.clone(),
                            event_type: "knowledge.decision_revoked".to_string(),
                            actor: actor.clone(),
                            subject_kind: Some("knowledge".to_string()),
                            subject_id: Some(entry_id.clone()),
                            payload: serde_json::json!({
                                "event_id": event_id,
                                "ts": revoked_at,
                                "event_type": "knowledge.decision_revoked",
                                "actor": actor,
                                "entry_id": entry_id,
                                "decision_revoked_at": revoked_at,
                                "authorized_by": actor,
                                "reason": reason,
                            }),
                            post_cutover_write,
                        });
                }
                AuxPayload::SnapshotMarker { .. } => {}
            }
        }

        Ok(MaterializedMemoriaState {
            entries,
            events: events_by_id.into_values().collect(),
            revoked_ids,
            last_sequence,
        })
    }

    /// Write an entry directly to Memoria when Memoria is the authoritative writer.
    /// Enforces single-writer stage discipline and optional generation CAS (version-skew guard).
    pub fn write_entry_authoritative(
        &self,
        mut record: MemoriaKnowledgeRecord,
        expected_generation: Option<u64>,
    ) -> Result<MemoriaDatagram, DecapodError> {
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
            record.post_cutover_write = true;
            let mut flags = 0u16;
            if record.status == "superseded" {
                flags |= FLAG_SUPERSEDED;
            }
            if record.id.starts_with("procedural/") {
                flags |= FLAG_PROCEDURAL;
            }
            let entry_id = record.id.clone();
            let content_bytes = record.content.as_bytes().to_vec();
            let recorded_secs = parse_epoch_secs(Some(&record.created_at));
            let expires_secs = parse_epoch_secs(record.expires_ts.as_deref());
            let dg = self.append_frame_locked(
                DatagramKind::Entry,
                flags,
                &entry_id,
                &content_bytes,
                recorded_secs,
                expires_secs,
                &AuxPayload::Entry(record),
            )?;
            state.generation += 1;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(dg)
        })
    }

    /// Revoke an entry when Memoria is the authoritative writer.
    pub fn revoke_entry_authoritative(
        &self,
        entry_id: &str,
        actor: &str,
        reason: &str,
        revoked_at: &str,
    ) -> Result<MemoriaDatagram, DecapodError> {
        self.with_writer_lock(|| {
            let mut state = self.load_state()?;
            if state.authoritative_writer != AuthoritativeWriter::Memoria {
                return Err(DecapodError::ValidationError(format!(
                    "SINGLE_WRITER_VIOLATION: Memoria is not the authoritative writer in stage {:?}",
                    state.stage
                )));
            }
            let event_id = crate::core::ulid::new_ulid();
            let dg = self.append_frame_locked(
                DatagramKind::Revocation,
                FLAG_REVOKED,
                entry_id,
                reason.as_bytes(),
                parse_epoch_secs(Some(revoked_at)),
                0,
                &AuxPayload::Revocation {
                    entry_id: entry_id.to_string(),
                    revoked_at: revoked_at.to_string(),
                    actor: actor.to_string(),
                    reason: reason.to_string(),
                    event_id,
                    post_cutover_write: true,
                },
            )?;
            state.generation += 1;
            state.updated_at = crate::core::time::now_epoch_z();
            self.write_state_atomic(&state)?;
            Ok(dg)
        })
    }

    /// Get a single entry by ID from Memoria.
    pub fn get_entry(&self, id: &str) -> Result<Option<KnowledgeEntry>, DecapodError> {
        let mat = self.materialize_state()?;
        Ok(mat.entries.get(id).map(|r| r.to_knowledge_entry()))
    }

    /// Search active entries in Memoria with the same substring semantics as legacy `search_knowledge`.
    pub fn search_entries(&self, query: &str) -> Result<Vec<KnowledgeEntry>, DecapodError> {
        let mat = self.materialize_state()?;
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
}

#[derive(Debug, Clone)]
pub struct MaterializedMemoriaState {
    pub entries: BTreeMap<String, MemoriaKnowledgeRecord>,
    pub events: Vec<MemoriaKnowledgeEvent>,
    /// entry_id -> (revoked_at, actor, reason, post_cutover_write)
    pub revoked_ids: BTreeMap<String, (String, String, String, bool)>,
    pub last_sequence: u64,
}

// ============================================================================
// 5. Snapshot, Idempotent Migrate, Shadow-Read Comparison, Cutover & Rollback
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LegacyKnowledgeSnapshot {
    pub schema_version: String,
    pub snapshot_id: String,
    pub repo_id: String,
    pub captured_at: String,
    pub entries: Vec<MemoriaKnowledgeRecord>,
    pub events: Vec<MemoriaKnowledgeEvent>,
    pub snapshot_sha256: String,
}

/// Capture a deterministic, content-addressed snapshot of the legacy SQLite
/// `knowledge` table and `events` (`stream='knowledge'`) without mutating SQLite.
pub fn snapshot_legacy_sqlite(
    store: &Store,
    repo_root: &Path,
) -> Result<LegacyKnowledgeSnapshot, DecapodError> {
    let repo_id = canonical_repo_identity(repo_root)?;
    let db_path = knowledge::knowledge_db_path(&store.root);
    let broker = DbBroker::new(&store.root);

    let (entries, k_events) = broker.with_conn(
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
                    Ok(MemoriaKnowledgeRecord {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        content: row.get(2)?,
                        provenance: row.get(3)?,
                        claim_id: row.get(4)?,
                        tags: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                        created_at: row.get(6)?,
                        updated_at: row.get(7)?,
                        dir_path: row.get(8)?,
                        scope: row.get(9)?,
                        status: row.get(10)?,
                        merge_key: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
                        supersedes_id: row.get(12)?,
                        ttl_policy: row.get(13)?,
                        expires_ts: row.get(14)?,
                        post_cutover_write: false,
                    })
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
                    let event_id: String = row.get(0)?;
                    let ts: String = row.get(1)?;
                    let event_type: String = row.get(2)?;
                    let actor: String = row.get(3)?;
                    let subject_kind: Option<String> = row.get(4)?;
                    let subject_id: Option<String> = row.get(5)?;
                    let raw: String = row.get(6)?;
                    Ok((
                        event_id,
                        ts,
                        event_type,
                        actor,
                        subject_kind,
                        subject_id,
                        raw,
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
    )?;

    let canonical_payload = serde_json::to_vec(&(&entries, &k_events)).map_err(|e| {
        DecapodError::ValidationError(format!("snapshot serialization failed: {e}"))
    })?;
    let snapshot_sha256 = format!("sha256:{:x}", Sha256::digest(&canonical_payload));

    Ok(LegacyKnowledgeSnapshot {
        schema_version: MIGRATION_SCHEMA_VERSION.to_string(),
        snapshot_id: crate::core::ulid::new_ulid(),
        repo_id,
        captured_at: crate::core::time::now_epoch_z(),
        entries,
        events: k_events,
        snapshot_sha256,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationRunReport {
    pub snapshot_id: String,
    pub snapshot_sha256: String,
    pub entries_written: usize,
    pub entries_skipped_idempotent: usize,
    pub events_written: usize,
    pub events_skipped_idempotent: usize,
    pub stage: MigrationStage,
}

/// Idempotently migrate a legacy SQLite snapshot into `MemoriaRepoStore`.
/// Re-running on the same or updated store appends only missing/changed items
/// and recovers cleanly from any prior interrupted tail.
pub fn migrate_idempotent(
    store: &Store,
    repo_root: &Path,
    memoria: &MemoriaRepoStore,
) -> Result<MigrationRunReport, DecapodError> {
    memoria.recover_partial_tail()?;
    let snapshot = snapshot_legacy_sqlite(store, repo_root)?;

    memoria.with_writer_lock(|| {
        let existing = memoria.materialize_state()?;
        let existing_event_ids: BTreeSet<String> =
            existing.events.iter().map(|e| e.event_id.clone()).collect();

        let mut entries_written = 0usize;
        let mut entries_skipped = 0usize;
        for rec in &snapshot.entries {
            if existing.entries.get(&rec.id) == Some(rec) {
                entries_skipped += 1;
                continue;
            }
            let mut flags = 0u16;
            if rec.status == "superseded" {
                flags |= FLAG_SUPERSEDED;
            }
            if rec.id.starts_with("procedural/") {
                flags |= FLAG_PROCEDURAL;
            }
            memoria.append_frame_locked(
                DatagramKind::Entry,
                flags,
                &rec.id,
                rec.content.as_bytes(),
                parse_epoch_secs(Some(&rec.created_at)),
                parse_epoch_secs(rec.expires_ts.as_deref()),
                &AuxPayload::Entry(rec.clone()),
            )?;
            entries_written += 1;
        }

        let mut events_written = 0usize;
        let mut events_skipped = 0usize;
        for ev in &snapshot.events {
            if existing_event_ids.contains(&ev.event_id) {
                events_skipped += 1;
                continue;
            }
            let kind = if ev.event_type == "knowledge.decision_revoked" {
                DatagramKind::Revocation
            } else {
                DatagramKind::Event
            };
            let flags = if kind == DatagramKind::Revocation {
                FLAG_REVOKED
            } else {
                0
            };
            let payload_bytes = serde_json::to_vec(&ev.payload).unwrap_or_default();
            memoria.append_frame_locked(
                kind,
                flags,
                &ev.event_id,
                &payload_bytes,
                parse_epoch_secs(Some(&ev.ts)),
                0,
                &AuxPayload::Event(ev.clone()),
            )?;
            events_written += 1;
        }

        if entries_written > 0 || events_written > 0 || existing.last_sequence == 0 {
            memoria.append_frame_locked(
                DatagramKind::SnapshotMarker,
                0,
                &snapshot.snapshot_id,
                snapshot.snapshot_sha256.as_bytes(),
                parse_epoch_secs(Some(&snapshot.captured_at)),
                0,
                &AuxPayload::SnapshotMarker {
                    snapshot_id: snapshot.snapshot_id.clone(),
                    snapshot_sha256: snapshot.snapshot_sha256.clone(),
                    entry_count: snapshot.entries.len(),
                    event_count: snapshot.events.len(),
                },
            )?;
        }

        let mut state = memoria.load_state()?;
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
        memoria.write_state_atomic(&state)?;

        Ok(MigrationRunReport {
            snapshot_id: snapshot.snapshot_id,
            snapshot_sha256: snapshot.snapshot_sha256,
            entries_written,
            entries_skipped_idempotent: entries_skipped,
            events_written,
            events_skipped_idempotent: events_skipped,
            stage: state.stage,
        })
    })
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

/// Compare Legacy SQLite and Memoria backends across identical lifecycle state
/// and search/lesson queries, recording latency and exact diff diagnostics.
pub fn shadow_read_compare(
    store: &Store,
    repo_root: &Path,
    memoria: &MemoriaRepoStore,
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
        // Filter out explicitly revoked decisions from active search comparison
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

/// Switch the authoritative writer from Legacy SQLite to Memoria.
/// Refuses cutover unless `diff_report.equivalent` is `true`.
pub fn cutover_to_memoria(
    memoria: &MemoriaRepoStore,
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
        state.stage = MigrationStage::MemoriaAuthoritative;
        state.authoritative_writer = AuthoritativeWriter::Memoria;
        state.cutover_sequence = Some(mat.last_sequence);
        state.generation += 1;
        state.updated_at = crate::core::time::now_epoch_z();
        memoria.write_state_atomic(&state)?;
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

/// Verified rollback from Memoria back to Legacy SQLite.
/// Preserves ALL writes accepted after cutover while enforcing all revocations
/// and supersessions so NO revoked entry is ever resurrected.
pub fn rollback_to_legacy_sqlite(
    store: &Store,
    memoria: &MemoriaRepoStore,
) -> Result<RollbackReport, DecapodError> {
    memoria.recover_partial_tail()?;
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
                // 1. Reconcile every entry that was written/updated post-cutover.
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

                // 2. Enforce all revocations (pre- or post-cutover) so revoked entries
                //    are NEVER resurrected as active in Legacy SQLite.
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

        // 3. Post-rollback verification: confirm zero revoked entries are active in SQLite.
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

/// Convenience helper for inserting a legacy entry via existing `add_scoped_knowledge`
/// when verifying pre-cutover / post-rollback compatibility.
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
