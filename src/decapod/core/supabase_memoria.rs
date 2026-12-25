//! Native Supabase/PostgreSQL Memoria storage driver for `[repo].backend = "darkmatter"`
//! (`memoria.supabase-native.v1`, Propodus Migration 136).
//!
//! Stores Memoria's Glacier v2 binary segments (`MSV20001`), SHA-256 content-addressed
//! overflow blobs, hot frontier snapshots, exclusive CAS leases, policy grants, and
//! 1-RTT lookup rows straight into Propodus PostgreSQL (`memoria_objects`, `memoria_refs`,
//! `memoria_record_index`, `memoria_edges`) via Dactyl's authenticated control-RPC
//! transport (`propodus_memoria_write_v1` / `propodus_memoria_read_v1`).
//!
//! Zero Git subprocesses, zero `<repo>.decapod` sibling Git repository, zero `.decapod/memoria/`
//! repo tracking, and zero local SQLite `.decapod/data/decapod.db` fallback.

#![forbid(unsafe_code)]

use crate::core::error::DecapodError;
use crate::core::state_backend::LeaseAuthority;
use memoria_core::{
    DatagramPlane, Field, Value as MetaValue,
    codec::sha256_hex,
    git_transport::RefCasOp,
    scale_store::{GlacierBitemporalStatus, GlacierV2Record, normalize_words},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub const MEMORIA_SUPABASE_SCHEMA_VERSION: &str = "memoria.supabase-native.v1";
pub const PROPODUS_MEMORIA_WRITE_RPC: &str = "propodus_memoria_write_v1";
pub const PROPODUS_MEMORIA_READ_RPC: &str = "propodus_memoria_read_v1";
pub const MAX_SUPABASE_MEMORIA_OBJECT_BYTES: usize = 1024 * 1024;

/// Strict RFC 4648 standard Base64 encoder (pure Rust, zero unsafe).
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}

