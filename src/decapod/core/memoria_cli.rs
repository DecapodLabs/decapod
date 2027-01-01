//! First-class embedded Memoria CLI (`decapod memoria`) and embedded `memoria-core`
//! metadata reporting (`decapod system version`, `decapod capabilities`).
//!
//! Decapod embeds the pure-Rust `memoria-core` engine directly (zero cyclic dependency:
//! `memoria-core` has zero Cargo or runtime dependency on Decapod) so every `decapod`
//! binary — including inside self-contained Darkmatter bundles — ships with Memoria
//! built in, while also supporting secure, fail-closed transparent handoff to a verified
//! standalone `memoria` CLI executable outside the checkout when installed.

use crate::cli::{MemoriaCli, MemoriaCommand};
use crate::core::error::DecapodError;
use crate::core::migration;
use crate::core::sidecar_state::{REF_WRITERS_PREFIX, SidecarStateRepo};
use crate::core::state_backend::{
    AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata, KnowledgePlaneStore, StateBackendKind,
};
use crate::core::state_runtime;
use crate::core::time;
use crate::plugins::memoria_bridge::{
    self, AuthoritativeWriter, EpistemicClass, KnowledgeSemanticMeta, MemoriaCliAdapter,
    MemoriaKnowledgeRecord, RepoMemoriaStore, activate_fresh_repo_memoria,
};
use memoria_core::engine::{AuxiliaryRecord, MemoriaEngine, core_info};
use memoria_core::retrieval::{RankRequest, SemanticMode};
use memoria_core::schema::{ValidatedClassification, schema_contract_json};
use memoria_core::store::{
    Capture, Context, Graph, Input, QueryOptions, Selector, discover as core_discover,
};
use memoria_core::{
    Confidence, DerivationKind, Durability, Importance, KnowledgeKind, MaintenanceState, NodeKind,
    Predicate, Sensitivity, SourceKind, TemporalKind, VERSION as MEMORIA_WIRE_VERSION,
    Value as MemoriaValue,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Schema identifier for `decapod memoria version`.
pub const MEMORIA_VERSION_SCHEMA: &str = "decapod.memoria-version.v1";

/// Embedded `memoria-core` capabilities and standalone CLI availability descriptor.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct EmbeddedMemoriaInfo {
    pub crate_name: String,
    pub crate_version: String,
    pub core_api_version: String,
    pub wire_datagram_version: u8,
    pub datagram_max_bytes: usize,
    pub datagram_max_payload_bytes: usize,
    pub glacier_v2: bool,
    pub cli_entrypoint: String,
    pub standalone_cli_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standalone_cli_path: Option<String>,
}

