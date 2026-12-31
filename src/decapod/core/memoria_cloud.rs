//! Unified Memoria Cloud storage driver for `[repo].backend = "darkmatter"` (and alias `"cloud"`).
//!
//! Routes 100% of hosted Darkmatter/Cloud operational state & knowledge strictly through
//! `memoria-core` (`CloudObjectStoreBackend<T: CloudRpcTransport>` + `DactylCloudTransport`
//! -> `dactyl-db::CloudConnector::{memoria_commit, memoria_read, memoria_reconcile_commit}`
//! -> Propodus Migration 136/137 `propodus_memoria_write_v1` / `propodus_memoria_read_v1`).
//!
//! Architectural invariants (`DecapodLabs/decapod#2725` Part 2):
//! - Inverted crate graph: `decapod -> memoria-core -> dactyl-db -> propodus`.
//! - Zero Git subprocesses, zero `<repo>.decapod` sibling Git repository, zero `.decapod/memoria/`
//!   tracking gates, and zero `.decapod/data/decapod.db` SQLite fallback.
//! - Fail-closed on unconfigured/missing cloud origins, credential-bearing URIs (`user:pass@host`),
//!   unauthenticated cloud sessions (`CLOUD_PRINCIPAL_UNVERIFIED` / `CloudAuthStatus`), tampered
//!   SHA-256 object digests, and broken hash-chained ledgers.
//! - Preserves emitted canonical `"darkmatter"` while accepting `"cloud"` alias.

#![forbid(unsafe_code)]

use crate::core::error::{CloudAuthDiagnostic, CloudAuthStatus, DecapodError};
use crate::core::state_backend::LeaseAuthority;
#[cfg(feature = "supabase-cloud")]
use memoria_core::dactyl_transport::DactylCloudTransport;
use memoria_core::{
    codec::sha256_hex,
    git_object_store::{
        GitCommitDraft, GitFileEdit, GitHashAlgo, git_object_key, list_git_files, read_git_file,
        read_remote_git_head, stage_git_commit, validate_git_oid,
    },
    git_transport::RefCasOp,
    scale_store::{GlacierV2Record, normalize_words},
    storage_backend::{
        ArchiveFormat, ArchiveRecord, AtomicCommitRequest, BinaryObjectRecord,
        CloudObjectStoreBackend, CloudRpcTransport, InMemoryBackend, LedgerAppendRequest,
        LedgerEntry, LedgerPage, LedgerReadQuery, MemoriaBackendKind, MemoriaStorageBackend,
        ReadLookupRequest, ReadLookupResponse, RecordIndexHints, RecordLookupQuery,
        RecordLookupRow, RefState, StorageRefCasOp, StoredObjectKind,
    },
};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub use memoria_core::codec::{base64_decode, base64_encode};
pub use memoria_core::storage_backend::{
    MAX_NATIVE_OBJECT_BYTES, MEMORIA_NATIVE_SCHEMA_VERSION, MEMORIA_OBJECT_STORE_SCHEMA_VERSION,
    MEMORIA_READ_RPC as PROPODUS_MEMORIA_READ_RPC, MEMORIA_WRITE_RPC as PROPODUS_MEMORIA_WRITE_RPC,
};

// ============================================================================
// Fail-Closed Origin URI & Credential Boundary Guards
// ============================================================================