/// Strict RFC 4648 standard Base64 decoder rejecting malformed input.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, DecapodError> {
    let raw = input.as_bytes();
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    if !raw.len().is_multiple_of(4) {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_OBJECT_CORRUPT: invalid base64 length {}",
            raw.len()
        )));
    }
    let val = |b: u8| -> Result<u8, DecapodError> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(DecapodError::ValidationError(format!(
                "MEMORIA_OBJECT_CORRUPT: invalid base64 byte 0x{b:02x}"
            ))),
        }
    };
    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    let total_chunks = raw.len() / 4;
    for (idx, chunk) in raw.chunks_exact(4).enumerate() {
        let is_last = idx + 1 == total_chunks;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' || (b & 0x0f) != 0 {
                return Err(DecapodError::ValidationError(
                    "MEMORIA_OBJECT_CORRUPT: invalid base64 padding".into(),
                ));
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err(DecapodError::ValidationError(
                    "MEMORIA_OBJECT_CORRUPT: invalid base64 padding".into(),
                ));
            }
            let c = val(chunk[2])?;
            if (c & 0x03) != 0 {
                return Err(DecapodError::ValidationError(
                    "MEMORIA_OBJECT_CORRUPT: non-canonical base64 trailing bits".into(),
                ));
            }
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2])?;
            let d = val(chunk[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

/// Transport boundary invoking Propodus's `propodus_memoria_write_v1` and
/// `propodus_memoria_read_v1` RPCs over DPoP-authenticated HTTPS (or an in-memory
/// ACID test harness).
pub trait SupabaseMemoriaTransport: Send + Sync {
    fn project_id(&self) -> &str;
    fn write_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError>;
    fn read_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError>;
}

/// Live Propodus/Supabase transport backed by `dactyl-db`'s `CloudConnector` control RPC.
#[cfg(feature = "supabase-cloud")]
pub struct DactylSupabaseMemoriaTransport {
    connector: dactyl_db::CloudConnector,
    bearer: String,
    project_id: String,
    project_root: PathBuf,
    origin: String,
    identity_canonical: String,
}

#[cfg(feature = "supabase-cloud")]
impl DactylSupabaseMemoriaTransport {
    pub fn from_project(project_root: &Path) -> Result<Self, DecapodError> {
        let identity = resolve_darkmatter_identity(project_root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(project_root, &identity)?;
        let origin = connector.origin().to_string();
        Ok(Self {
            connector,
            bearer,
            project_id: routed.canonical_name,
            project_root: project_root.to_path_buf(),
            origin,
            identity_canonical: identity.canonical_name,
        })
    }

    fn report_if_auth_rejected(&self, error: &DecapodError) {
        if crate::core::cloud_todo_operation::failure_kind(error)
            == crate::core::cloud_todo_operation::FailureKind::Authentication
        {
            let _ = crate::core::cloud_client::record_rejected_credential_for_identity(
                &self.project_root,
                &self.origin,
                &self.identity_canonical,
                &self.project_id,
                &self.bearer,
            );
        }
    }
}

#[cfg(feature = "supabase-cloud")]
impl SupabaseMemoriaTransport for DactylSupabaseMemoriaTransport {
    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn write_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError> {
        let mut req_meta = dactyl_db::CloudResponseMetadata::default();
        self.connector
            .control_request_with_metadata(
                PROPODUS_MEMORIA_WRITE_RPC,
                payload,
                Some(&self.bearer),
                None,
                dactyl_db::OperationKind::Write,
                dactyl_db::ResourceBudget::default(),
                &mut req_meta,
            )
            .map_err(|err| {
                let mapped = crate::core::cloud_client::transport_error_for_repository(
                    err,
                    Some(&self.project_id),
                );
                self.report_if_auth_rejected(&mapped);
                mapped
            })
    }

    fn read_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError> {
        let mut req_meta = dactyl_db::CloudResponseMetadata::default();
        self.connector
            .control_request_with_metadata(
                PROPODUS_MEMORIA_READ_RPC,
                payload,
                Some(&self.bearer),
                None,
                dactyl_db::OperationKind::Read,
                crate::core::cloud_client::cloud_read_retry_budget(),
                &mut req_meta,
            )
            .map_err(|err| {
                let mapped = crate::core::cloud_client::transport_error_for_read(
                    err,
                    Some(&self.project_id),
                );
                self.report_if_auth_rejected(&mapped);
                mapped
            })
    }
}

/// Resolve Darkmatter repository identity without imposing a hard GitHub remote gate
/// when a project operates purely over Supabase Memoria (falls back to `.decapod/config.toml`
/// `product_name` or project directory name if no Git `origin` is configured).
pub fn resolve_darkmatter_identity(
    project_root: &Path,
) -> Result<crate::core::repo_identity::RepositoryIdentity, DecapodError> {
    if let Ok(identity) = crate::core::repo_identity::resolve_repository_identity(project_root) {
        return Ok(identity);
    }
    let repo_name = crate::cli::DecapodProjectConfig::load(project_root)
        .ok()
        .and_then(|cfg| cfg.repo.product_name)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            project_root
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "darkmatter-project".to_string());
    let clean_repo: String = repo_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    Ok(crate::core::repo_identity::RepositoryIdentity {
        canonical_name: format!("darkmatter/{clean_repo}"),
        owner: "darkmatter".to_string(),
        repository: clean_repo,
        remote_url: String::new(),
    })
}

// ============================================================================
// Process-Local Test Transport Registry (Offline Deterministic Conformance)
// ============================================================================

fn test_transport_registry() -> &'static RwLock<BTreeMap<PathBuf, Arc<dyn SupabaseMemoriaTransport>>>
{
    static REGISTRY: OnceLock<RwLock<BTreeMap<PathBuf, Arc<dyn SupabaseMemoriaTransport>>>> =
        OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// Register an in-memory or custom `SupabaseMemoriaTransport` for a project root
/// (used by integration tests to exercise the full `[repo].backend = "darkmatter"`
/// runtime without live network I/O).
pub fn register_transport_for_project(
    project_root: &Path,
    transport: Arc<dyn SupabaseMemoriaTransport>,
) {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(mut guard) = test_transport_registry().write() {
        guard.insert(key, transport);
    }
}

pub fn unregister_transport_for_project(project_root: &Path) {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(mut guard) = test_transport_registry().write() {
        guard.remove(&key);
    }
}

pub fn lookup_registered_transport(
    project_root: &Path,
) -> Option<Arc<dyn SupabaseMemoriaTransport>> {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    test_transport_registry()
        .read()
        .ok()
        .and_then(|g| g.get(&key).cloned())
}

// ============================================================================
// Commit-Manifest & Content-Addressed Binary Object Driver
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagedObject {
    object_key: String,
    content_sha256: String,
    object_kind: String,
    bytes: Vec<u8>,
}

impl StagedObject {
    fn new(object_key: String, object_kind: &str, bytes: Vec<u8>) -> Result<Self, DecapodError> {
        if bytes.len() > MAX_SUPABASE_MEMORIA_OBJECT_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_OBJECT_TOO_LARGE: '{}' is {} bytes (max {})",
                object_key,
                bytes.len(),
                MAX_SUPABASE_MEMORIA_OBJECT_BYTES
            )));
        }
        let content_sha256 = sha256_hex(&bytes);
        Ok(Self {
            object_key,
            content_sha256,
            object_kind: object_kind.to_string(),
            bytes,
        })
    }

    fn to_wire_json(&self) -> JsonValue {
        json!({
            "object_key": self.object_key,
            "content_sha256": self.content_sha256,
            "object_kind": self.object_kind,
            "byte_len": self.bytes.len(),
            "data_b64": base64_encode(&self.bytes),
        })
    }
}