/// Return the exact compiled `memoria-core` crate version embedded in this Decapod binary.
pub fn embedded_memoria_core_version() -> String {
    core_info()
        .get("crate_version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string()
}

/// Deterministic, side-effect-free descriptor of the compiled `memoria-core` engine
/// (used in `static_capabilities()` before host observations are layered on).
pub fn static_embedded_memoria_info() -> EmbeddedMemoriaInfo {
    let info = core_info();
    EmbeddedMemoriaInfo {
        crate_name: info
            .get("crate")
            .and_then(Value::as_str)
            .unwrap_or("memoria-core")
            .to_string(),
        crate_version: info
            .get("crate_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        core_api_version: info
            .get("core_api_version")
            .and_then(Value::as_str)
            .unwrap_or("1.0.0")
            .to_string(),
        wire_datagram_version: info
            .get("wire_datagram_version")
            .and_then(Value::as_u64)
            .and_then(|v| u8::try_from(v).ok())
            .unwrap_or(MEMORIA_WIRE_VERSION),
        datagram_max_bytes: info
            .get("datagram_max_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(256) as usize,
        datagram_max_payload_bytes: info
            .get("datagram_max_payload_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(240) as usize,
        glacier_v2: info
            .get("glacier_v2")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        cli_entrypoint: "decapod memoria".to_string(),
        standalone_cli_available: false,
        standalone_cli_path: None,
    }
}

/// Side-effect-free probe for a standalone `memoria` executable via `DECAPOD_MEMORIA_BIN`,
/// `MEMORIA_BIN`, or `PATH`. Does not execute any child process or touch `.decapod/`.
pub fn probe_standalone_memoria_bin() -> Option<PathBuf> {
    if let Ok(env_bin) =
        std::env::var("DECAPOD_MEMORIA_BIN").or_else(|_| std::env::var("MEMORIA_BIN"))
    {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_absolute() && p.is_file() {
                return Some(p);
            }
            return None;
        }
    }
    let bin_name = if cfg!(windows) {
        "memoria.exe"
    } else {
        "memoria"
    };
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Runtime descriptor of embedded `memoria-core` plus host probe of standalone `memoria`.
/// Purely read-only: never spawns subprocesses or mutates repository state.
pub fn runtime_embedded_memoria_info() -> EmbeddedMemoriaInfo {
    let mut info = static_embedded_memoria_info();
    if let Some(path) = probe_standalone_memoria_bin() {
        info.standalone_cli_available = true;
        info.standalone_cli_path = Some(path.display().to_string());
    }
    info
}

/// Machine-readable JSON payload for `decapod system version --format json`.
pub fn build_system_version_json() -> Value {
    let memoria = runtime_embedded_memoria_info();
    json!({
        "version": migration::DECAPOD_VERSION,
        "memoria_core_version": memoria.crate_version,
        "memoria_core": core_info(),
        "memoria": memoria,
    })
}

/// Execute `decapod memoria <subcommand>`.
pub(crate) fn run_memoria_command(cli: MemoriaCli) -> Result<(), DecapodError> {
    let global_store = cli.store.or_else(|| {
        std::env::var("MEMORIA_STORE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    });
    match cli.command {
        MemoriaCommand::Version { format } => run_version(&format),
        MemoriaCommand::Discover => run_discover(),
        MemoriaCommand::Schema => run_schema(),
        MemoriaCommand::Init { dir, format } => {
            run_init(global_store.as_deref(), dir.as_deref(), &format)
        }
        MemoriaCommand::Status { dir, rev, format } => {
            run_status(global_store.as_deref(), dir.as_deref(), &rev, &format)
        }
        MemoriaCommand::Remember {
            content,
            title,
            scope,
            tags,
            provenance,
            sensitivity,
            dir,
            format,
        } => run_remember(
            global_store.as_deref(),
            dir.as_deref(),
            &content,
            title.as_deref(),
            scope.as_deref(),
            tags.as_deref(),
            &provenance,
            &sensitivity,
            &format,
        ),
        MemoriaCommand::Recall {
            query,
            dir,
            rev,
            limit,
            format,
        } => run_recall(
            global_store.as_deref(),
            dir.as_deref(),
            &query,
            &rev,
            limit,
            &format,
            true,
        ),
        MemoriaCommand::Search {
            query,
            dir,
            rev,
            limit,
            format,
        } => run_recall(
            global_store.as_deref(),
            dir.as_deref(),
            &query,
            &rev,
            limit,
            &format,
            false,
        ),
        MemoriaCommand::Exec { dir, args } => {
            run_exec(global_store.as_deref(), dir.as_deref(), &args)
        }
    }
}

fn run_version(format: &str) -> Result<(), DecapodError> {
    let memoria = runtime_embedded_memoria_info();
    let payload = json!({
        "schema_version": MEMORIA_VERSION_SCHEMA,
        "decapod_version": migration::DECAPOD_VERSION,
        "memoria_core_version": memoria.crate_version,
        "memoria_core": core_info(),
        "memoria": memoria,
        "storage_modes": [
            "repo_memoria (.decapod/memoria/)",
            "git_native_store (--store <PATH>, powered by memoria-core)"
        ],
        "decapod_required_for_core": false,
    });
    match format {
        "json" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&payload).map_err(std::io::Error::other)?
            );
        }
        "text" => {
            println!("Decapod version: {}", migration::DECAPOD_VERSION);
            println!(
                "Embedded Memoria core: {} (wire v{}, {}B datagrams, Glacier v2)",
                memoria.crate_version, memoria.wire_datagram_version, memoria.datagram_max_bytes
            );
            println!(
                "Standalone `memoria` CLI: {}",
                memoria
                    .standalone_cli_path
                    .as_deref()
                    .unwrap_or("not installed (embedded `decapod memoria` active)")
            );
        }
        other => {
            return Err(DecapodError::ValidationError(format!(
                "Unsupported format '{other}'. Expected 'json' or 'text'."
            )));
        }
    }
    Ok(())
}

fn run_discover() -> Result<(), DecapodError> {
    let memoria = runtime_embedded_memoria_info();
    let mut doc = core_discover();
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("embedded_in_decapod".to_string(), json!(true));
        obj.insert(
            "decapod_version".to_string(),
            json!(migration::DECAPOD_VERSION),
        );
        obj.insert(
            "memoria_core_version".to_string(),
            json!(memoria.crate_version),
        );
        obj.insert("cli_entrypoint".to_string(), json!("decapod memoria"));
        obj.insert(
            "embedded_commands".to_string(),
            json!([
                "version", "discover", "schema", "init", "status", "remember", "recall", "search",
                "exec"
            ]),
        );
        obj.insert(
            "standalone_cli_available".to_string(),
            json!(memoria.standalone_cli_available),
        );
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)?
    );
    Ok(())
}

fn run_schema() -> Result<(), DecapodError> {
    let doc = schema_contract_json();
    println!(
        "{}",
        serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)?
    );
    Ok(())
}

fn resolve_start_dir(dir: Option<&Path>) -> Result<PathBuf, DecapodError> {
    match dir {
        Some(p) => Ok(p.to_path_buf()),
        None => std::env::current_dir().map_err(DecapodError::IoError),
    }
}

/// Resolve the Decapod project root when `start` belongs to a repository whose active
/// physical state backend is Memoria sidecar (`StateBackendKind::Sidecar`).
fn resolve_sidecar_project_root(start: &Path) -> Option<PathBuf> {
    let project_root = state_runtime::find_bounded_decapod_project_root(start)?;
    if state_runtime::effective_state_backend_for_project(&project_root)
        == StateBackendKind::Sidecar
    {
        Some(project_root)
    } else {
        None
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sidecar_writer_id() -> String {
    let actor = crate::current_agent_id();
    let trimmed = actor.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown") {
        "cli-memoria".to_string()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_writer_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "cli-memoria".to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_pending_knowledge_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "pending" | "proposed" | "draft"
    )
}

fn tokenize_query_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn classify_sidecar_knowledge_state(
    has_remote: bool,
    remote_error: Option<&str>,
    total_entries: usize,
    active_count: usize,
    pending_count: usize,
) -> (&'static str, &'static str, bool) {
    if remote_error.is_some() {
        if total_entries == 0 {
            ("inaccessible", "inaccessible", false)
        } else {
            ("stale", "inaccessible", true)
        }
    } else {
        let sync_state = if has_remote { "synced" } else { "local_only" };
        let knowledge_state = if active_count == 0 && pending_count > 0 {
            "pending"
        } else if active_count == 0 {
            "empty"
        } else {
            "populated"
        };
        (knowledge_state, sync_state, false)
    }
}

fn sidecar_status_json(
    project_root: &Path,
    memoria_info: &EmbeddedMemoriaInfo,
) -> Result<Value, DecapodError> {
    let target = state_runtime::resolve_target_for_project(project_root)?;
    let state_cfg = state_runtime::resolve_state_config_for_project(project_root);
    let sidecar_present = memoria_core::git_transport::is_git_repository(&target.local_state_dir);
    if !sidecar_present {
        return Ok(json!({
            "status": "ok",
            "mode": "sidecar_memoria",
            "physical_state_backend": "sidecar",
            "authoritative_writer": "SidecarMemoria",
            "stage": "SidecarAuthoritative",
            "authority_plane": "advisory_memory",
            "repo_root": project_root.display().to_string(),
            "sidecar_path": target.local_state_dir.display().to_string(),
            "sidecar_present": false,
            "knowledge_state": "missing_sidecar",
            "sync_state": "missing_sidecar",
            "stale": false,
            "remote_url": state_cfg.remote_url,
            "remote_error": Value::Null,
            "writer_refs": [],
            "writer_ref_count": 0,
            "entry_count": 0,
            "active_entry_count": 0,
            "pending_entry_count": 0,
            "revoked_entry_count": 0,
            "superseded_entry_count": 0,
            "memoria_core_version": memoria_info.crate_version,
            "standalone_cli_available": memoria_info.standalone_cli_available,
        }));
    }

    let sidecar = SidecarStateRepo::open(&target.local_state_dir)?;
    let has_remote = sidecar.remote_name().is_some();
    let remote_error = if has_remote {
        sidecar.fetch_writer_refs().err().map(|e| e.to_string())
    } else {
        None
    };
    let entries = sidecar.list_advisory_entries_local()?;
    let writer_refs = KnowledgePlaneStore::list_writer_refs(&sidecar)?;
    let status_report = sidecar.status()?;

    let mut active_count = 0usize;
    let mut pending_count = 0usize;
    let mut revoked_count = 0usize;
    let mut superseded_count = 0usize;
    for entry in &entries {
        match entry.status.trim().to_ascii_lowercase().as_str() {
            "revoked" => revoked_count += 1,
            "superseded" => superseded_count += 1,
            s if is_pending_knowledge_status(s) => pending_count += 1,
            _ => active_count += 1,
        }
    }

    let (knowledge_state, sync_state, stale) = classify_sidecar_knowledge_state(
        has_remote,
        remote_error.as_deref(),
        entries.len(),
        active_count,
        pending_count,
    );

    Ok(json!({
        "status": "ok",
        "mode": "sidecar_memoria",
        "physical_state_backend": "sidecar",
        "authoritative_writer": "SidecarMemoria",
        "stage": "SidecarAuthoritative",
        "authority_plane": "advisory_memory",
        "repo_root": project_root.display().to_string(),
        "sidecar_path": sidecar.repo_root().display().to_string(),
        "sidecar_present": true,
        "is_bare": status_report.is_bare,
        "knowledge_state": knowledge_state,
        "sync_state": sync_state,
        "stale": stale,
        "remote_name": status_report.remote_name,
        "remote_url": status_report.remote_url.or(state_cfg.remote_url),
        "remote_error": remote_error,
        "writer_refs": writer_refs,
        "writer_ref_count": writer_refs.len(),
        "entry_count": entries.len(),
        "active_entry_count": active_count,
        "pending_entry_count": pending_count,
        "revoked_entry_count": revoked_count,
        "superseded_entry_count": superseded_count,
        "memoria_core_version": memoria_info.crate_version,
        "standalone_cli_available": memoria_info.standalone_cli_available,
    }))
}

#[allow(clippy::too_many_arguments)]
fn sidecar_remember_json(
    project_root: &Path,
    content: &str,
    title: Option<&str>,
    scope: Option<&str>,
    tags: &[String],
    provenance: &str,
    sensitivity: Sensitivity,
) -> Result<Value, DecapodError> {
    let sidecar = state_runtime::open_sidecar_for_project(project_root)?;
    let writer_id = sidecar_writer_id();
    let writer_slug = sanitize_writer_slug(&writer_id);
    let resolved_scope = scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("repo")
        .to_string();
    let resolved_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| truncate_utf8_bytes(content, 72));
    let seed = format!("{resolved_title}|{resolved_scope}|{content}");
    let id = format!("mem_{}", &memoria_bridge::sha256_hex(seed.as_bytes())[..16]);
    let restricted = matches!(sensitivity, Sensitivity::Restricted);

    let input = AdvisoryKnowledgeInput {
        writer_id: writer_id.clone(),
        title: resolved_title.clone(),
        body: content.to_string(),
        source: provenance.to_string(),
        tags: tags.to_vec(),
        edges: Vec::new(),
        event_time_secs: now_unix_secs(),
    };
    let meta = AdvisoryKnowledgeMetadata {
        id: Some(id.clone()),
        scope: resolved_scope.clone(),
        merge_key: Some(id.clone()),
        supersedes_id: None,
        status: "active".to_string(),
        ttl_policy: "persistent".to_string(),
        expires_ts: None,
        claim_id: None,
    };

    let (record_id, commit_oid) =
        sidecar.capture_advisory_with_metadata(&input, &meta, sidecar.remote_name().is_some())?;
    let source_ref = format!("{REF_WRITERS_PREFIX}/{writer_slug}");

    Ok(json!({
        "status": "ok",
        "mode": "sidecar_memoria",
        "physical_state_backend": "sidecar",
        "authoritative_writer": "SidecarMemoria",
        "stage": "SidecarAuthoritative",
        "authority_plane": "advisory_memory",
        "id": id,
        "record_id": record_id,
        "commit": commit_oid,
        "writer_id": writer_id,
        "source_ref": source_ref,
        "title": resolved_title,
        "scope": resolved_scope,
        "restricted": restricted,
        "sidecar_path": sidecar.repo_root().display().to_string(),
        "memoria_core_version": embedded_memoria_core_version(),
    }))
}

fn sidecar_recall_json(
    project_root: &Path,
    query: &str,
    limit: usize,
    ranked: bool,
) -> Result<Value, DecapodError> {
    let target = state_runtime::resolve_target_for_project(project_root)?;
    let operation = if ranked { "recall" } else { "search" };
    let sidecar_present = memoria_core::git_transport::is_git_repository(&target.local_state_dir);
    if !sidecar_present {
        return Ok(json!({
            "status": "ok",
            "mode": "sidecar_memoria",
            "physical_state_backend": "sidecar",
            "authoritative_writer": "SidecarMemoria",
            "stage": "SidecarAuthoritative",
            "authority_plane": "advisory_memory",
            "operation": operation,
            "sidecar_path": target.local_state_dir.display().to_string(),
            "sidecar_present": false,
            "query": query,
            "knowledge_state": "missing_sidecar",
            "sync_state": "missing_sidecar",
            "stale": false,
            "remote_error": Value::Null,
            "pending_entry_count": 0,
            "count": 0,
            "results": [],
            "memoria_core_version": embedded_memoria_core_version(),
        }));
    }

    let sidecar = SidecarStateRepo::open(&target.local_state_dir)?;
    let has_remote = sidecar.remote_name().is_some();
    let remote_error = if has_remote {
        sidecar.fetch_writer_refs().err().map(|e| e.to_string())
    } else {
        None
    };
    let entries = sidecar.list_advisory_entries_local()?;

    let mut active_count = 0usize;
    let mut pending_count = 0usize;
    let q_lower = query.to_ascii_lowercase();
    let q_terms: BTreeSet<String> = tokenize_query_words(query).into_iter().collect();

    let mut scored = Vec::new();
    for entry in entries {
        let status_lower = entry.status.trim().to_ascii_lowercase();
        if status_lower == "revoked" || status_lower == "superseded" {
            continue;
        }
        if is_pending_knowledge_status(&status_lower) {
            pending_count += 1;
            continue;
        }
        active_count += 1;

        let tags_joined = entry.tags.join(" ");
        let searchable = format!(
            "{} {} {} {} {}",
            entry.title, entry.body, entry.source, entry.scope, tags_joined
        );
        let searchable_lower = searchable.to_ascii_lowercase();
        let r_words: BTreeSet<String> = tokenize_query_words(&searchable).into_iter().collect();
        let term_hits = q_terms.iter().filter(|t| r_words.contains(*t)).count() as i64;
        let substr_hit = searchable_lower.contains(&q_lower);
        if term_hits == 0 && !substr_hit {
            continue;
        }

        let title_words: BTreeSet<String> =
            tokenize_query_words(&entry.title).into_iter().collect();
        let tag_words: BTreeSet<String> = tokenize_query_words(&tags_joined).into_iter().collect();
        let title_bonus = q_terms.iter().filter(|t| title_words.contains(*t)).count() as i64 * 4;
        let tag_bonus = q_terms.iter().filter(|t| tag_words.contains(*t)).count() as i64 * 2;
        let exact_bonus = if substr_hit { 6 } else { 0 };
        let score = if ranked {
            term_hits * 10 + title_bonus + tag_bonus + exact_bonus
        } else {
            term_hits * 10 + exact_bonus
        };
        scored.push((score, entry));
    }

    scored.sort_by(|(sa, a), (sb, b)| {
        sb.cmp(sa)
            .then_with(|| b.recorded_at_secs.cmp(&a.recorded_at_secs))
            .then_with(|| a.record_id.cmp(&b.record_id))
    });
    scored.truncate(limit);

    let (knowledge_state, sync_state, stale) = classify_sidecar_knowledge_state(
        has_remote,
        remote_error.as_deref(),
        active_count + pending_count,
        active_count,
        pending_count,
    );

    let items: Vec<Value> = scored
        .into_iter()
        .map(|(score, entry)| {
            let id = entry
                .entry_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| entry.record_id.clone());
            json!({
                "id": id,
                "record_id": entry.record_id,
                "title": entry.title,
                "content": entry.body,
                "provenance": entry.source,
                "scope": entry.scope,
                "tags": entry.tags,
                "writer_id": entry.writer_id,
                "source_ref": entry.source_ref,
                "status": entry.status,
                "authority_plane": "advisory_memory",
                "recorded_at_secs": entry.recorded_at_secs,
                "score": score,
            })
        })
        .collect();

    Ok(json!({
        "status": "ok",
        "mode": "sidecar_memoria",
        "physical_state_backend": "sidecar",
        "authoritative_writer": "SidecarMemoria",
        "stage": "SidecarAuthoritative",
        "authority_plane": "advisory_memory",
        "operation": operation,
        "sidecar_path": sidecar.repo_root().display().to_string(),
        "sidecar_present": true,
        "query": query,
        "knowledge_state": knowledge_state,
        "sync_state": sync_state,
        "stale": stale,
        "remote_error": remote_error,
        "pending_entry_count": pending_count,
        "count": items.len(),
        "results": items,
        "memoria_core_version": embedded_memoria_core_version(),
    }))
}