/// Validate that a configured cloud origin URI is well-formed (`http://` or `https://`),
/// non-empty, contains no whitespace, and NEVER embeds inline userinfo credentials
/// (`https://user:pass@host` or `http://token@host`).
pub fn validate_cloud_origin_uri(origin: &str) -> Result<String, DecapodError> {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return Err(DecapodError::CloudAuth(CloudAuthDiagnostic::new(
            CloudAuthStatus::AuthRequired,
            "CLOUD_ORIGIN_MISSING: [repo].backend = \"darkmatter\" requires a configured cloud origin URI.",
            "Configure a verified cloud origin or run `decapod init --backend darkmatter`.",
        )));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(DecapodError::ValidationError(
            "CLOUD_ORIGIN_INVALID: cloud origin URI must not contain whitespace".into(),
        ));
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "CLOUD_ORIGIN_INVALID: cloud origin URI must start with https:// or http://".into(),
            )
        })?;
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() {
        return Err(DecapodError::ValidationError(
            "CLOUD_ORIGIN_INVALID: cloud origin URI is missing a host authority".into(),
        ));
    }
    if authority.contains('@') {
        return Err(DecapodError::ValidationError(
            "CLOUD_ORIGIN_CREDENTIALS_FORBIDDEN: cloud origin URI must not embed userinfo or credentials; authenticate via Darkmatter session custody instead"
                .into(),
        ));
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// Resolve Darkmatter repository identity without imposing a hard GitHub remote gate
/// when a project operates purely over Memoria Cloud (falls back to `.decapod/config.toml`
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
// Live `memoria-core` (`DactylCloudTransport`) Integration
// ============================================================================

/// Live `CloudRpcTransport` adapter wrapping `memoria_core::dactyl_transport::DactylCloudTransport`
/// with Decapod session-revocation custody hooks (`RestartRequired` on 401/PGRST301) and
/// zero raw server error leakage.
#[cfg(feature = "supabase-cloud")]
pub struct DecapodCloudRpcTransport {
    inner: DactylCloudTransport,
    project_root: Option<PathBuf>,
    origin: String,
    identity_canonical: String,
    project_id: String,
    bearer: String,
    last_error: Arc<Mutex<Option<DecapodError>>>,
}

#[cfg(feature = "supabase-cloud")]
impl DecapodCloudRpcTransport {
    /// Open an authenticated live `DactylCloudTransport` via Decapod's Darkmatter session
    /// custody (`cloud_client::connect_control`), enforcing origin validation, DPoP request-proof
    /// signing, and fail-closed `CLOUD_PRINCIPAL_UNVERIFIED` / `LoginRequired` errors.
    pub fn from_project(project_root: &Path) -> Result<(Self, String), DecapodError> {
        // Fail closed on credential-bearing origin override before any network I/O.
        for env_key in ["DECAPOD_CLOUD_ORIGIN", "MEMORIA_CLOUD_ORIGIN"] {
            if let Ok(raw) = std::env::var(env_key)
                && !raw.trim().is_empty()
            {
                let _ = validate_cloud_origin_uri(&raw)?;
            }
        }
        let identity = resolve_darkmatter_identity(project_root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(project_root, &identity)?;
        let origin = validate_cloud_origin_uri(connector.origin())?;
        let project_id = routed.canonical_name.clone();
        let inner = DactylCloudTransport::new(connector, &project_id)
            .map_err(DecapodError::ValidationError)?
            .with_bearer_token(bearer.clone())
            .with_budget(crate::core::cloud_client::cloud_read_retry_budget());
        Ok((
            Self {
                inner,
                project_root: Some(project_root.to_path_buf()),
                origin,
                identity_canonical: identity.canonical_name,
                project_id: project_id.clone(),
                bearer,
                last_error: Arc::new(Mutex::new(None)),
            },
            project_id,
        ))
    }

    /// Construct a live `DactylCloudTransport` targeting an explicit origin, publishable key,
    /// bearer token, and repository scope (for staging, custom gateways, and loopback HTTP
    /// end-to-end qualification tests).
    pub fn from_origin_and_key(
        origin: &str,
        publishable_key: &str,
        repository_scope: impl Into<String>,
        bearer_token: impl Into<String>,
        use_device_gateway: bool,
        proof_signer: Option<Arc<dyn memoria_core::data_handler::RequestProofSigner>>,
    ) -> Result<Self, DecapodError> {
        let clean_origin = validate_cloud_origin_uri(origin)?;
        let scope = repository_scope.into();
        let bearer = bearer_token.into();
        if bearer.trim().is_empty() {
            return Err(DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::AuthRequired,
                "CLOUD_PRINCIPAL_UNVERIFIED: bearer token is required for Memoria cloud operations.",
                "Authenticate with `decapod init --backend darkmatter` before retrying.",
            )));
        }
        let mut rpc_cfg =
            memoria_core::data_handler::SupabaseRpcConfig::v1(&clean_origin, publishable_key);
        if proof_signer.is_some() {
            rpc_cfg = rpc_cfg.with_strict_request_proof();
        }
        if use_device_gateway {
            rpc_cfg = rpc_cfg.with_device_gateway();
        }
        let mut connector = memoria_core::data_handler::CloudConnector::with_config(rpc_cfg)
            .map_err(|e| {
                DecapodError::ValidationError(format!("CLOUD_TRANSPORT_UNAVAILABLE: {e}"))
            })?;
        if let Some(signer) = proof_signer {
            connector = connector.with_proof_signer(signer);
        }
        let inner = DactylCloudTransport::new(connector, &scope)
            .map_err(DecapodError::ValidationError)?
            .with_bearer_token(bearer.clone());
        Ok(Self {
            inner,
            project_root: None,
            origin: clean_origin,
            identity_canonical: scope.clone(),
            project_id: scope,
            bearer,
            last_error: Arc::new(Mutex::new(None)),
        })
    }

    pub fn error_slot(&self) -> Arc<Mutex<Option<DecapodError>>> {
        Arc::clone(&self.last_error)
    }

    pub fn dactyl_transport(&self) -> &DactylCloudTransport {
        &self.inner
    }

    fn record_transport_error(&self, raw_err: &str) {
        let lower = raw_err.to_ascii_lowercase();
        let is_auth_rejection = raw_err.starts_with("CLOUD_AUTH_REQUIRED")
            && (lower.contains("authentication")
                || lower.contains("pgrst301")
                || lower.contains("invalid_token")
                || lower.contains("unauthorized")
                || lower.contains("device_proof_required")
                || lower.contains("authentication_required"));
        let is_authz_denial = raw_err.starts_with("CLOUD_AUTH_REQUIRED") && !is_auth_rejection;

        let mapped = if is_auth_rejection {
            if let Some(ref root) = self.project_root {
                let _ = crate::core::cloud_client::record_rejected_credential_for_identity(
                    root,
                    &self.origin,
                    &self.identity_canonical,
                    &self.project_id,
                    &self.bearer,
                );
            }
            DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::Unauthorized,
                "CLOUD_PRINCIPAL_UNVERIFIED: Cloud session was revoked or rejected by the service.",
                "Run `decapod init --backend darkmatter --restart` to re-authenticate.",
            ))
        } else if is_authz_denial {
            DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::RepositoryDenied,
                "Cloud repository access was denied by the service.",
                "Verify repository enrollment and member authorization for this project.",
            ))
        } else if raw_err.starts_with("CLOUD_TRANSPORT_UNAVAILABLE") {
            DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::ProviderUnavailable,
                "Cloud Memoria service is temporarily unavailable.",
                "Retry once connectivity to the configured cloud origin is restored.",
            ))
        } else {
            return;
        };

        if let Ok(mut slot) = self.last_error.lock() {
            *slot = Some(mapped);
        }
    }
}

#[cfg(feature = "supabase-cloud")]
impl CloudRpcTransport for DecapodCloudRpcTransport {
    fn call_memoria_write(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = None;
        }
        self.inner.call_memoria_write(payload).inspect_err(|err| {
            self.record_transport_error(err);
        })
    }

    fn call_memoria_read(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = None;
        }
        self.inner.call_memoria_read(payload).inspect_err(|err| {
            self.record_transport_error(err);
        })
    }
}

// ============================================================================
// Process-Local Test Backend Registry (Offline Deterministic Conformance)
// ============================================================================

#[derive(Clone)]
struct RegisteredBackend {
    project_id: String,
    backend: Arc<dyn MemoriaStorageBackend>,
}

fn test_backend_registry() -> &'static RwLock<BTreeMap<PathBuf, RegisteredBackend>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<PathBuf, RegisteredBackend>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// Register a `memoria_core::storage_backend::MemoriaStorageBackend` (such as
/// `CloudObjectStoreBackend<T>` or `InMemoryBackend`) for `project_root` in offline
/// conformance tests without touching live production endpoints.
pub fn register_backend_for_project(
    project_root: &Path,
    project_id: impl Into<String>,
    backend: Arc<dyn MemoriaStorageBackend>,
) {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(mut guard) = test_backend_registry().write() {
        guard.insert(
            key,
            RegisteredBackend {
                project_id: project_id.into(),
                backend,
            },
        );
    }
}