#[derive(Debug, Clone)]
struct StagedCommit {
    objects: Vec<StagedObject>,
    manifest: BTreeMap<String, String>,
    index_rows: Vec<JsonValue>,
    message: String,
}

/// Supabase/PostgreSQL-native storage driver plugged directly into `SidecarStateRepo`.
///
/// Maps every Memoria binary file, commit tree manifest, lookup index row, and multi-ref
/// CAS operation onto `propodus_memoria_write_v1` / `propodus_memoria_read_v1`.
pub struct SupabaseMemoriaDriver {
    transport: Arc<dyn SupabaseMemoriaTransport>,
    actor: String,
    staged_commits: Mutex<BTreeMap<String, StagedCommit>>,
    manifest_cache: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
}

impl std::fmt::Debug for SupabaseMemoriaDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupabaseMemoriaDriver")
            .field("project_id", &self.transport.project_id())
            .field("actor", &self.actor)
            .finish_non_exhaustive()
    }
}

impl SupabaseMemoriaDriver {
    pub fn new(transport: Arc<dyn SupabaseMemoriaTransport>, actor: impl Into<String>) -> Self {
        Self {
            transport,
            actor: actor.into(),
            staged_commits: Mutex::new(BTreeMap::new()),
            manifest_cache: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn open_for_project(project_root: &Path) -> Result<Arc<Self>, DecapodError> {
        let actor = std::env::var("DECAPOD_AGENT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "decapod".to_string());
        if let Some(registered) = lookup_registered_transport(project_root) {
            return Ok(Arc::new(Self::new(registered, actor)));
        }
        #[cfg(feature = "supabase-cloud")]
        {
            let transport = DactylSupabaseMemoriaTransport::from_project(project_root)?;
            Ok(Arc::new(Self::new(Arc::new(transport), actor)))
        }
        #[cfg(not(feature = "supabase-cloud"))]
        {
            let _ = project_root;
            Err(DecapodError::Config(
                "Supabase Memoria backend requires building decapod with the `supabase-cloud` feature"
                    .to_string(),
            ))
        }
    }

    pub fn project_id(&self) -> &str {
        self.transport.project_id()
    }

    pub fn resolve_ref(&self, ref_name: &str) -> Result<Option<String>, DecapodError> {
        let resp = self.transport.read_rpc(&json!({
            "version": 1,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "project_id": self.transport.project_id(),
            "ref_names": [ref_name],
        }))?;
        if let Some(arr) = resp.get("refs").and_then(|v| v.as_array()) {
            for r in arr {
                if r.get("ref_name").and_then(|v| v.as_str()) == Some(ref_name) {
                    return Ok(r
                        .get("target_oid")
                        .and_then(|v| v.as_str())
                        .map(str::to_string));
                }
            }
        }
        Ok(None)
    }

    pub fn list_refs_with_oids(&self, prefix: &str) -> Result<Vec<(String, String)>, DecapodError> {
        let trimmed = prefix.trim_end_matches('/');
        let resp = self.transport.read_rpc(&json!({
            "version": 1,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "project_id": self.transport.project_id(),
            "ref_prefixes": [trimmed],
        }))?;
        let mut out = Vec::new();
        let slash = format!("{trimmed}/");
        if let Some(arr) = resp.get("refs").and_then(|v| v.as_array()) {
            for r in arr {
                if let (Some(name), Some(oid)) = (
                    r.get("ref_name").and_then(|v| v.as_str()),
                    r.get("target_oid").and_then(|v| v.as_str()),
                ) && (name == trimmed || name.starts_with(&slash))
                {
                    out.push((name.to_string(), oid.to_string()));
                }
            }
        }
        Ok(out)
    }

    fn fetch_object_bytes(&self, object_key: &str) -> Result<Option<Vec<u8>>, DecapodError> {
        let resp = self.transport.read_rpc(&json!({
            "version": 1,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "project_id": self.transport.project_id(),
            "object_keys": [object_key],
        }))?;
        let Some(arr) = resp.get("objects").and_then(|v| v.as_array()) else {
            return Ok(None);
        };
        for item in arr {
            if item.get("object_key").and_then(|v| v.as_str()) == Some(object_key) {
                let declared_sha = item
                    .get("content_sha256")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        DecapodError::ValidationError(
                            "MEMORIA_OBJECT_CORRUPT: missing content_sha256".into(),
                        )
                    })?;
                let b64 = item
                    .get("data_b64")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        DecapodError::ValidationError(
                            "MEMORIA_OBJECT_CORRUPT: missing data_b64".into(),
                        )
                    })?;
                let bytes = base64_decode(b64)?;
                let actual = sha256_hex(&bytes);
                if actual != declared_sha {
                    return Err(DecapodError::ValidationError(format!(
                        "MEMORIA_OBJECT_CORRUPT: sha256 mismatch for '{object_key}': expected {declared_sha}, got {actual}"
                    )));
                }
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }

    fn load_commit_manifest(
        &self,
        commit_oid: &str,
    ) -> Result<Option<BTreeMap<String, String>>, DecapodError> {
        if let Some(staged) = self
            .staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(commit_oid)
        {
            return Ok(Some(staged.manifest.clone()));
        }
        if let Some(cached) = self
            .manifest_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(commit_oid)
        {
            return Ok(Some(cached.clone()));
        }
        let manifest_key = format!("commits/{commit_oid}.json");
        let Some(bytes) = self.fetch_object_bytes(&manifest_key)? else {
            return Ok(None);
        };
        let manifest: BTreeMap<String, String> = serde_json::from_slice(&bytes).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_OBJECT_CORRUPT: invalid commit manifest {commit_oid}: {e}"
            ))
        })?;
        self.manifest_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(commit_oid.to_string(), manifest.clone());
        Ok(Some(manifest))
    }

    pub fn read_commit_blob(
        &self,
        commit_oid: &str,
        rel_path: &str,
    ) -> Result<Option<Vec<u8>>, DecapodError> {
        let clean = rel_path.trim_start_matches('/');
        if let Some(staged) = self
            .staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(commit_oid)
            && let Some(obj_key) = staged.manifest.get(clean)
            && let Some(found) = staged.objects.iter().find(|o| &o.object_key == obj_key)
        {
            return Ok(Some(found.bytes.clone()));
        }
        let Some(manifest) = self.load_commit_manifest(commit_oid)? else {
            return Ok(None);
        };
        let Some(obj_key) = manifest.get(clean) else {
            return Ok(None);
        };
        self.fetch_object_bytes(obj_key)
    }

    pub fn list_commit_paths(
        &self,
        commit_oid: &str,
        subdir: &str,
    ) -> Result<Vec<String>, DecapodError> {
        let Some(manifest) = self.load_commit_manifest(commit_oid)? else {
            return Ok(Vec::new());
        };
        let clean_sub = subdir.trim_matches('/');
        let prefix = if clean_sub.is_empty() {
            String::new()
        } else {
            format!("{clean_sub}/")
        };
        Ok(manifest
            .keys()
            .filter(|k| prefix.is_empty() || k.as_str() == clean_sub || k.starts_with(&prefix))
            .cloned()
            .collect())
    }

    fn classify_object_kind(rel_path: &str) -> &'static str {
        if rel_path.ends_with(".seg") {
            "glacier_v2_segment"
        } else if rel_path.ends_with(".blob") {
            "overflow_blob"
        } else if rel_path.ends_with(".mba") {
            "glacier_v2_archive_block"
        } else if rel_path.ends_with(".led") {
            "glacier_v2_ledger"
        } else if rel_path == "frontier/active.json" {
            "frontier_state"
        } else if rel_path == "lease.json" {
            "lease_state"
        } else if rel_path == "resource.json" {
            "resource_lock"
        } else if rel_path.starts_with("policy/") {
            "policy_grants"
        } else if rel_path == "presence.json" {
            "presence"
        } else if rel_path == "manifest.json" {
            "manifest"
        } else {
            "raw"
        }
    }

    pub fn stage_unattached_commit(
        &self,
        parent_oid: Option<&str>,
        files: &[(String, Vec<u8>)],
        index_rows: Vec<JsonValue>,
        message: &str,
    ) -> Result<String, DecapodError> {
        let mut manifest = if let Some(parent) = parent_oid {
            self.load_commit_manifest(parent)?.unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let mut objects = Vec::with_capacity(files.len() + 1);
        for (rel, bytes) in files {
            let clean = rel.trim_start_matches('/').to_string();
            let sha = sha256_hex(bytes);
            let obj_key = if clean.starts_with("note-data/aux/") {
                clean.clone()
            } else {
                format!("objects/{}/{sha}.bin", &sha[..2])
            };
            let kind = Self::classify_object_kind(&clean);
            objects.push(StagedObject::new(obj_key.clone(), kind, bytes.clone())?);
            manifest.insert(clean, obj_key);
        }
        let manifest_bytes = serde_json::to_vec(&manifest)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let oid_seed = serde_json::json!({
            "parent": parent_oid,
            "manifest_sha256": sha256_hex(&manifest_bytes),
            "message": message,
        });
        let full_hash = sha256_hex(oid_seed.to_string().as_bytes());
        let commit_oid = full_hash[..40].to_string();
        let manifest_key = format!("commits/{commit_oid}.json");
        objects.push(StagedObject::new(manifest_key, "raw", manifest_bytes)?);

        self.staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                commit_oid.clone(),
                StagedCommit {
                    objects,
                    manifest,
                    index_rows,
                    message: message.to_string(),
                },
            );
        Ok(commit_oid)
    }

    pub fn execute_multi_ref_cas(&self, ops: &[RefCasOp]) -> Result<LeaseAuthority, DecapodError> {
        let mut objects_by_key: BTreeMap<String, StagedObject> = BTreeMap::new();
        let mut index_rows: Vec<JsonValue> = Vec::new();
        let mut ref_ops_json: Vec<JsonValue> = Vec::with_capacity(ops.len());
        let mut messages: Vec<String> = Vec::new();
        let mut committed_oids: Vec<String> = Vec::new();

        {
            let staged = self
                .staged_commits
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            for op in ops {
                match op {
                    RefCasOp::Update {
                        ref_name,
                        new_oid,
                        expected_old_oid,
                    } => {
                        if let Some(sc) = staged.get(new_oid) {
                            for obj in &sc.objects {
                                objects_by_key.insert(obj.object_key.clone(), obj.clone());
                            }
                            index_rows.extend(sc.index_rows.iter().cloned());
                            if !sc.message.is_empty() {
                                messages.push(sc.message.clone());
                            }
                            committed_oids.push(new_oid.clone());
                        }
                        ref_ops_json.push(json!({
                            "op": "update",
                            "ref_name": ref_name,
                            "new_oid": new_oid,
                            "expected_oid": expected_old_oid,
                        }));
                    }
                    RefCasOp::Delete {
                        ref_name,
                        expected_old_oid,
                    } => {
                        ref_ops_json.push(json!({
                            "op": "delete",
                            "ref_name": ref_name,
                            "expected_oid": expected_old_oid,
                        }));
                    }
                }
            }
        }

        let wire_objects: Vec<JsonValue> = objects_by_key
            .values()
            .map(StagedObject::to_wire_json)
            .collect();
        let payload = json!({
            "version": 1,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "project_id": self.transport.project_id(),
            "actor": self.actor,
            "message": messages.join("; "),
            "objects": wire_objects,
            "ref_ops": ref_ops_json,
            "index_rows": index_rows,
            "edges": [],
        });

        let resp = self.transport.write_rpc(&payload)?;
        if resp.get("cas_conflict").and_then(|v| v.as_bool()) == Some(true) {
            let detail = resp
                .get("detail")
                .and_then(|v| v.as_str())
                .unwrap_or("supabase memoria ref CAS conflict");
            return Err(DecapodError::ValidationError(format!(
                "CAS_CONFLICT: {detail}"
            )));
        }
        if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(DecapodError::ValidationError(format!(
                "SUPABASE_MEMORIA_WRITE_FAILED: unexpected response {}",
                resp
            )));
        }

        // Move committed commit manifests to the read cache and drop from pending stage.
        let mut staged = self
            .staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut cache = self
            .manifest_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for oid in committed_oids {
            if let Some(sc) = staged.remove(&oid) {
                cache.insert(oid, sc.manifest);
            }
        }

        Ok(LeaseAuthority::RemoteCasAuthoritative)
    }

    /// Atomically commit `files` + optional `memoria_record_index` rows onto `ref_name`
    /// with bounded CAS retry.
    pub fn commit_files_to_ref(
        &self,
        ref_name: &str,
        files: &[(String, Vec<u8>)],
        index_rows: Vec<JsonValue>,
        message: &str,
    ) -> Result<String, DecapodError> {
        for attempt in 0..8 {
            let base = self.resolve_ref(ref_name)?;
            let new_oid =
                self.stage_unattached_commit(base.as_deref(), files, index_rows.clone(), message)?;
            let op = RefCasOp::Update {
                ref_name: ref_name.to_string(),
                new_oid: new_oid.clone(),
                expected_old_oid: base,
            };
            match self.execute_multi_ref_cas(&[op]) {
                Ok(_) => return Ok(new_oid),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:") && attempt + 1 < 8 =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(format!(
            "CAS_CONFLICT: exceeded retries committing to {ref_name}"
        )))
    }

    pub fn query_indexed_records(
        &self,
        record_query: JsonValue,
    ) -> Result<JsonValue, DecapodError> {
        self.transport.read_rpc(&json!({
            "version": 1,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "project_id": self.transport.project_id(),
            "record_query": record_query,
        }))
    }
}