fn git_in(dir: &Path, args: &[&str]) -> Result<String, DecapodError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| DecapodError::ValidationError(format!("git invocation failed: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        return Err(DecapodError::ValidationError(format!(
            "git {:?} failed in '{}': {msg}",
            args,
            dir.display()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn init_git_native_store(store_path: &Path) -> Result<Value, DecapodError> {
    if store_path
        .components()
        .any(|c| c.as_os_str() == std::ffi::OsStr::new(".decapod"))
    {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_NESTED_GIT_FORBIDDEN: refusing to initialize a Git-native Memoria store inside '.decapod/' ('{}'). Use `decapod memoria init` without `--store` for repository-owned `.decapod/memoria/`, or pick a directory outside `.decapod/`.",
            store_path.display()
        )));
    }
    fs::create_dir_all(store_path).map_err(DecapodError::IoError)?;
    let canon = fs::canonicalize(store_path).map_err(DecapodError::IoError)?;

    let existed_as_git = memoria_core::git_transport::is_git_repository(&canon);
    let mut created_repo = false;
    if !existed_as_git {
        if git_in(&canon, &["init", "-b", "main"]).is_err() {
            git_in(&canon, &["init"])?;
        }
        created_repo = true;
    }

    if created_repo {
        let _ = git_in(&canon, &["config", "commit.gpgsign", "false"]);
    }
    if git_in(&canon, &["config", "user.name"]).is_err() {
        let _ = git_in(&canon, &["config", "user.name", "Decapod Memoria"]);
    }
    if git_in(&canon, &["config", "user.email"]).is_err() {
        let _ = git_in(
            &canon,
            &["config", "user.email", "memoria@decapodlabs.local"],
        );
    }

    let mut created_initial_commit = false;
    let head = match git_in(&canon, &["rev-parse", "--verify", "HEAD"]) {
        Ok(oid) if !oid.is_empty() => oid,
        _ => {
            git_in(
                &canon,
                &[
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "Initialize Memoria store",
                ],
            )?;
            created_initial_commit = true;
            git_in(&canon, &["rev-parse", "--verify", "HEAD"])?
        }
    };

    Ok(json!({
        "status": "ok",
        "mode": "git_native_store",
        "store_path": canon.display().to_string(),
        "created_repo": created_repo,
        "created_initial_commit": created_initial_commit,
        "head": head,
        "memoria_core_version": embedded_memoria_core_version(),
    }))
}