/// Convenience helper registering an offline `CloudObjectStoreBackend` backed by
/// `memoria_core::storage_backend::InMemoryBackend`'s canonical `memoria.object-store.v1`
/// wire handlers (`handle_wire_write` / `handle_wire_read`).
pub fn register_in_memory_cloud_for_project(
    project_root: &Path,
    project_id: impl Into<String>,
) -> Arc<InMemoryCloudWireTransport> {
    let project_id = project_id.into();
    let transport = Arc::new(InMemoryCloudWireTransport::new(project_id.clone()));
    let backend: Arc<dyn MemoriaStorageBackend> = Arc::new(CloudObjectStoreBackend::new(
        ArcCloudRpcTransport(Arc::clone(&transport)),
    ));
    register_backend_for_project(project_root, project_id, backend);
    transport
}

pub fn unregister_backend_for_project(project_root: &Path) {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(mut guard) = test_backend_registry().write() {
        guard.remove(&key);
    }
}

fn lookup_registered_backend(project_root: &Path) -> Option<RegisteredBackend> {
    let key = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    test_backend_registry()
        .read()
        .ok()
        .and_then(|g| g.get(&key).cloned())
}

/// Adapter letting `Arc<T>` implement `CloudRpcTransport` cleanly.
pub struct ArcCloudRpcTransport<T: CloudRpcTransport>(pub Arc<T>);

impl<T: CloudRpcTransport> CloudRpcTransport for ArcCloudRpcTransport<T> {
    fn call_memoria_write(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        self.0.call_memoria_write(payload)
    }

    fn call_memoria_read(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        self.0.call_memoria_read(payload)
    }
}

/// Deterministic offline `CloudRpcTransport` driven directly by `memoria-core`'s canonical
/// `InMemoryBackend::handle_wire_write` and `handle_wire_read` (`memoria.object-store.v1`),
/// with scoped repository-isolation enforcement and call counters for qualification tests.
pub struct InMemoryCloudWireTransport {
    project_id: String,
    inner: InMemoryBackend,
    write_calls: std::sync::atomic::AtomicUsize,
    read_calls: std::sync::atomic::AtomicUsize,
}

impl InMemoryCloudWireTransport {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            inner: InMemoryBackend::new(),
            write_calls: std::sync::atomic::AtomicUsize::new(0),
            read_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn inner_backend(&self) -> &InMemoryBackend {
        &self.inner
    }

    pub fn write_call_count(&self) -> usize {
        self.write_calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn read_call_count(&self) -> usize {
        self.read_calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn object_count(&self) -> usize {
        self.inner
            .list_objects(memoria_core::storage_backend::ObjectListQuery {
                limit: 500,
                ..Default::default()
            })
            .map(|p| p.heads.len())
            .unwrap_or(0)
    }

    pub fn ref_count(&self) -> usize {
        self.inner.list_refs("refs/").map(|r| r.len()).unwrap_or(0)
    }
}

impl CloudRpcTransport for InMemoryCloudWireTransport {
    fn call_memoria_write(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        if let Some(scope) = payload
            .get("repository_scope")
            .or_else(|| payload.get("project_id"))
            .and_then(JsonValue::as_str)
            .filter(|s| !s.trim().is_empty())
            && scope != self.project_id
        {
            return Err(format!(
                "CLOUD_AUTH_REQUIRED (repository_scope_mismatch): scope '{scope}' cannot access '{}'",
                self.project_id
            ));
        }
        self.write_calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner.handle_wire_write(payload)
    }

    fn call_memoria_read(&self, payload: &JsonValue) -> Result<JsonValue, String> {
        if let Some(scope) = payload
            .get("repository_scope")
            .or_else(|| payload.get("project_id"))
            .and_then(JsonValue::as_str)
            .filter(|s| !s.trim().is_empty())
            && scope != self.project_id
        {
            return Err(format!(
                "CLOUD_AUTH_REQUIRED (repository_scope_mismatch): scope '{scope}' cannot access '{}'",
                self.project_id
            ));
        }
        self.read_calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner.handle_wire_read(payload)
    }
}

// ============================================================================
// Unified MemoriaCloudDriver (`Arc<dyn MemoriaStorageBackend>`)
// ============================================================================

#[derive(Debug, Clone)]
struct StagedCommit {
    objects: Vec<BinaryObjectRecord>,
    legacy_manifest: Option<BTreeMap<String, String>>,
    index_rows: Vec<RecordLookupRow>,
    message: String,
}

/// Unified Memoria Cloud storage driver plugged into `SidecarStateRepo`.
///
/// Maps every Decapod binary object, Git revision, Glacier v2 lookup row,
/// multi-ref CAS operation, hash-chained ledger, and sealed chunked archive strictly
/// onto `memoria_core::storage_backend::MemoriaStorageBackend`.
pub struct MemoriaCloudDriver {
    project_id: String,
    backend: Arc<dyn MemoriaStorageBackend>,
    actor: String,
    staged_commits: Mutex<BTreeMap<String, StagedCommit>>,
    manifest_cache: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
    last_transport_error: Option<Arc<Mutex<Option<DecapodError>>>>,
}

impl std::fmt::Debug for MemoriaCloudDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoriaCloudDriver")
            .field("project_id", &self.project_id)
            .field("backend_kind", &self.backend.backend_kind())
            .field("actor", &self.actor)
            .finish_non_exhaustive()
    }
}

impl MemoriaCloudDriver {
    pub fn new(
        project_id: impl Into<String>,
        backend: Arc<dyn MemoriaStorageBackend>,
        actor: impl Into<String>,
    ) -> Self {
        Self {
            project_id: project_id.into(),
            backend,
            actor: actor.into(),
            staged_commits: Mutex::new(BTreeMap::new()),
            manifest_cache: Mutex::new(BTreeMap::new()),
            last_transport_error: None,
        }
    }