/// Build a canonical `memoria_record_index` JSON row from a `GlacierV2Record` so
/// Propodus PostgreSQL supports 1-RTT lookups by `RecordId`, `DatagramPlane`,
/// `Sensitivity`, `scope`, `entry_id`, `writer_id`, and normalized terms.
#[allow(clippy::too_many_arguments)]
pub fn build_glacier_index_row(
    rec: &GlacierV2Record,
    writer_id: &str,
    seg_object_key: &str,
    entry_id: Option<&str>,
    scope: Option<&str>,
    merge_key: Option<&str>,
    supersedes_id: Option<&str>,
    title: &str,
    extra_text: &str,
) -> JsonValue {
    let plane_str = match rec.plane {
        DatagramPlane::AdvisoryMemory => "advisory_memory",
        DatagramPlane::ControlPlane => "control_plane",
    };
    let sensitivity = rec
        .metadata()
        .ok()
        .and_then(|m| match m.get(Field::Sensitivity) {
            Some(MetaValue::Sensitivity(s)) => Some(s as u8),
            _ => None,
        });
    let (status_str, valid_from, valid_until, recorded_at) = if let Some(ref bt) = rec.bitemporal {
        let st = match bt.status {
            GlacierBitemporalStatus::Active => "active",
            GlacierBitemporalStatus::Withdrawn => "withdrawn",
            GlacierBitemporalStatus::Superseded => "superseded",
        };
        (
            st,
            bt.valid_from_unix,
            bt.valid_until_unix,
            bt.recorded_at_unix,
        )
    } else {
        ("active", None, None, rec.time_unix)
    };
    let mut terms: BTreeSet<String> = normalize_words(&rec.payload).into_iter().collect();
    for w in normalize_words(title) {
        terms.insert(w);
    }
    for w in normalize_words(extra_text) {
        terms.insert(w);
    }
    let search_terms: Vec<String> = terms.into_iter().take(128).collect();
    let labels_i32: Vec<i32> = rec.labels.iter().map(|&l| l as i32).collect();

    json!({
        "record_id": rec.record_id.to_hex(),
        "plane": plane_str,
        "sensitivity": sensitivity,
        "metadata_bits": rec.metadata_bits as i64,
        "metadata_present": rec.metadata_present as i32,
        "status": status_str,
        "valid_from_unix": valid_from,
        "valid_until_unix": valid_until,
        "recorded_at_unix": recorded_at,
        "redacted": rec.redacted,
        "writer_id": writer_id,
        "entry_id": entry_id,
        "scope": scope,
        "merge_key": merge_key,
        "supersedes_id": supersedes_id,
        "object_key": seg_object_key,
        "block_idx": 0,
        "overflow_sha256": rec.overflow_sha256,
        "title": title,
        "search_terms": search_terms,
        "labels": labels_i32,
    })
}