fn run_init(store: Option<&Path>, dir: Option<&Path>, format: &str) -> Result<(), DecapodError> {
    let report = if let Some(store_path) = store {
        init_git_native_store(store_path)?
    } else {
        let start = resolve_start_dir(dir)?;
        if let Some(project_root) = resolve_sidecar_project_root(&start) {
            let sidecar = state_runtime::open_sidecar_for_project(&project_root)?;
            let status_report = sidecar.status()?;
            json!({
                "status": "ok",
                "mode": "sidecar_memoria",
                "physical_state_backend": "sidecar",
                "authoritative_writer": "SidecarMemoria",
                "stage": "SidecarAuthoritative",
                "authority_plane": "advisory_memory",
                "repo_root": project_root.display().to_string(),
                "sidecar_path": sidecar.repo_root().display().to_string(),
                "is_bare": status_report.is_bare,
                "memoria_core_version": embedded_memoria_core_version(),
            })
        } else {
            let repo_store = RepoMemoriaStore::init_idempotent(&start)?;
            let mut state = repo_store.load_state()?;
            let mut activated = false;
            if state.authoritative_writer != AuthoritativeWriter::Memoria && state.generation == 0 {
                state = activate_fresh_repo_memoria(&repo_store, false)?;
                activated = true;
            }
            json!({
                "status": "ok",
                "mode": "repo_memoria",
                "repo_root": repo_store.repo_root.display().to_string(),
                "memoria_dir": repo_store.dir.display().to_string(),
                "repo_id": repo_store.repo_id,
                "schema_version": state.schema_version,
                "authoritative_writer": format!("{:?}", state.authoritative_writer),
                "stage": format!("{:?}", state.stage),
                "activated_fresh_store": activated,
                "memoria_core_version": embedded_memoria_core_version(),
            })
        }
    };

    emit_output(&report, format, |v| {
        format!(
            "Memoria store initialized ({}) [memoria-core {}]",
            v["mode"].as_str().unwrap_or("unknown"),
            v["memoria_core_version"].as_str().unwrap_or("unknown")
        )
    })
}