    pub fn with_error_slot(mut self, slot: Arc<Mutex<Option<DecapodError>>>) -> Self {
        self.last_transport_error = Some(slot);
        self
    }

    /// Open a live `MemoriaCloudDriver` for `project_root` (checking the offline test
    /// registry first, otherwise connecting through `DecapodCloudRpcTransport` ->
    /// `DactylCloudTransport` -> `CloudObjectStoreBackend`).
    pub fn open_for_project(project_root: &Path) -> Result<Arc<Self>, DecapodError> {
        let actor = std::env::var("DECAPOD_AGENT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "decapod".to_string());
        if let Some(registered) = lookup_registered_backend(project_root) {
            return Ok(Arc::new(Self::new(
                registered.project_id,
                registered.backend,
                actor,
            )));
        }
        #[cfg(feature = "supabase-cloud")]
        {
            let (transport, project_id) = DecapodCloudRpcTransport::from_project(project_root)?;
            let err_slot = transport.error_slot();
            let backend: Arc<dyn MemoriaStorageBackend> =
                Arc::new(CloudObjectStoreBackend::new(transport));
            Ok(Arc::new(
                Self::new(project_id, backend, actor).with_error_slot(err_slot),
            ))
        }
        #[cfg(not(feature = "supabase-cloud"))]
        {
            let _ = project_root;
            Err(DecapodError::Config(
                "Memoria cloud backend requires building decapod with the `supabase-cloud` feature"
                    .to_string(),
            ))
        }
    }

    /// Open a live `MemoriaCloudDriver` targeting an explicit origin/key/bearer via
    /// `memoria-core`'s `CloudObjectStoreBackend<DecapodCloudRpcTransport>`.
    #[cfg(feature = "supabase-cloud")]
    pub fn open_from_origin_and_key(
        origin: &str,
        publishable_key: &str,
        repository_scope: impl Into<String>,
        bearer_token: impl Into<String>,
        use_device_gateway: bool,
        proof_signer: Option<Arc<dyn memoria_core::data_handler::RequestProofSigner>>,
        actor: impl Into<String>,
    ) -> Result<Arc<Self>, DecapodError> {
        let scope = repository_scope.into();
        let transport = DecapodCloudRpcTransport::from_origin_and_key(
            origin,
            publishable_key,
            scope.clone(),
            bearer_token,
            use_device_gateway,
            proof_signer,
        )?;
        let err_slot = transport.error_slot();
        let backend: Arc<dyn MemoriaStorageBackend> =
            Arc::new(CloudObjectStoreBackend::new(transport));
        Ok(Arc::new(
            Self::new(scope, backend, actor).with_error_slot(err_slot),
        ))
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn backend(&self) -> &Arc<dyn MemoriaStorageBackend> {
        &self.backend
    }

    pub fn backend_kind(&self) -> MemoriaBackendKind {
        self.backend.backend_kind()
    }

    pub fn requires_git_gates(&self) -> bool {
        self.backend.requires_git_gates()
    }

    fn map_backend_error(&self, err: String) -> DecapodError {
        if let Some(ref slot) = self.last_transport_error
            && let Ok(mut guard) = slot.lock()
            && let Some(typed) = guard.take()
        {
            return typed;
        }
        if let Some(rest) = err.strip_prefix("MEMORIA_CAS_CONFLICT:") {
            return DecapodError::ValidationError(format!("CAS_CONFLICT:{rest}"));
        }
        if err.starts_with("CLOUD_AUTH_REQUIRED") {
            return DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::Unauthorized,
                "CLOUD_PRINCIPAL_UNVERIFIED: Cloud authentication or authorization failed.",
                "Run `decapod init --backend darkmatter --restart` to re-authenticate.",
            ));
        }
        if err.starts_with("CLOUD_TRANSPORT_UNAVAILABLE") {
            return DecapodError::CloudAuth(CloudAuthDiagnostic::new(
                CloudAuthStatus::ProviderUnavailable,
                "Cloud Memoria service is temporarily unavailable.",
                "Retry once connectivity to the configured cloud origin is restored.",
            ));
        }
        DecapodError::ValidationError(err)
    }

    pub fn observe_ref(&self, ref_name: &str) -> Result<Option<RefState>, DecapodError> {
        self.backend
            .get_ref(ref_name)
            .map_err(|e| self.map_backend_error(e))
    }

    pub fn resolve_ref(&self, ref_name: &str) -> Result<Option<String>, DecapodError> {
        Ok(self.observe_ref(ref_name)?.map(|r| r.target_oid))
    }

    pub fn list_refs_with_oids(&self, prefix: &str) -> Result<Vec<(String, String)>, DecapodError> {
        let trimmed = prefix.trim_end_matches('/');
        let refs = self
            .backend
            .list_refs(trimmed)
            .map_err(|e| self.map_backend_error(e))?;
        let slash = format!("{trimmed}/");
        Ok(refs
            .into_iter()
            .filter(|r| r.ref_name == trimmed || r.ref_name.starts_with(&slash))
            .map(|r| (r.ref_name, r.target_oid))
            .collect())
    }

    fn fetch_object_bytes(&self, object_key: &str) -> Result<Option<Vec<u8>>, DecapodError> {
        let obj = self
            .backend
            .get_object(object_key)
            .map_err(|e| self.map_backend_error(e))?;
        Ok(obj.map(|o| o.bytes))
    }