// ============================================================================
// Deterministic ACID In-Memory Transport (Exact Propodus Migration 136 Semantics)
// ============================================================================

#[derive(Default)]
struct InMemoryPgState {
    objects_by_key: BTreeMap<String, (String, String, Vec<u8>)>, // key -> (sha256, kind, bytes)
    objects_by_sha: BTreeMap<String, String>,
    refs: BTreeMap<String, (String, u64, String, u64)>, // ref -> (oid, gen, updated_by, ts)
    index: BTreeMap<String, JsonValue>,                 // record_id -> row
    edges: BTreeMap<(i64, i64, String), JsonValue>,
    clock: u64,
}

/// Thread-safe in-memory Propodus Migration 136 PostgreSQL simulator implementing
/// exact `propodus_memoria_write_v1` / `propodus_memoria_read_v1` semantics.
pub struct InMemorySupabaseMemoriaTransport {
    project_id: String,
    state: RwLock<InMemoryPgState>,
}

impl InMemorySupabaseMemoriaTransport {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            state: RwLock::new(InMemoryPgState::default()),
        }
    }

    pub fn object_count(&self) -> usize {
        self.state
            .read()
            .map(|s| s.objects_by_key.len())
            .unwrap_or(0)
    }

    pub fn ref_count(&self) -> usize {
        self.state.read().map(|s| s.refs.len()).unwrap_or(0)
    }

    pub fn index_count(&self) -> usize {
        self.state.read().map(|s| s.index.len()).unwrap_or(0)
    }
}