fn run_status(
    store: Option<&Path>,
    dir: Option<&Path>,
    rev: &str,
    format: &str,
) -> Result<(), DecapodError> {
    let memoria_info = runtime_embedded_memoria_info();
    let report = if let Some(store_path) = store {
        let engine = MemoriaEngine::open(store_path)
            .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_STORE_ERROR: {e}")))?;
        let raw_status = engine
            .status(rev)
            .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_STATUS_ERROR: {e}")))?;
        json!({
            "status": "ok",
            "mode": "git_native_store",
            "store_path": store_path.display().to_string(),
            "rev": rev,
            "store": raw_status,
            "memoria_core_version": memoria_info.crate_version,
            "standalone_cli_available": memoria_info.standalone_cli_available,
        })
    } else {
        let start = resolve_start_dir(dir)?;
        if let Some(project_root) = resolve_sidecar_project_root(&start) {
            sidecar_status_json(&project_root, &memoria_info)?
        } else {
            let repo_store = RepoMemoriaStore::open_project(&start)?;
            let state = repo_store.load_state()?;
            let materialized = repo_store.materialize_state()?;
            let revoked_count = materialized.revoked_ids.len();
            let active_count = materialized
                .entries
                .keys()
                .filter(|id| !materialized.revoked_ids.contains_key(*id))
                .count();
            json!({
                "status": "ok",
                "mode": "repo_memoria",
                "repo_root": repo_store.repo_root.display().to_string(),
                "memoria_dir": repo_store.dir.display().to_string(),
                "repo_id": repo_store.repo_id,
                "schema_version": state.schema_version,
                "stage": format!("{:?}", state.stage),
                "authoritative_writer": format!("{:?}", state.authoritative_writer),
                "generation": state.generation,
                "entry_count": materialized.entries.len(),
                "active_entry_count": active_count,
                "revoked_entry_count": revoked_count,
                "event_count": materialized.events.len(),
                "memoria_core_version": memoria_info.crate_version,
                "standalone_cli_available": memoria_info.standalone_cli_available,
            })
        }
    };

    emit_output(&report, format, |v| {
        if v["mode"] == "git_native_store" {
            format!(
                "Memoria store: {} (rev={}, nodes={}, labels={}, memoria-core={})",
                v["store_path"].as_str().unwrap_or(""),
                v["rev"].as_str().unwrap_or("HEAD"),
                v["store"]["nodes"].as_u64().unwrap_or(0),
                v["store"]["labels"].as_u64().unwrap_or(0),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else if v["mode"] == "sidecar_memoria" {
            format!(
                "Sidecar Memoria: {} (state={}, sync={}, active={}, pending={}, revoked={}, writers={}, memoria-core={})",
                v["sidecar_path"].as_str().unwrap_or(""),
                v["knowledge_state"].as_str().unwrap_or("unknown"),
                v["sync_state"].as_str().unwrap_or("unknown"),
                v["active_entry_count"].as_u64().unwrap_or(0),
                v["pending_entry_count"].as_u64().unwrap_or(0),
                v["revoked_entry_count"].as_u64().unwrap_or(0),
                v["writer_ref_count"].as_u64().unwrap_or(0),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else {
            format!(
                "Repository Memoria: {} (active={}, revoked={}, events={}, memoria-core={})",
                v["memoria_dir"].as_str().unwrap_or(""),
                v["active_entry_count"].as_u64().unwrap_or(0),
                v["revoked_entry_count"].as_u64().unwrap_or(0),
                v["event_count"].as_u64().unwrap_or(0),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        }
    })
}

fn parse_sensitivity(raw: &str) -> Result<Sensitivity, DecapodError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "public" | "public_safe" | "public-safe" => Ok(Sensitivity::PublicSafe),
        "internal" => Ok(Sensitivity::Internal),
        "confidential" => Ok(Sensitivity::Confidential),
        "restricted" => Ok(Sensitivity::Restricted),
        other => Err(DecapodError::ValidationError(format!(
            "MEMORIA_INVALID_SENSITIVITY: unsupported sensitivity '{other}' (expected public_safe, internal, confidential, or restricted)"
        ))),
    }
}

/// Truncate UTF-8 text to at most `max_bytes` bytes without splitting a character boundary.
pub(crate) fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end().to_string()
}

fn load_existing_graph(store_path: &Path) -> Result<Graph, DecapodError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(store_path)
        .args(["cat-file", "-p", "HEAD:note-data/graph"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| DecapodError::ValidationError(format!("git cat-file failed: {e}")))?;
    if !out.status.success() {
        return Ok(Graph::default());
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_CORRUPT_GRAPH: {e}")))
}

fn find_or_allocate_dict_id(
    existing: &BTreeMap<u32, String>,
    delta: &mut BTreeMap<u32, String>,
    value: &str,
) -> u32 {
    if let Some((&id, _)) = existing.iter().find(|(_, v)| v.as_str() == value) {
        return id;
    }
    if let Some((&id, _)) = delta.iter().find(|(_, v)| v.as_str() == value) {
        return id;
    }
    let max_existing = existing.keys().copied().max().unwrap_or(0);
    let max_delta = delta.keys().copied().max().unwrap_or(0);
    let next_id = max_existing.max(max_delta) + 1;
    delta.insert(next_id, value.to_string());
    next_id
}

#[allow(clippy::too_many_arguments)]
fn remember_in_git_native_store(
    store_path: &Path,
    content: &str,
    title: Option<&str>,
    scope: Option<&str>,
    tags: &[String],
    provenance: &str,
    sensitivity: Sensitivity,
) -> Result<Value, DecapodError> {
    let engine = MemoriaEngine::open(store_path).map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_STORE_ERROR: {e} (hint: run `decapod memoria init --store {}`)",
            store_path.display()
        ))
    })?;
    let base = engine.head_oid().map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_STORE_UNBORN: {e} (hint: run `decapod memoria init --store {}`)",
            store_path.display()
        ))
    })?;
    let graph = load_existing_graph(store_path)?;
    let next_id = graph.nodes.keys().copied().max().unwrap_or(0) + 1;

    let mut sources_delta = BTreeMap::new();
    let mut times_delta = BTreeMap::new();
    let mut labels_delta = BTreeMap::new();

    let source_id = find_or_allocate_dict_id(&graph.sources, &mut sources_delta, provenance);
    let ts = time::now_epoch_z();
    let time_id = find_or_allocate_dict_id(&graph.times, &mut times_delta, &ts);

    let mut node_labels = BTreeSet::new();
    if let Some(sc) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let lbl = format!("scope:{sc}");
        node_labels.insert(find_or_allocate_dict_id(
            &graph.labels,
            &mut labels_delta,
            &lbl,
        ));
    }
    for tag in tags {
        let trimmed = tag.trim();
        if !trimmed.is_empty() {
            node_labels.insert(find_or_allocate_dict_id(
                &graph.labels,
                &mut labels_delta,
                trimmed,
            ));
        }
    }

    let full_text = match title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => format!("{t}\n\n{content}"),
        None => content.to_string(),
    };
    let mut auxiliary = BTreeMap::new();
    let (payload, truncated_with_auxiliary) = if full_text.len() <= 240 {
        (full_text.clone(), false)
    } else {
        let preview = truncate_utf8_bytes(&full_text, 240);
        auxiliary.insert(
            next_id,
            AuxiliaryRecord::with_long_body(next_id, None, full_text),
        );
        (preview, true)
    };

    let classification = ValidatedClassification::from_explicit_known_and_unknown(&[
        MemoriaValue::Importance(Importance::Useful),
        MemoriaValue::Confidence(Confidence::Plausible),
        MemoriaValue::Durability(Durability::LongTerm),
        MemoriaValue::Sensitivity(sensitivity),
        MemoriaValue::NodeKind(NodeKind::Note),
        MemoriaValue::SourceKind(SourceKind::System),
        MemoriaValue::KnowledgeKind(KnowledgeKind::Declarative),
        MemoriaValue::TemporalKind(TemporalKind::Current),
        MemoriaValue::DerivationKind(DerivationKind::Original),
        MemoriaValue::MaintenanceState(MaintenanceState::Current),
    ])
    .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_CLASSIFICATION_ERROR: {e}")))?
    .to_form_json();

    // Ensure store-local git identity exists when global git config is absent (e.g. CI/containers).
    if git_in(store_path, &["config", "user.name"]).is_err() {
        let _ = git_in(store_path, &["config", "user.name", "Decapod Memoria"]);
    }
    if git_in(store_path, &["config", "user.email"]).is_err() {
        let _ = git_in(
            store_path,
            &["config", "user.email", "memoria@decapodlabs.local"],
        );
    }

    let base_short = &base[..base.len().min(8)];
    let capture = Capture {
        version: MEMORIA_WIRE_VERSION,
        base: base.clone(),
        branch: format!("decapod-remember-{next_id}-{base_short}"),
        sources: sources_delta,
        times: times_delta,
        labels: labels_delta,
        rename_labels: BTreeMap::new(),
        attention: BTreeMap::new(),
        attachments: BTreeMap::new(),
        bitemporal: BTreeMap::new(),
        auxiliary,
        nodes: vec![Input {
            id: next_id,
            payload,
            source: source_id,
            time: time_id,
            metadata: BTreeMap::new(),
            classification: Some(classification),
            context: Context {
                provenance: provenance.to_string(),
                labels: node_labels,
                edges: Vec::new(),
            },
            replaces: false,
        }],
        archive_now: None,
        archive_age_secs: None,
        auto_fetch: None,
        auto_merge: None,
        auto_push: None,
        remote: None,
    };

    // Publish to a disjoint pending ref (`refs/heads/memoria/...`) first because
    // `memoria-core`'s `publish_pending` runs `verify HEAD <base>` + update in one
    // `git update-ref --stdin` transaction, which Git rejects if the target ref is
    // the branch `HEAD` points to. Then atomically CAS-advance the current branch ref.
    let capture_res = engine
        .capture(capture)
        .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_CAPTURE_ERROR: {e}")))?;
    let commit = capture_res["commit"]
        .as_str()
        .ok_or_else(|| {
            DecapodError::ValidationError("MEMORIA_CAPTURE_ERROR: missing commit OID".into())
        })?
        .to_string();
    let pending_ref = capture_res["branch"]
        .as_str()
        .ok_or_else(|| {
            DecapodError::ValidationError("MEMORIA_CAPTURE_ERROR: missing pending branch".into())
        })?
        .to_string();

    let symbolic_head = git_in(store_path, &["symbolic-ref", "-q", "HEAD"]).ok();
    let final_ref = if let Some(branch_ref) = symbolic_head {
        if let Err(err) = git_in(store_path, &["update-ref", &branch_ref, &commit, &base]) {
            let _ = git_in(store_path, &["update-ref", "-d", &pending_ref, &commit]);
            return Err(DecapodError::ValidationError(format!(
                "MEMORIA_CAPTURE_CONFLICT: failed to CAS-advance '{branch_ref}' from {base} to {commit}: {err}"
            )));
        }
        let _ = git_in(store_path, &["update-ref", "-d", &pending_ref, &commit]);
        let is_bare = git_in(store_path, &["rev-parse", "--is-bare-repository"])
            .map(|s| s == "true")
            .unwrap_or(false);
        if !is_bare {
            let _ = git_in(
                store_path,
                &["checkout", "--quiet", "HEAD", "--", "note-data"],
            );
        }
        branch_ref
    } else {
        pending_ref
    };

    Ok(json!({
        "status": "ok",
        "mode": "git_native_store",
        "store_path": store_path.display().to_string(),
        "node_id": next_id,
        "commit": commit,
        "ref": final_ref,
        "truncated_with_auxiliary": truncated_with_auxiliary,
        "memoria_core_version": embedded_memoria_core_version(),
    }))
}