    // Both formats can have a 40-character id. Prefer the immutable Git object
    // whenever it exists. A corrupt native object must never fall back to JSON.
    fn is_native_commit(&self, oid: &str) -> Result<bool, DecapodError> {
        let key = git_object_key(oid).map_err(DecapodError::ValidationError)?;
        Ok(self.fetch_object_bytes(&key)?.is_some())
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
            return Ok(staged.legacy_manifest.clone());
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
        if self.is_native_commit(commit_oid)? {
            return read_git_file(self.backend.as_ref(), commit_oid, clean)
                .map_err(|e| self.map_backend_error(e));
        }
        if let Some(staged) = self
            .staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(commit_oid)
            && let Some(obj_key) = staged.legacy_manifest.as_ref().and_then(|m| m.get(clean))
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
        let clean_sub = subdir.trim_matches('/');
        if self.is_native_commit(commit_oid)? {
            return list_git_files(self.backend.as_ref(), commit_oid, clean_sub)
                .map_err(|e| self.map_backend_error(e));
        }
        let Some(manifest) = self.load_commit_manifest(commit_oid)? else {
            return Ok(Vec::new());
        };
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

    fn classify_object_kind(rel_path: &str) -> StoredObjectKind {
        if rel_path.ends_with(".seg") {
            StoredObjectKind::GlacierV2Segment
        } else if rel_path.ends_with(".blob") {
            StoredObjectKind::OverflowBlob
        } else if rel_path.ends_with(".mba") {
            StoredObjectKind::GlacierV2ArchiveBlock
        } else if rel_path.ends_with(".led") {
            StoredObjectKind::GlacierV2Ledger
        } else if rel_path == "frontier/active.json" {
            StoredObjectKind::FrontierState
        } else if rel_path == "lease.json" {
            StoredObjectKind::LeaseState
        } else if rel_path == "resource.json" {
            StoredObjectKind::ResourceLock
        } else if rel_path.starts_with("policy/") {
            StoredObjectKind::PolicyGrants
        } else if rel_path == "presence.json" {
            StoredObjectKind::Presence
        } else if rel_path == "manifest.json" {
            StoredObjectKind::Manifest
        } else {
            StoredObjectKind::Raw
        }
    }

    pub fn stage_unattached_commit(
        &self,
        parent_oid: Option<&str>,
        files: &[(String, Vec<u8>)],
        index_rows: Vec<RecordLookupRow>,
        message: &str,
    ) -> Result<String, DecapodError> {
        self.stage_unattached_commit_with_deletions(parent_oid, files, &[], index_rows, message)
    }

    pub fn stage_unattached_commit_with_deletions(
        &self,
        parent_oid: Option<&str>,
        files: &[(String, Vec<u8>)],
        delete_paths: &[String],
        mut index_rows: Vec<RecordLookupRow>,
        message: &str,
    ) -> Result<String, DecapodError> {
        // Keep an existing synthetic lineage writable without inventing a Git
        // parent for it. Missing evidence is never permission to start over.
        if let Some(parent) = parent_oid
            && !self.is_native_commit(parent)?
        {
            let manifest = self
                .load_commit_manifest(parent)?
                .ok_or_else(|| DecapodError::ValidationError("MEMORIA_PARENT_NOT_FOUND".into()))?;
            return self.extend_legacy(parent, manifest, files, delete_paths, index_rows, message);
        }

        let backend = self.backend.as_ref();
        let hash = match parent_oid {
            Some(parent) => validate_git_oid(parent).map_err(DecapodError::ValidationError)?,
            None => read_remote_git_head(backend)
                .map_err(|e| self.map_backend_error(e))?
                .map_or(GitHashAlgo::Sha1, |head| head.git_hash),
        };
        // Archive compaction can request the same deletion multiple times or
        // replace a file in the same batch. Apply only effective removals.
        let writes: BTreeMap<_, _> = files
            .iter()
            .map(|(path, bytes)| (path.trim_start_matches('/'), bytes.as_slice()))
            .collect();
        let mut edits = Vec::with_capacity(files.len() + delete_paths.len());
        if let Some(parent) = parent_oid {
            for path in delete_paths
                .iter()
                .map(|p| p.trim_start_matches('/'))
                .collect::<BTreeSet<_>>()
            {
                if !writes.contains_key(path)
                    && read_git_file(backend, parent, path)
                        .map_err(|e| self.map_backend_error(e))?
                        .is_some()
                {
                    edits.push(GitFileEdit::Delete { path });
                }
            }
        }
        for (&path, &bytes) in &writes {
            edits.push(GitFileEdit::Put {
                path,
                bytes,
                executable: false,
            });
        }

        // Indexed reads expect unframed segment bytes. Keep only these lookup
        // objects alongside Git and publish them atomically with their rows.
        let mut objects = BTreeMap::new();
        for row in &mut index_rows {
            let path = row.object_key.trim_start_matches('/');
            let bytes = writes.get(path).ok_or_else(|| {
                DecapodError::ValidationError("MEMORIA_INDEX_SOURCE_MISSING".into())
            })?;
            let sha = sha256_hex(bytes);
            let key = format!("objects/{}/{sha}.bin", &sha[..2]);
            let object = BinaryObjectRecord::new(
                key.clone(),
                Self::classify_object_kind(path),
                bytes.to_vec(),
            )
            .map_err(DecapodError::ValidationError)?;
            objects.insert(key.clone(), object);
            row.object_key = key;
        }
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?
            .as_secs();
        // Actor attribution remains on the storage request. Never interpolate
        // untrusted client labels or identities into a Git header.
        let ident = format!("Decapod <state@decapod.invalid> {seconds} +0000");
        let draft = GitCommitDraft {
            hash,
            parents: parent_oid.as_slice(),
            author: &ident,
            committer: &ident,
            edits: &edits,
            message,
        };
        let oid = stage_git_commit(backend, &draft, &self.actor)
            .map_err(|e| self.map_backend_error(e))?;
        self.staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                oid.clone(),
                StagedCommit {
                    objects: objects.into_values().collect(),
                    legacy_manifest: None,
                    index_rows,
                    message: message.to_owned(),
                },
            );
        Ok(oid)
    }