impl SupabaseMemoriaTransport for InMemorySupabaseMemoriaTransport {
    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn write_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError> {
        if payload.get("schema_version").and_then(|v| v.as_str())
            != Some(MEMORIA_SUPABASE_SCHEMA_VERSION)
        {
            return Err(DecapodError::ValidationError(
                "invalid memoria schema_version".into(),
            ));
        }
        let actor = payload
            .get("actor")
            .and_then(|v| v.as_str())
            .unwrap_or("system")
            .to_string();
        let ref_ops = payload
            .get("ref_ops")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let objects = payload
            .get("objects")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let index_rows = payload
            .get("index_rows")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let edges = payload
            .get("edges")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        // Decode & SHA-256 verify all objects before acquiring write lock.
        let mut decoded_objs = Vec::with_capacity(objects.len());
        for obj in &objects {
            let key = obj["object_key"]
                .as_str()
                .ok_or_else(|| DecapodError::ValidationError("missing object_key".into()))?
                .to_string();
            let declared_sha = obj["content_sha256"]
                .as_str()
                .ok_or_else(|| DecapodError::ValidationError("missing content_sha256".into()))?
                .to_string();
            let kind = obj["object_kind"].as_str().unwrap_or("raw").to_string();
            let b64 = obj["data_b64"]
                .as_str()
                .ok_or_else(|| DecapodError::ValidationError("missing data_b64".into()))?;
            let bytes = base64_decode(b64)?;
            let actual = sha256_hex(&bytes);
            if actual != declared_sha {
                return Err(DecapodError::ValidationError(format!(
                    "MEMORIA_OBJECT_CORRUPT: sha256 mismatch for {key}"
                )));
            }
            decoded_objs.push((key, actual, kind, bytes));
        }

        let mut st = self
            .state
            .write()
            .map_err(|_| DecapodError::ValidationError("memory store poisoned".into()))?;

        // Phase 1: Check all ref CAS preconditions atomically.
        for op in &ref_ops {
            let op_kind = op["op"].as_str().unwrap_or("");
            let rname = op["ref_name"].as_str().unwrap_or("");
            let exp_oid = op.get("expected_oid").and_then(|v| v.as_str());
            let cur_oid = st.refs.get(rname).map(|r| r.0.as_str());
            if op_kind == "update" {
                if cur_oid != exp_oid {
                    return Ok(json!({
                        "ok": false,
                        "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
                        "cas_conflict": true,
                        "detail": format!("ref {rname} expected {exp_oid:?}, found {cur_oid:?}"),
                    }));
                }
            } else if op_kind == "delete" {
                if exp_oid.is_none() || cur_oid != exp_oid {
                    return Ok(json!({
                        "ok": false,
                        "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
                        "cas_conflict": true,
                        "detail": format!("delete ref {rname} expected {exp_oid:?}, found {cur_oid:?}"),
                    }));
                }
            } else {
                return Err(DecapodError::ValidationError("invalid ref op".into()));
            }
        }

        // Phase 2: Commit objects, refs, index rows, edges.
        st.clock += 1;
        let now_ts = st.clock;
        let mut bytes_written = 0u64;
        for (key, sha, kind, bytes) in decoded_objs {
            bytes_written += bytes.len() as u64;
            st.objects_by_sha.insert(sha.clone(), key.clone());
            st.objects_by_key.insert(key, (sha, kind, bytes));
        }
        let mut out_refs = Vec::new();
        for op in &ref_ops {
            let op_kind = op["op"].as_str().unwrap_or("");
            let rname = op["ref_name"].as_str().unwrap_or("").to_string();
            if op_kind == "update" {
                let new_oid = op["new_oid"].as_str().unwrap_or("").to_string();
                let next_gen = st.refs.get(&rname).map(|r| r.1 + 1).unwrap_or(1);
                st.refs.insert(
                    rname.clone(),
                    (new_oid.clone(), next_gen, actor.clone(), now_ts),
                );
                out_refs.push(json!({
                    "ref_name": rname,
                    "target_oid": new_oid,
                    "generation": next_gen,
                    "updated_by": actor,
                    "updated_at_unix": now_ts,
                }));
            } else {
                st.refs.remove(&rname);
            }
        }
        for row in index_rows {
            if let Some(rid) = row.get("record_id").and_then(|v| v.as_str()) {
                let prev_redacted = st
                    .index
                    .get(rid)
                    .and_then(|p| p.get("redacted"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let next_redacted = row
                    .get("redacted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if prev_redacted && !next_redacted {
                    continue;
                }
                st.index.insert(rid.to_string(), row);
            }
        }
        for edge in edges {
            if let (Some(src), Some(dst), Some(kind)) = (
                edge.get("src").and_then(|v| v.as_i64()),
                edge.get("dst").and_then(|v| v.as_i64()),
                edge.get("kind").and_then(|v| v.as_str()),
            ) {
                st.edges.insert((src, dst, kind.to_string()), edge);
            }
        }

        Ok(json!({
            "ok": true,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "objects_written": objects.len(),
            "bytes_written": bytes_written,
            "refs": out_refs,
        }))
    }

    fn read_rpc(&self, payload: &JsonValue) -> Result<JsonValue, DecapodError> {
        let st = self
            .state
            .read()
            .map_err(|_| DecapodError::ValidationError("memory store poisoned".into()))?;

        let mut needed_keys: BTreeSet<String> = BTreeSet::new();
        if let Some(arr) = payload.get("object_keys").and_then(|v| v.as_array()) {
            for k in arr.iter().filter_map(|v| v.as_str()) {
                needed_keys.insert(k.to_string());
            }
        }
        if let Some(arr) = payload.get("object_sha256s").and_then(|v| v.as_array()) {
            for sha in arr.iter().filter_map(|v| v.as_str()) {
                if let Some(k) = st.objects_by_sha.get(sha) {
                    needed_keys.insert(k.clone());
                }
            }
        }

        let mut refs_map: BTreeMap<String, JsonValue> = BTreeMap::new();
        if let Some(arr) = payload.get("ref_names").and_then(|v| v.as_array()) {
            for r in arr.iter().filter_map(|v| v.as_str()) {
                if let Some((oid, ref_gen, by, ts)) = st.refs.get(r) {
                    refs_map.insert(
                        r.to_string(),
                        json!({
                            "ref_name": r,
                            "target_oid": oid,
                            "generation": ref_gen,
                            "updated_by": by,
                            "updated_at_unix": ts,
                        }),
                    );
                }
            }
        }
        if let Some(arr) = payload.get("ref_prefixes").and_then(|v| v.as_array()) {
            for pfx in arr.iter().filter_map(|v| v.as_str()) {
                for (r, (oid, ref_gen, by, ts)) in &st.refs {
                    if r.starts_with(pfx) {
                        refs_map.insert(
                            r.clone(),
                            json!({
                                "ref_name": r,
                                "target_oid": oid,
                                "generation": ref_gen,
                                "updated_by": by,
                                "updated_at_unix": ts,
                            }),
                        );
                    }
                }
            }
        }

        let mut records_out = Vec::new();
        if let Some(rq) = payload.get("record_query").and_then(|v| v.as_object()) {
            let req_plane = rq.get("required_plane").and_then(|v| v.as_str());
            let max_sens = rq.get("max_sensitivity").and_then(|v| v.as_u64());
            let entry_id = rq.get("entry_id").and_then(|v| v.as_str());
            let scope = rq.get("scope").and_then(|v| v.as_str());
            let inc_redacted = rq
                .get("include_redacted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let inc_objs = rq
                .get("include_objects")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let terms: Vec<String> = rq
                .get("terms")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            let id_set: HashSet<String> = rq
                .get("record_ids")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            for row in st.index.values() {
                if !id_set.is_empty()
                    && !row
                        .get("record_id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| id_set.contains(id))
                {
                    continue;
                }
                if req_plane.is_some_and(|p| row.get("plane").and_then(|v| v.as_str()) != Some(p)) {
                    continue;
                }
                if let Some(ms) = max_sens {
                    let s = row.get("sensitivity").and_then(|v| v.as_u64());
                    if s.is_none_or(|v| v > ms) {
                        continue;
                    }
                }
                if entry_id.is_some_and(|e| row.get("entry_id").and_then(|v| v.as_str()) != Some(e))
                {
                    continue;
                }
                if scope.is_some_and(|s| row.get("scope").and_then(|v| v.as_str()) != Some(s)) {
                    continue;
                }
                if !inc_redacted
                    && row
                        .get("redacted")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                {
                    continue;
                }
                if !terms.is_empty() {
                    let row_terms: HashSet<String> = row
                        .get("search_terms")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !terms.iter().all(|t| row_terms.contains(t)) {
                        continue;
                    }
                }
                if inc_objs && let Some(k) = row.get("object_key").and_then(|v| v.as_str()) {
                    needed_keys.insert(k.to_string());
                }
                records_out.push(row.clone());
            }
        }

        let mut objs_out = Vec::new();
        for k in needed_keys {
            if let Some((sha, kind, bytes)) = st.objects_by_key.get(&k) {
                objs_out.push(json!({
                    "object_key": k,
                    "content_sha256": sha,
                    "object_kind": kind,
                    "byte_len": bytes.len(),
                    "data_b64": base64_encode(bytes),
                }));
            }
        }

        Ok(json!({
            "ok": true,
            "schema_version": MEMORIA_SUPABASE_SCHEMA_VERSION,
            "objects": objs_out,
            "refs": refs_map.into_values().collect::<Vec<_>>(),
            "records": records_out,
            "edges": [],
        }))
    }
}