#[allow(clippy::too_many_arguments)]
fn run_remember(
    store: Option<&Path>,
    dir: Option<&Path>,
    content: &str,
    title: Option<&str>,
    scope: Option<&str>,
    tags: Option<&str>,
    provenance: &str,
    sensitivity_raw: &str,
    format: &str,
) -> Result<(), DecapodError> {
    let trimmed_content = content.trim();
    if trimmed_content.is_empty() {
        return Err(DecapodError::ValidationError(
            "MEMORIA_EMPTY_CONTENT: `--content` must not be empty".into(),
        ));
    }
    let sensitivity = parse_sensitivity(sensitivity_raw)?;
    let parsed_tags: Vec<String> = tags
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let report = if let Some(store_path) = store {
        remember_in_git_native_store(
            store_path,
            trimmed_content,
            title,
            scope,
            &parsed_tags,
            provenance,
            sensitivity,
        )?
    } else {
        let start = resolve_start_dir(dir)?;
        if let Some(project_root) = resolve_sidecar_project_root(&start) {
            sidecar_remember_json(
                &project_root,
                trimmed_content,
                title,
                scope,
                &parsed_tags,
                provenance,
                sensitivity,
            )?
        } else {
            let repo_store = RepoMemoriaStore::open_project(&start)?;
            let state = repo_store.load_state()?;
            if state.authoritative_writer != AuthoritativeWriter::Memoria {
                if state.generation == 0 && repo_store.materialize_state()?.entries.is_empty() {
                    activate_fresh_repo_memoria(&repo_store, false)?;
                } else {
                    return Err(DecapodError::ValidationError(format!(
                        "SINGLE_WRITER_VIOLATION: repository Memoria at '{}' is in stage {:?}; run `decapod memoria init` on a fresh store or complete migration first",
                        repo_store.dir.display(),
                        state.stage
                    )));
                }
            }
            let resolved_scope = scope
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("repo")
                .to_string();
            let resolved_title = title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| truncate_utf8_bytes(trimmed_content, 72));
            let seed = format!("{resolved_title}|{resolved_scope}|{trimmed_content}");
            let id = format!("mem_{}", &memoria_bridge::sha256_hex(seed.as_bytes())[..16]);
            let now = time::now_epoch_z();
            let restricted = matches!(sensitivity, Sensitivity::Restricted);
            let record = MemoriaKnowledgeRecord {
                id: id.clone(),
                title: resolved_title.clone(),
                content: trimmed_content.to_string(),
                provenance: provenance.to_string(),
                claim_id: None,
                tags: parsed_tags.join(","),
                created_at: now.clone(),
                updated_at: Some(now),
                dir_path: ".decapod/memoria".to_string(),
                scope: resolved_scope.clone(),
                status: "active".to_string(),
                merge_key: id.clone(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
                restricted,
                semantic: Some(KnowledgeSemanticMeta {
                    epistemic_class: EpistemicClass::Observation,
                    ..KnowledgeSemanticMeta::default()
                }),
            };
            let next_state = repo_store.write_entry_authoritative(record, None)?;
            json!({
                "status": "ok",
                "mode": "repo_memoria",
                "id": id,
                "title": resolved_title,
                "scope": resolved_scope,
                "restricted": restricted,
                "generation": next_state.generation,
                "memoria_dir": repo_store.dir.display().to_string(),
                "memoria_core_version": embedded_memoria_core_version(),
            })
        }
    };

    emit_output(&report, format, |v| {
        if v["mode"] == "git_native_store" {
            format!(
                "Remembered node {} at {} (memoria-core {})",
                v["node_id"],
                v["commit"].as_str().unwrap_or(""),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else if v["mode"] == "sidecar_memoria" {
            format!(
                "Remembered {} ({}) on {} in {} (memoria-core {})",
                v["id"].as_str().unwrap_or(""),
                v["title"].as_str().unwrap_or(""),
                v["source_ref"].as_str().unwrap_or("refs/decapod/writers"),
                v["sidecar_path"].as_str().unwrap_or(""),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else {
            format!(
                "Remembered {} ({}) in {} (memoria-core {})",
                v["id"].as_str().unwrap_or(""),
                v["title"].as_str().unwrap_or(""),
                v["memoria_dir"].as_str().unwrap_or(".decapod/memoria"),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        }
    })
}

fn run_recall(
    store: Option<&Path>,
    dir: Option<&Path>,
    query: &str,
    rev: &str,
    limit: usize,
    format: &str,
    ranked: bool,
) -> Result<(), DecapodError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(DecapodError::ValidationError(
            "MEMORIA_EMPTY_QUERY: search/recall query must not be empty".into(),
        ));
    }
    let effective_limit = limit.clamp(1, 256);

    let report = if let Some(store_path) = store {
        let engine = MemoriaEngine::open(store_path)
            .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_STORE_ERROR: {e}")))?;
        let raw = if ranked {
            engine
                .rank(&RankRequest {
                    revision: rev.to_string(),
                    query: trimmed.to_string(),
                    limit: effective_limit,
                    mode: SemanticMode::LocalHybrid,
                    remote_consent: false,
                    provider: None,
                    model_version: None,
                    time_from: None,
                    time_to: None,
                    labels: Vec::new(),
                    include_graph_hops: 0,
                    min_score: None,
                    fuzzy_vocab_budget: None,
                    fuzzy_candidate_budget: None,
                    denied_sources: Vec::new(),
                    filter: None,
                })
                .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_RECALL_ERROR: {e}")))?
        } else {
            engine
                .search(
                    rev,
                    Selector::Text(trimmed),
                    0,
                    &Predicate::All(Vec::new()),
                    None,
                    QueryOptions {
                        limit: Some(effective_limit),
                        after: None,
                        backlinks: false,
                    },
                )
                .map_err(|e| DecapodError::ValidationError(format!("MEMORIA_SEARCH_ERROR: {e}")))?
        };
        json!({
            "status": "ok",
            "mode": "git_native_store",
            "operation": if ranked { "recall" } else { "search" },
            "store_path": store_path.display().to_string(),
            "rev": rev,
            "query": trimmed,
            "engine": "memoria-core",
            "memoria_core_version": embedded_memoria_core_version(),
            "result": raw,
        })
    } else {
        let start = resolve_start_dir(dir)?;
        if let Some(project_root) = resolve_sidecar_project_root(&start) {
            sidecar_recall_json(&project_root, trimmed, effective_limit, ranked)?
        } else {
            let repo_store = RepoMemoriaStore::open_project(&start)?;
            let mut matches = repo_store.search_entries(trimmed)?;
            matches.truncate(effective_limit);
            let items: Vec<Value> = matches
                .iter()
                .map(|entry| {
                    json!({
                        "id": entry.id,
                        "title": entry.title,
                        "content": entry.content,
                        "provenance": entry.provenance,
                        "status": entry.status,
                        "created_at": entry.created_at,
                        "updated_at": entry.updated_at,
                    })
                })
                .collect();
            json!({
                "status": "ok",
                "mode": "repo_memoria",
                "operation": if ranked { "recall" } else { "search" },
                "memoria_dir": repo_store.dir.display().to_string(),
                "query": trimmed,
                "count": items.len(),
                "results": items,
                "memoria_core_version": embedded_memoria_core_version(),
            })
        }
    };

    emit_output(&report, format, |v| {
        if v["mode"] == "git_native_store" {
            let count = v["result"]["hits"]
                .as_array()
                .or_else(|| v["result"]["nodes"].as_array())
                .or_else(|| v["result"]["results"].as_array())
                .map(Vec::len)
                .unwrap_or(0);
            format!(
                "Memoria {} returned {} match(es) for {:?} [memoria-core {}]",
                v["operation"].as_str().unwrap_or("recall"),
                count,
                v["query"].as_str().unwrap_or(""),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else if v["mode"] == "sidecar_memoria" {
            let count = v["count"].as_u64().unwrap_or(0);
            format!(
                "Sidecar Memoria {} returned {} match(es) for {:?} (state={}, sync={}, memoria-core={})",
                v["operation"].as_str().unwrap_or("recall"),
                count,
                v["query"].as_str().unwrap_or(""),
                v["knowledge_state"].as_str().unwrap_or("unknown"),
                v["sync_state"].as_str().unwrap_or("unknown"),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        } else {
            let count = v["count"].as_u64().unwrap_or(0);
            format!(
                "Repository Memoria {} returned {} match(es) for {:?} [memoria-core {}]",
                v["operation"].as_str().unwrap_or("recall"),
                count,
                v["query"].as_str().unwrap_or(""),
                v["memoria_core_version"].as_str().unwrap_or("unknown"),
            )
        }
    })
}

fn verify_standalone_bin_outside_repo(bin_path: &Path) -> Result<PathBuf, DecapodError> {
    if !bin_path.is_absolute() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CLI_UNTRUSTED_BINARY: memoria executable '{}' must be an absolute path",
            bin_path.display()
        )));
    }
    if !bin_path.is_file() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CLI_UNAVAILABLE: memoria executable '{}' does not exist or is not a regular file",
            bin_path.display()
        )));
    }
    let canon = fs::canonicalize(bin_path).map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_CLI_UNAVAILABLE: cannot canonicalize '{}': {e}",
            bin_path.display()
        ))
    })?;
    let output = Command::new(&canon)
        .arg("discover")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            DecapodError::ValidationError(format!(
                "MEMORIA_CLI_UNAVAILABLE: failed to execute '{} discover': {e}",
                canon.display()
            ))
        })?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CLI_INCOMPATIBLE: `memoria discover` exited with {}",
            output.status
        )));
    }
    let doc: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_CLI_INCOMPATIBLE: `memoria discover` returned invalid JSON: {e}"
        ))
    })?;
    let proto_version = doc.get("version").and_then(Value::as_u64).unwrap_or(0);
    let max_dg = doc
        .get("max_datagram_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if proto_version != u64::from(MEMORIA_WIRE_VERSION) || max_dg != 256 {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CLI_INCOMPATIBLE: unexpected Memoria CLI protocol (version={proto_version}, max_datagram_bytes={max_dg})"
        )));
    }
    Ok(canon)
}