    fn extend_legacy(
        &self,
        parent_oid: &str,
        mut manifest: BTreeMap<String, String>,
        files: &[(String, Vec<u8>)],
        delete_paths: &[String],
        mut index_rows: Vec<RecordLookupRow>,
        message: &str,
    ) -> Result<String, DecapodError> {
        for del in delete_paths {
            manifest.remove(del.trim_start_matches('/'));
        }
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
            let record = BinaryObjectRecord::new(obj_key.clone(), kind, bytes.clone())
                .map_err(DecapodError::ValidationError)?;
            objects.push(record);
            manifest.insert(clean, obj_key);
        }
        // Remap lookup row `object_key` from logical relative path to the exact stored
        // content-addressed object key so 1-RTT `include_objects: true` resolves directly.
        for row in &mut index_rows {
            let clean = row.object_key.trim_start_matches('/');
            if let Some(mapped) = manifest.get(clean) {
                row.object_key = mapped.clone();
            }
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
        let manifest_obj =
            BinaryObjectRecord::new(manifest_key, StoredObjectKind::Manifest, manifest_bytes)
                .map_err(DecapodError::ValidationError)?
                .with_content_type("application/json");
        objects.push(manifest_obj);

        self.staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                commit_oid.clone(),
                StagedCommit {
                    objects,
                    legacy_manifest: Some(manifest),
                    index_rows,
                    message: message.to_string(),
                },
            );
        Ok(commit_oid)
    }

    pub fn execute_multi_ref_cas(&self, ops: &[RefCasOp]) -> Result<LeaseAuthority, DecapodError> {
        self.publish(ops, None)
    }

    /// Bind each update or deletion of an existing ref to its original read.
    /// Missing and mismatched observations fail before any ref is changed.
    pub fn execute_multi_ref_cas_at(
        &self,
        ops: &[RefCasOp],
        observed: &[RefState],
    ) -> Result<LeaseAuthority, DecapodError> {
        self.publish(ops, Some(observed))
    }

    fn publish(
        &self,
        ops: &[RefCasOp],
        observed: Option<&[RefState]>,
    ) -> Result<LeaseAuthority, DecapodError> {
        let generation = |name: &str, old: Option<&str>| -> Result<Option<u64>, DecapodError> {
            let Some(observed) = observed else {
                return Ok(None);
            };
            let mut matches = observed.iter().filter(|s| s.ref_name == name);
            let state = matches.next();
            if matches.next().is_some() || state.map(|s| s.target_oid.as_str()) != old {
                return Err(DecapodError::ValidationError(
                    "CAS_CONFLICT: missing or inconsistent observation".into(),
                ));
            }
            Ok(state.map(|s| s.generation))
        };
        let mut objects_by_key: BTreeMap<String, BinaryObjectRecord> = BTreeMap::new();
        let mut index_rows: Vec<RecordLookupRow> = Vec::new();
        let mut ref_ops: Vec<StorageRefCasOp> = Vec::with_capacity(ops.len());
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
                        ref_ops.push(StorageRefCasOp::Update {
                            ref_name: ref_name.clone(),
                            new_oid: new_oid.clone(),
                            expected_oid: expected_old_oid.clone(),
                            expected_generation: generation(ref_name, expected_old_oid.as_deref())?,
                        });
                    }
                    RefCasOp::Delete {
                        ref_name,
                        expected_old_oid,
                    } => {
                        ref_ops.push(StorageRefCasOp::Delete {
                            ref_name: ref_name.clone(),
                            expected_oid: expected_old_oid.clone(),
                            expected_generation: generation(ref_name, Some(expected_old_oid))?,
                        });
                    }
                }
            }
        }

        let commit_req = AtomicCommitRequest {
            objects: objects_by_key.into_values().collect(),
            ref_ops,
            ledger_appends: Vec::new(),
            archive_seals: Vec::new(),
            index_rows,
            edges: Vec::new(),
            idempotency_key: None,
            actor: self.actor.clone(),
            repository_scope: Some(self.project_id.clone()),
            message: messages.join("; "),
        };

        self.backend
            .commit_atomic(&commit_req)
            .map_err(|e| self.map_backend_error(e))?
            .verify_ref_updates(&commit_req.ref_ops)
            .map_err(DecapodError::ValidationError)?;

        let mut staged = self
            .staged_commits
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut cache = self
            .manifest_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for oid in committed_oids {
            if let Some(sc) = staged.remove(&oid)
                && let Some(legacy) = sc.legacy_manifest
            {
                cache.insert(oid, legacy);
            }
        }

        Ok(LeaseAuthority::RemoteCasAuthoritative)
    }

    /// Ensure a bootstrap ref exists without ever replacing a concurrent
    /// initializer's work. A readable peer state satisfies open, but cannot
    /// establish a receipt for this caller's attempted publication.
    pub(crate) fn initialize_file(
        &self,
        ref_name: &str,
        path: &str,
        bytes: Vec<u8>,
        message: &str,
        accepts: impl Fn(&[u8]) -> bool,
    ) -> Result<(), DecapodError> {
        let initial = self
            .stage_unattached_commit(None, &[(path.to_string(), bytes)], Vec::new(), message)
            .and_then(|new_oid| {
                self.execute_multi_ref_cas_at(
                    &[RefCasOp::Update {
                        ref_name: ref_name.to_owned(),
                        new_oid,
                        expected_old_oid: None,
                    }],
                    &[],
                )
            });
        let error = match initial {
            Ok(_) => return Ok(()),
            Err(DecapodError::ValidationError(msg))
                if msg.starts_with("CAS_CONFLICT:")
                    || msg.starts_with(
                        "MEMORIA_CLOUD_OUTCOME_UNKNOWN (invalid_memoria_response):",
                    ) =>
            {
                DecapodError::ValidationError(msg)
            }
            Err(other) => return Err(other),
        };
        // A concurrent creator may still be staging identical immutable
        // objects. Only repeat reads, never the ambiguous write.
        for delay_ms in [0, 10, 40, 150] {
            if delay_ms != 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            if let Some(observed) = self.observe_ref(ref_name)? {
                if let Some(data) = self.read_commit_blob(&observed.target_oid, path)?
                    && accepts(&data)
                    && self.observe_ref(ref_name)?.as_ref() == Some(&observed)
                {
                    return Ok(());
                }
                break;
            }
        }
        Err(error)
    }

    /// Atomically commit `files` + optional `RecordLookupRow`s onto `ref_name`
    /// with bounded CAS retry.
    pub fn commit_files_to_ref(
        &self,
        ref_name: &str,
        files: &[(String, Vec<u8>)],
        index_rows: Vec<RecordLookupRow>,
        message: &str,
    ) -> Result<String, DecapodError> {
        for attempt in 0..8 {
            let observed = self.observe_ref(ref_name)?;
            let base = observed.as_ref().map(|r| r.target_oid.clone());
            let new_oid =
                self.stage_unattached_commit(base.as_deref(), files, index_rows.clone(), message)?;
            let op = RefCasOp::Update {
                ref_name: ref_name.to_string(),
                new_oid: new_oid.clone(),
                expected_old_oid: base,
            };
            match self.execute_multi_ref_cas_at(&[op], observed.as_slice()) {
                Ok(_) => return Ok(new_oid),
                Err(DecapodError::ValidationError(msg))
                    if msg.starts_with("CAS_CONFLICT:") && attempt + 1 < 8 =>
                {
                    self.staged_commits
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(&new_oid);
                    if self.resolve_ref(ref_name)? == observed.map(|r| r.target_oid) {
                        return Err(DecapodError::ValidationError(msg));
                    }
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(DecapodError::ValidationError(format!(
            "CAS_CONFLICT: exceeded retries committing to {ref_name}"
        )))
    }

    /// Execute a 1-RTT indexed record lookup through `memoria-core` (`RecordLookupQuery`),
    /// enforcing `DatagramPlane` separation (`AdvisoryMemory` vs `ControlPlane`) and
    /// fail-closed SHA-256 verification on returned binary segments.
    pub fn query_indexed_records(
        &self,
        mut record_query: RecordLookupQuery,
    ) -> Result<ReadLookupResponse, DecapodError> {
        if record_query.limit == 0 {
            record_query.limit = 64;
        }
        self.backend
            .read_batch(&ReadLookupRequest {
                record_query: Some(record_query),
                ..Default::default()
            })
            .map_err(|e| self.map_backend_error(e))
    }

    /// Append a hash-chained entry to a Memoria cloud ledger (`memoria_ledgers`).
    pub fn append_ledger(&self, append: LedgerAppendRequest) -> Result<LedgerEntry, DecapodError> {
        self.backend
            .append_ledger(append, &self.actor)
            .map_err(|e| self.map_backend_error(e))
    }

    /// Stream and cryptographically verify a page of a hash-chained Memoria cloud ledger.
    pub fn stream_ledger(&self, query: LedgerReadQuery) -> Result<LedgerPage, DecapodError> {
        self.backend
            .stream_ledger(query)
            .map_err(|e| self.map_backend_error(e))
    }

    /// Seal an arbitrarily large immutable archive payload through `memoria-core`, automatically
    /// enforcing the 1 MiB cloud archive batch cap (`DecapodLabs/memoria#257`).
    #[allow(clippy::too_many_arguments)]
    pub fn seal_chunked_archive(
        &self,
        archive_id: &str,
        format: ArchiveFormat,
        payload: &[u8],
        chunk_size: usize,
        record_count: u64,
        min_record_id: Option<String>,
        max_record_id: Option<String>,
        metadata: JsonValue,
    ) -> Result<ArchiveRecord, DecapodError> {
        self.backend
            .seal_chunked_archive_with_chunk_size(
                archive_id,
                format,
                payload,
                chunk_size,
                record_count,
                min_record_id,
                max_record_id,
                metadata,
                &self.actor,
            )
            .map_err(|e| self.map_backend_error(e))
    }

    /// Fetch, SHA-256-verify every chunk, and reassemble a sealed archive from Memoria Cloud.
    pub fn read_reassembled_archive(
        &self,
        archive_id: &str,
    ) -> Result<(ArchiveRecord, Vec<u8>), DecapodError> {
        self.backend
            .read_reassembled_archive(archive_id)
            .map_err(|e| self.map_backend_error(e))
    }
}

/// Build a canonical `memoria_core::storage_backend::RecordLookupRow` from a `GlacierV2Record`
/// so Propodus / Memoria Cloud supports 1-RTT lookups by `RecordId`, `DatagramPlane`,
/// `Sensitivity`, `scope`, `entry_id`, `writer_id`, and normalized terms.
#[allow(clippy::too_many_arguments)]
pub fn build_glacier_lookup_row(
    rec: &GlacierV2Record,
    writer_id: &str,
    seg_object_key: &str,
    entry_id: Option<&str>,
    scope: Option<&str>,
    merge_key: Option<&str>,
    supersedes_id: Option<&str>,
    title: &str,
    extra_text: &str,
) -> Result<RecordLookupRow, DecapodError> {
    let extra_terms: Vec<String> = normalize_words(extra_text)
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let hints = RecordIndexHints {
        entry_id: entry_id.map(str::to_string),
        scope: scope.map(str::to_string),
        merge_key: merge_key.map(str::to_string),
        supersedes_id: supersedes_id.map(str::to_string),
        title: if title.is_empty() {
            None
        } else {
            Some(title.to_string())
        },
        extra_terms,
    };
    RecordLookupRow::from_v2_record(writer_id, seg_object_key, rec, &hints)
        .map_err(DecapodError::ValidationError)
}

#[cfg(test)]
mod native_history {
    use super::*;
    use memoria_core::git_object_store::{GitCloudCloneOptions, clone_from_cloud};
    use memoria_core::storage_backend::GitFsBackend;

    const MAIN: &str = "refs/heads/main";

    fn open(root: &Path, actor: &str) -> MemoriaCloudDriver {
        let storage = GitFsBackend::open_repo(root).unwrap();
        MemoriaCloudDriver::new("native-history", Arc::new(storage), actor)
    }

    fn update(new_oid: &str, base: Option<&RefState>) -> RefCasOp {
        RefCasOp::Update {
            ref_name: MAIN.into(),
            new_oid: new_oid.into(),
            expected_old_oid: base.map(|r| r.target_oid.clone()),
        }
    }

    #[test]
    fn two_writers_preserve_files_and_ancestry_in_a_cold_git_clone() {
        let root = tempfile::tempdir().unwrap();
        let a = open(root.path(), "a");
        let old = a
            .commit_files_to_ref(
                MAIN,
                &[
                    ("keep".into(), b"kept".to_vec()),
                    ("change".into(), b"old".to_vec()),
                ],
                vec![],
                "first",
            )
            .unwrap();
        let b = open(root.path(), "b");
        let new = b
            .commit_files_to_ref(
                MAIN,
                &[("change".into(), b"new".to_vec())],
                vec![],
                "second",
            )
            .unwrap();
        let cold = open(root.path(), "reader");
        assert_eq!(
            cold.read_commit_blob(&old, "change").unwrap().unwrap(),
            b"old"
        );
        assert_eq!(
            cold.read_commit_blob(&new, "keep").unwrap().unwrap(),
            b"kept"
        );
        for oid in [&old, &new] {
            assert!(
                cold.fetch_object_bytes(&format!("commits/{oid}.json"))
                    .unwrap()
                    .is_none()
            );
        }
        let copy = tempfile::tempdir().unwrap();
        clone_from_cloud(
            cold.backend().as_ref(),
            copy.path(),
            &GitCloudCloneOptions::default(),
        )
        .unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git")
                .current_dir(copy.path())
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "git {args:?} failed");
            String::from_utf8(result.stdout).unwrap().trim().to_string()
        };
        assert_eq!(git(&["rev-parse", "HEAD"]), new);
        assert_eq!(git(&["rev-parse", "HEAD^"]), old);
        assert_eq!(git(&["show", "HEAD:keep"]), "kept");
        assert_eq!(git(&["show", "HEAD:change"]), "new");
        assert_eq!(git(&["show", "HEAD^:change"]), "old");
    }

    #[test]
    fn delayed_initializer_never_replaces_peer_progress() {
        let root = tempfile::tempdir().unwrap();
        let delayed = open(root.path(), "delayed");
        let first = open(root.path(), "first");
        assert!(delayed.observe_ref(MAIN).unwrap().is_none());
        first
            .initialize_file(MAIN, "state", vec![1], "open", |_| false)
            .unwrap();
        first
            .commit_files_to_ref(MAIN, &[("state".into(), vec![2])], vec![], "work")
            .unwrap();
        let before = first.observe_ref(MAIN).unwrap().unwrap();
        delayed
            .initialize_file(MAIN, "state", vec![1], "open", |data| data == [2])
            .unwrap();
        assert!(
            delayed
                .initialize_file(MAIN, "state", vec![1], "open", |data| data == [3])
                .is_err()
        );
        assert_eq!(delayed.observe_ref(MAIN).unwrap().unwrap(), before);
        assert_eq!(
            delayed
                .read_commit_blob(&before.target_oid, "state")
                .unwrap(),
            Some(vec![2])
        );
    }

    #[test]
    fn existing_manifest_history_retains_its_format() {
        let root = tempfile::tempdir().unwrap();
        let writer = open(root.path(), "legacy");
        let prior = writer
            .extend_legacy(
                &"0".repeat(40),
                BTreeMap::new(),
                &[("first".into(), vec![1])],
                &[],
                vec![],
                "existing",
            )
            .unwrap();
        writer
            .execute_multi_ref_cas(&[update(&prior, None)])
            .unwrap();
        let next = open(root.path(), "upgrade")
            .commit_files_to_ref(MAIN, &[("second".into(), vec![2])], vec![], "append")
            .unwrap();
        let reader = open(root.path(), "cold");
        assert!(!reader.is_native_commit(&next).unwrap());
        assert_eq!(
            reader.read_commit_blob(&next, "first").unwrap(),
            Some(vec![1])
        );
        assert_eq!(
            reader.read_commit_blob(&next, "second").unwrap(),
            Some(vec![2])
        );
        assert_eq!(reader.read_commit_blob(&prior, "second").unwrap(), None);
    }

    #[test]
    fn archive_cleanup_keeps_rewrites_and_rejects_recreated_refs() {
        let root = tempfile::tempdir().unwrap();
        let a = open(root.path(), "a");
        let old = a
            .commit_files_to_ref(
                MAIN,
                &[("old".into(), vec![1]), ("archive/segment".into(), vec![2])],
                vec![],
                "seed",
            )
            .unwrap();
        let seen = a.observe_ref(MAIN).unwrap().unwrap();
        let paths = ["old", "old", "missing", "archive/segment"].map(str::to_string);
        let next = a
            .stage_unattached_commit_with_deletions(
                Some(&old),
                &[("archive/segment".into(), vec![3])],
                &paths,
                vec![],
                "compact",
            )
            .unwrap();
        assert_eq!(a.list_commit_paths(&next, "").unwrap(), ["archive/segment"]);
        assert_eq!(
            a.read_commit_blob(&next, "archive/segment").unwrap(),
            Some(vec![3])
        );
        assert_eq!(a.read_commit_blob(&old, "old").unwrap(), Some(vec![1]));
        assert!(
            a.stage_unattached_commit(Some(&"a".repeat(40)), &[], vec![], "missing")
                .is_err()
        );
        let b = open(root.path(), "b");
        b.execute_multi_ref_cas_at(
            &[RefCasOp::Delete {
                ref_name: MAIN.into(),
                expected_old_oid: old.clone(),
            }],
            std::slice::from_ref(&seen),
        )
        .unwrap();
        b.execute_multi_ref_cas_at(&[update(&old, None)], &[])
            .unwrap();
        let now = b.observe_ref(MAIN).unwrap().unwrap();
        assert!(now.generation > seen.generation);
        assert!(
            a.execute_multi_ref_cas_at(&[update(&next, Some(&seen))], &[])
                .is_err()
        );
        assert!(
            a.execute_multi_ref_cas_at(&[update(&next, Some(&seen))], std::slice::from_ref(&seen))
                .is_err()
        );
        assert_eq!(b.observe_ref(MAIN).unwrap().unwrap(), now);
        a.execute_multi_ref_cas_at(&[update(&next, Some(&now))], &[now])
            .unwrap();
        assert_eq!(b.resolve_ref(MAIN).unwrap().unwrap(), next);
    }
}