fn run_exec(store: Option<&Path>, dir: Option<&Path>, args: &[String]) -> Result<(), DecapodError> {
    if args.is_empty() {
        return Err(DecapodError::ValidationError(
            "MEMORIA_EXEC_ARGS_REQUIRED: pass arguments to forward to standalone `memoria`, e.g. `decapod memoria exec -- --version`".into(),
        ));
    }

    let start = resolve_start_dir(dir)?;
    let verified_bin = match git_in(&start, &["rev-parse", "--show-toplevel"]) {
        Ok(top) if !top.is_empty() => {
            let adapter = MemoriaCliAdapter::resolve_and_verify(Path::new(&top), None)?;
            adapter.binary.executable_path
        }
        _ => {
            let candidate = probe_standalone_memoria_bin().ok_or_else(|| {
                DecapodError::ValidationError(
                    "MEMORIA_CLI_UNAVAILABLE: standalone `memoria` executable not found on PATH (and DECAPOD_MEMORIA_BIN / MEMORIA_BIN unset). Install via `brew install decapodlabs/tap/decapod` or `cargo install memoria-ai`, or use built-in `decapod memoria {init|status|remember|recall|search}`.".into(),
                )
            })?;
            verify_standalone_bin_outside_repo(&candidate)?
        }
    };

    let mut cmd = Command::new(&verified_bin);
    if let Some(store_path) = store {
        cmd.arg("--store").arg(store_path);
    }
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let status = cmd.status().map_err(|e| {
        DecapodError::ValidationError(format!(
            "MEMORIA_CLI_EXEC_FAILED: failed to execute '{}': {e}",
            verified_bin.display()
        ))
    })?;
    if !status.success() {
        return Err(DecapodError::ValidationError(format!(
            "MEMORIA_CLI_EXIT_NONZERO: standalone `memoria` exited with {status}"
        )));
    }
    Ok(())
}

fn emit_output<F>(report: &Value, format: &str, text_fn: F) -> Result<(), DecapodError>
where
    F: FnOnce(&Value) -> String,
{
    match format {
        "json" => {
            println!(
                "{}",
                serde_json::to_string_pretty(report).map_err(std::io::Error::other)?
            );
            Ok(())
        }
        "text" => {
            println!("{}", text_fn(report));
            Ok(())
        }
        other => Err(DecapodError::ValidationError(format!(
            "Unsupported format '{other}'. Expected 'json' or 'text'."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn embedded_memoria_core_version_matches_core_info() {
        let ver = embedded_memoria_core_version();
        assert!(!ver.is_empty());
        assert_ne!(ver, "unknown");
        let info = static_embedded_memoria_info();
        assert_eq!(info.crate_name, "memoria-core");
        assert_eq!(info.crate_version, ver);
        assert_eq!(info.wire_datagram_version, 2);
        assert_eq!(info.datagram_max_bytes, 256);
        assert_eq!(info.cli_entrypoint, "decapod memoria");
    }

    #[test]
    fn system_version_json_exposes_memoria_core_version() {
        let payload = build_system_version_json();
        assert_eq!(payload["version"], migration::DECAPOD_VERSION);
        assert_eq!(
            payload["memoria_core_version"],
            embedded_memoria_core_version()
        );
        assert_eq!(payload["memoria_core"]["decapod_dependency"], false);
        assert_eq!(payload["memoria"]["cli_entrypoint"], "decapod memoria");
    }

    #[test]
    fn truncate_utf8_respects_multibyte_boundaries() {
        let text = "🦀".repeat(70); // 280 bytes
        let truncated = truncate_utf8_bytes(&text, 240);
        assert!(truncated.len() <= 240);
        assert_eq!(truncated.chars().count(), 60);
    }

    #[test]
    fn git_native_store_init_remember_recall_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let store_dir = tmp.path().join("ext-memoria");

        let init = init_git_native_store(&store_dir).unwrap();
        assert_eq!(init["status"], "ok");
        assert_eq!(init["mode"], "git_native_store");

        let short = remember_in_git_native_store(
            &store_dir,
            "Decapod ships embedded memoria-core for zero-setup Darkmatter bundles",
            Some("Embedded Memoria Architecture"),
            Some("architecture"),
            &["darkmatter".to_string(), "memoria".to_string()],
            "unit-test",
            Sensitivity::Internal,
        )
        .unwrap();
        assert_eq!(short["node_id"], 1);
        assert_eq!(short["truncated_with_auxiliary"], false);

        let long_body =
            "Long architectural note about embedded memoria-core overflow records. ".repeat(8);
        assert!(long_body.len() > 240);
        let long = remember_in_git_native_store(
            &store_dir,
            &long_body,
            None,
            None,
            &[],
            "unit-test",
            Sensitivity::Internal,
        )
        .unwrap();
        assert_eq!(long["node_id"], 2);
        assert_eq!(long["truncated_with_auxiliary"], true);

        let engine = MemoriaEngine::open(&store_dir).unwrap();
        let st = engine.status("HEAD").unwrap();
        assert_eq!(st["nodes"], 2);

        let aux = engine.read_auxiliary("HEAD", 2).unwrap().unwrap();
        assert_eq!(aux.long_body.as_deref(), Some(long_body.as_str()));

        let ranked = engine
            .rank(&RankRequest {
                revision: "HEAD".to_string(),
                query: "Darkmatter embedded memoria-core".to_string(),
                limit: 5,
                mode: SemanticMode::LocalHybrid,
                remote_consent: false,
                provider: None,
                model_version: None,
                time_from: None,
                time_to: None,
                labels: Vec::new(),
                include_graph_hops: 0,
                min_score: None,
                fuzzy_vocab_budget: None,
                fuzzy_candidate_budget: None,
                denied_sources: Vec::new(),
                filter: None,
            })
            .unwrap();
        let hits = ranked["hits"].as_array().unwrap();
        assert!(!hits.is_empty());
    }

    #[test]
    fn refuses_nested_git_store_inside_decapod_dir() {
        let tmp = TempDir::new().unwrap();
        let nested = tmp.path().join(".decapod").join("memoria");
        let err = init_git_native_store(&nested).unwrap_err();
        assert!(
            err.to_string().contains("MEMORIA_NESTED_GIT_FORBIDDEN"),
            "unexpected error: {err}"
        );
    }
}
