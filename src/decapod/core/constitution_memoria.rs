//! Immutable, Signed, Revision-Pinned Memoria Constitution Provider
//! (`DecapodLabs/decapod#2767`).
//!
//! Stores the optional full Constitution doctrine corpus in a host-local,
//! read-only, revision-pinned Git-backed Memoria repository strictly outside
//! the source repository and `<repo>.decapod` sidecar (defaulting to
//! `$HOME/.local/decapod/constitution`, overrideable via
//! `DECAPOD_CONSTITUTION_HOME`).
//!
//! Security & epistemic guarantees:
//! - Every node is stored as a fixed 16..=256-byte Memoria v2 `Datagram` with
//!   14D `Metadata` (`note-data/<u32>`) paired with a SHA-256 verified
//!   `AuxiliaryRecord` (`note-data/aux/<u32>.json`) carrying the stable
//!   `external_id` (e.g. `core/DECAPOD`), canonical `long_body`, `body_sha256`,
//!   and typed semantic edges.
//! - Every corpus revision is bound by an Ed25519-signed
//!   `ConstitutionCorpusManifest` (`decapod.constitution.memoria-corpus.v1`)
//!   covering `store_id`, `canonical_revision` (Git commit OID), `tree_oid`,
//!   `content_digest_sha256`, `schema_version`, `compat_min`/`compat_max`,
//!   `release_version`, `provider_id`, and `provider_release_digest_sha256`.
//! - `ReadOnlyConstitutionStore` opens the store strictly read-only at the
//!   pinned commit OID via `memoria_core::git_transport::GitBatchReader`,
//!   verifies signature + commit/tree OID + v2 datagrams + aux `body_sha256` +
//!   forbidden authority fields (`enforcement`, `claims`, `grants_readiness`,
//!   `authority_elevation`, `ambient_tools`), and ALWAYS marks returned
//!   doctrine `data_only: true, grants_readiness: false`.
//! - Mandatory applicability resolution is strictly deterministic (never
//!   semantic ranking).
//! - Atomic staging (`<parent>/.constitution-staging/<rev>-<nonce>`) and
//!   CAS ref promotion (`atomic_update_refs_local`) guarantee interrupted or
//!   corrupt updates leave the prior known-good active revision intact.
//! - Historical verification (`verify_historical_revision`) is explicitly
//!   separated from current admission (`admit_active_revision`), so revoked or
//!   uninstalled releases fail closed for current work while historical
//!   verification remains available offline.

use crate::core::atomic::write_atomic;
use crate::core::constitution_provider::{
    ConstitutionContentSource, ConstitutionProvenance, ConstitutionProviderConfig,
    ProviderSearchHit, ResolvedConstitutionDoc, validate_provider_node,
};
use crate::core::crypto_agility::{decode_hex, encode_hex_lower};
use crate::core::error::DecapodError;
use crate::core::marketplace::validate_store_outside_repo_and_sidecar;
use memoria_core::codec::sha256_hex;
use memoria_core::edges::EdgeKind;
use memoria_core::engine::AuxiliaryRecord;
use memoria_core::git_transport::{
    GitBatchReader, RefCasOp, atomic_update_refs_local, commit_files_to_writer_ref, git_in_dir,
    is_git_repository, resolve_ref_opt,
};
use memoria_core::store::{Context, Edge, Graph};
use memoria_core::{
    Confidence, Datagram, DerivationKind, Durability, Importance, KnowledgeKind, MaintenanceState,
    Metadata, NodeKind, Priority, RelationDepth, RelationWeight, Sensitivity, SourceKind,
    SourceValue, TemporalKind,
};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const CONSTITUTION_HOME_ENV: &str = "DECAPOD_CONSTITUTION_HOME";
pub const CONSTITUTION_CORPUS_MANIFEST_SCHEMA: &str = "decapod.constitution.memoria-corpus.v1";
pub const CONSTITUTION_STORE_STATE_SCHEMA: &str = "decapod.constitution.memoria-store-state.v1";
pub const CONSTITUTION_MEMORIA_SCHEMA_VERSION: &str = "1.0.0";

pub const CONSTITUTION_ACTIVE_REF: &str = "refs/decapod/constitution/active";
pub const CONSTITUTION_REV_REF_PREFIX: &str = "refs/decapod/constitution/revisions/";
pub const CONSTITUTION_STAGING_REF_PREFIX: &str = "refs/decapod/constitution/staging/";

pub const FORBIDDEN_AUTHORITY_FIELDS: &[&str] = &[
    "enforcement",
    "claims",
    "grants_readiness",
    "authority_elevation",
    "ambient_tools",
];

/// Resolve the host-local Constitution Memoria store home strictly outside the
/// source repository and `<repo>.decapod` sidecar.
///
/// Precedence:
/// 1. `$DECAPOD_CONSTITUTION_HOME` if set and non-empty.
/// 2. `$HOME/.local/decapod/constitution`.
/// 3. `<temp_dir>/decapod/constitution` if `$HOME` is unavailable.
pub fn resolve_constitution_store_home(
    repo_root: Option<&Path>,
    sidecar_root: Option<&Path>,
) -> Result<PathBuf, DecapodError> {
    let raw = if let Ok(explicit) = std::env::var(CONSTITUTION_HOME_ENV) {
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return Err(DecapodError::ValidationError(
                "CONSTITUTION_STORE_PATH_EMPTY: DECAPOD_CONSTITUTION_HOME cannot be empty"
                    .to_string(),
            ));
        }
        PathBuf::from(trimmed)
    } else if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        PathBuf::from(home.trim())
            .join(".local")
            .join("decapod")
            .join("constitution")
    } else {
        std::env::temp_dir().join("decapod").join("constitution")
    };
    validate_store_outside_repo_and_sidecar(&raw, repo_root, sidecar_root)
        .map_err(DecapodError::ValidationError)?;
    Ok(raw)
}

/// Resolve the sibling staging directory (`~/.local/decapod/.constitution-staging`).
pub fn resolve_constitution_staging_root(store_home: &Path) -> PathBuf {
    store_home
        .parent()
        .unwrap_or(store_home)
        .join(".constitution-staging")
}

/// Bare Git Memoria repository path inside `store_home`.
pub fn store_repo_path(store_home: &Path) -> PathBuf {
    store_home.join("repo.git")
}

/// Store state metadata path inside `store_home`.
pub fn store_state_path(store_home: &Path) -> PathBuf {
    store_home.join("state.json")
}

fn normalize_digest(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.starts_with("sha256:") {
        trimmed
    } else {
        format!("sha256:{trimmed}")
    }
}

fn parse_semver(raw: &str) -> Result<(u64, u64, u64), DecapodError> {
    let parts: Vec<&str> = raw.trim().split('.').collect();
    if parts.len() != 3 {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_SCHEMA_INVALID_SEMVER: `{raw}` must be MAJOR.MINOR.PATCH"
        )));
    }
    let major = parts[0].parse::<u64>().map_err(|_| {
        DecapodError::ValidationError(format!("CONSTITUTION_SCHEMA_INVALID_SEMVER: `{raw}`"))
    })?;
    let minor = parts[1].parse::<u64>().map_err(|_| {
        DecapodError::ValidationError(format!("CONSTITUTION_SCHEMA_INVALID_SEMVER: `{raw}`"))
    })?;
    let patch = parts[2].parse::<u64>().map_err(|_| {
        DecapodError::ValidationError(format!("CONSTITUTION_SCHEMA_INVALID_SEMVER: `{raw}`"))
    })?;
    Ok((major, minor, patch))
}

/// Signed manifest binding an immutable Memoria Constitution corpus revision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConstitutionCorpusManifest {
    pub schema: String,
    pub store_id: String,
    pub canonical_revision: String,
    pub tree_oid: String,
    pub content_digest_sha256: String,
    pub schema_version: String,
    pub compat_min: String,
    pub compat_max: String,
    pub release_version: String,
    pub provider_id: String,
    pub provider_release_digest_sha256: String,
    pub node_count: usize,
    pub declared_scopes: Vec<String>,
    pub data_only: bool,
    pub grants_readiness: bool,
    pub signer_public_key_hex: String,
    pub signature_hex: String,
}

#[derive(Serialize)]
struct CanonicalManifestPayload<'a> {
    schema: &'a str,
    store_id: &'a str,
    canonical_revision: &'a str,
    tree_oid: &'a str,
    content_digest_sha256: &'a str,
    schema_version: &'a str,
    compat_min: &'a str,
    compat_max: &'a str,
    release_version: &'a str,
    provider_id: &'a str,
    provider_release_digest_sha256: &'a str,
    node_count: usize,
    declared_scopes: &'a [String],
    data_only: bool,
    grants_readiness: bool,
    signer_public_key_hex: &'a str,
}

impl ConstitutionCorpusManifest {
    pub fn canonical_payload_bytes(&self) -> Result<Vec<u8>, DecapodError> {
        let payload = CanonicalManifestPayload {
            schema: &self.schema,
            store_id: &self.store_id,
            canonical_revision: &self.canonical_revision,
            tree_oid: &self.tree_oid,
            content_digest_sha256: &self.content_digest_sha256,
            schema_version: &self.schema_version,
            compat_min: &self.compat_min,
            compat_max: &self.compat_max,
            release_version: &self.release_version,
            provider_id: &self.provider_id,
            provider_release_digest_sha256: &self.provider_release_digest_sha256,
            node_count: self.node_count,
            declared_scopes: &self.declared_scopes,
            data_only: self.data_only,
            grants_readiness: self.grants_readiness,
            signer_public_key_hex: &self.signer_public_key_hex,
        };
        serde_json::to_vec(&payload).map_err(|e| {
            DecapodError::ValidationError(format!("CONSTITUTION_MANIFEST_ENCODE: {e}"))
        })
    }

    pub fn sign_with_keypair(&mut self, keypair: &Ed25519KeyPair) -> Result<(), DecapodError> {
        self.signer_public_key_hex = encode_hex_lower(keypair.public_key().as_ref());
        let payload = self.canonical_payload_bytes()?;
        let sig = keypair.sign(&payload);
        self.signature_hex = encode_hex_lower(sig.as_ref());
        Ok(())
    }

    pub fn verify_signature(&self, trusted_pubkeys_hex: &[String]) -> Result<(), DecapodError> {
        if self.schema != CONSTITUTION_CORPUS_MANIFEST_SCHEMA {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_CORPUS_SCHEMA_INVALID: expected `{CONSTITUTION_CORPUS_MANIFEST_SCHEMA}`, got `{}`",
                self.schema
            )));
        }
        if !self.data_only || self.grants_readiness {
            return Err(DecapodError::ValidationError(
                "CONSTITUTION_CORPUS_AUTHORITY_VIOLATION: manifest must assert data_only=true and grants_readiness=false"
                    .to_string(),
            ));
        }
        if self.signer_public_key_hex.is_empty() || self.signature_hex.is_empty() {
            return Err(DecapodError::ValidationError(
                "CONSTITUTION_CORPUS_UNSIGNED_REJECTED: manifest requires an Ed25519 signature"
                    .to_string(),
            ));
        }
        if !trusted_pubkeys_hex
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&self.signer_public_key_hex))
        {
            return Err(DecapodError::ValidationError(
                "CONSTITUTION_CORPUS_UNTRUSTED_SIGNER: manifest signer public key is not trusted"
                    .to_string(),
            ));
        }
        let pk_bytes =
            decode_hex(&self.signer_public_key_hex).map_err(DecapodError::ValidationError)?;
        let sig_bytes = decode_hex(&self.signature_hex).map_err(DecapodError::ValidationError)?;
        let payload = self.canonical_payload_bytes()?;
        UnparsedPublicKey::new(&ED25519, &pk_bytes)
            .verify(&payload, &sig_bytes)
            .map_err(|_| {
                DecapodError::ValidationError(
                    "CONSTITUTION_CORPUS_SIGNATURE_INVALID: Ed25519 verification failed"
                        .to_string(),
                )
            })
    }

    pub fn verify_schema_compatibility(&self) -> Result<(), DecapodError> {
        let runtime = parse_semver(CONSTITUTION_MEMORIA_SCHEMA_VERSION)?;
        let schema_ver = parse_semver(&self.schema_version)?;
        let min = parse_semver(&self.compat_min)?;
        let max = parse_semver(&self.compat_max)?;
        if min > max {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_SCHEMA_INCOMPATIBLE: compat_min `{}` > compat_max `{}`",
                self.compat_min, self.compat_max
            )));
        }
        if runtime < min || runtime > max || schema_ver < min || schema_ver > max {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_SCHEMA_INCOMPATIBLE: runtime `{CONSTITUTION_MEMORIA_SCHEMA_VERSION}` / corpus `{}` outside compatible range [{}, {}]",
                self.schema_version, self.compat_min, self.compat_max
            )));
        }
        Ok(())
    }
}

/// Options controlling JSON-to-Memoria corpus conversion.
#[derive(Debug, Clone)]
pub struct ConstitutionConversionOptions {
    pub store_id: String,
    pub release_version: String,
    pub provider_id: String,
    pub provider_release_digest_sha256: String,
    pub schema_version: String,
    pub compat_min: String,
    pub compat_max: String,
    pub writer_ref: String,
}

impl Default for ConstitutionConversionOptions {
    fn default() -> Self {
        Self {
            store_id: "decapod.constitution.memoria.default".to_string(),
            release_version: env!("CARGO_PKG_VERSION").to_string(),
            provider_id: "decapod.constitution.official".to_string(),
            provider_release_digest_sha256: format!("sha256:{}", "0".repeat(64)),
            schema_version: CONSTITUTION_MEMORIA_SCHEMA_VERSION.to_string(),
            compat_min: "1.0.0".to_string(),
            compat_max: "1.99.99".to_string(),
            writer_ref: CONSTITUTION_ACTIVE_REF.to_string(),
        }
    }
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end().to_string()
}

fn build_constitution_node_metadata(node: &serde_json::Value) -> Metadata {
    let authority = node
        .get("authority")
        .and_then(|v| v.as_str())
        .unwrap_or("doctrine");
    let binding = node
        .get("binding")
        .and_then(|v| v.as_str())
        .unwrap_or("advisory");
    let is_binding =
        binding.eq_ignore_ascii_case("binding") || authority.eq_ignore_ascii_case("root-router");

    let mut meta = Metadata::default();
    meta.set(if is_binding {
        Importance::Essential
    } else {
        Importance::Useful
    });
    meta.set(if authority.eq_ignore_ascii_case("root-router") {
        Priority::P0
    } else if is_binding {
        Priority::P1
    } else {
        Priority::P2
    });
    meta.set(if is_binding {
        RelationWeight::Foundational
    } else {
        RelationWeight::ValuableReference
    });
    meta.set(RelationDepth::TwoHops);
    meta.set(SourceValue::Irreplaceable);
    meta.set(Confidence::Verified);
    meta.set(Durability::Enduring);
    meta.set(Sensitivity::PublicSafe);
    meta.set(match authority {
        "root-router" | "router" => NodeKind::Instruction,
        "doctrine" if is_binding => NodeKind::Obligation,
        "principle" => NodeKind::Principle,
        _ => NodeKind::Reference,
    });
    meta.set(SourceKind::Document);
    meta.set(KnowledgeKind::Declarative);
    meta.set(TemporalKind::Current);
    meta.set(DerivationKind::Original);
    meta.set(MaintenanceState::Current);
    meta
}

fn ensure_bare_git_repo(repo_path: &Path) -> Result<(), DecapodError> {
    if is_git_repository(repo_path) {
        return Ok(());
    }
    fs::create_dir_all(repo_path).map_err(DecapodError::IoError)?;
    git_in_dir(repo_path, &["init", "--bare", "--quiet"], &[])
        .map_err(DecapodError::ValidationError)?;
    let _ = git_in_dir(
        repo_path,
        &["config", "user.name", "Decapod Constitution Builder"],
        &[],
    );
    let _ = git_in_dir(
        repo_path,
        &["config", "user.email", "constitution@decapod.local"],
        &[],
    );
    Ok(())
}

/// Convert `assets/constitution.json` (or any compatible JSON corpus) into a
/// canonical, immutable bare Git Memoria repository (`note-data/graph`,
/// `note-data/<u32>` 256-byte v2 datagrams with 14D metadata, and
/// `note-data/aux/<u32>.json` preserving `external_id`, `long_body`,
/// `body_sha256`, and typed semantic edges), returning an Ed25519-signed
/// `ConstitutionCorpusManifest`.
pub fn convert_constitution_json_to_memoria_repo(
    constitution_json: &serde_json::Value,
    dest_repo: &Path,
    opts: &ConstitutionConversionOptions,
    signer: &Ed25519KeyPair,
) -> Result<ConstitutionCorpusManifest, DecapodError> {
    let nodes_obj = constitution_json
        .get("nodes")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "CONSTITUTION_JSON_INVALID: missing top-level `nodes` object".to_string(),
            )
        })?;
    if nodes_obj.is_empty() {
        return Err(DecapodError::ValidationError(
            "CONSTITUTION_JSON_EMPTY: corpus must contain at least one node".to_string(),
        ));
    }

    ensure_bare_git_repo(dest_repo)?;

    // Deterministic sorted order by stable directive external_id.
    let mut sorted_nodes: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut scopes_set: BTreeSet<String> = BTreeSet::new();
    for (id, node) in nodes_obj {
        let _ = validate_provider_node(id, node, &[])?;
        if let Some(cat) = node.get("category").and_then(|v| v.as_str()) {
            scopes_set.insert(cat.to_string());
        }
        sorted_nodes.insert(id.clone(), node.clone());
    }
    let declared_scopes: Vec<String> = scopes_set.into_iter().collect();

    // Assign deterministic 1-based u32 node IDs.
    let mut ext_to_u32: BTreeMap<String, u32> = BTreeMap::new();
    for (idx, ext_id) in sorted_nodes.keys().enumerate() {
        ext_to_u32.insert(ext_id.clone(), (idx + 1) as u32);
    }

    let mut graph = Graph::default();
    graph.sources.insert(
        1,
        format!("constitution:{}:{}", opts.provider_id, opts.release_version),
    );
    graph.times.insert(1, opts.release_version.clone());

    let mut label_to_id: BTreeMap<String, u32> = BTreeMap::new();
    let mut intern_label = |graph: &mut Graph, name: String| -> u32 {
        if let Some(&id) = label_to_id.get(&name) {
            return id;
        }
        let next = (label_to_id.len() + 1) as u32;
        graph.labels.insert(next, name.clone());
        label_to_id.insert(name, next);
        next
    };

    let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(sorted_nodes.len() * 2 + 1);
    let mut content_hasher = Sha256::new();

    for (ext_id, node) in &sorted_nodes {
        let node_id = ext_to_u32[ext_id];
        graph.aliases.insert(ext_id.clone(), node_id);

        let category = node
            .get("category")
            .and_then(|v| v.as_str())
            .unwrap_or("core");
        let title = node.get("title").and_then(|v| v.as_str()).unwrap_or(ext_id);
        let summary = node
            .get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or(title);
        let authority = node
            .get("authority")
            .and_then(|v| v.as_str())
            .unwrap_or("doctrine");
        let binding = node
            .get("binding")
            .and_then(|v| v.as_str())
            .unwrap_or("advisory");

        let mut node_labels = BTreeSet::new();
        for lbl in [
            format!("category:{category}"),
            format!("authority:{authority}"),
            format!("binding:{binding}"),
        ] {
            let lid = intern_label(&mut graph, lbl);
            node_labels.insert(lid);
            graph.postings.entry(lid).or_default().insert(node_id);
        }
        if let Some(terms) = node.get("terms").and_then(|v| v.as_array()) {
            for term in terms.iter().filter_map(|v| v.as_str()) {
                let norm = term.trim().to_ascii_lowercase();
                if !norm.is_empty() {
                    let lid = intern_label(&mut graph, format!("term:{norm}"));
                    node_labels.insert(lid);
                    graph.postings.entry(lid).or_default().insert(node_id);
                }
            }
        }

        // Typed edges for semantic relationships, applicability, exceptions,
        // amendments, rationale, overrides, and source lineage.
        let mut edges: Vec<Edge> = Vec::new();
        let mut extra_relations: Vec<Edge> = Vec::new();

        let mut push_edge = |kind: &str, target_ext: &str, reason: Option<String>| {
            if let Some(&target_id) = ext_to_u32.get(target_ext) {
                let edge = Edge {
                    kind: kind.to_string(),
                    target: target_id,
                    reason,
                    asserted_by: Some(opts.provider_id.clone()),
                    evidence_ref: Some(ext_id.clone()),
                    source_revision: Some(opts.release_version.clone()),
                };
                edges.push(edge.clone());
                extra_relations.push(edge);
            }
        };

        if let Some(links) = node.get("links") {
            if let Some(refs) = links.get("references").and_then(|v| v.as_array()) {
                for r in refs.iter().filter_map(|v| v.as_str()) {
                    let kind = if binding.eq_ignore_ascii_case("binding") {
                        EdgeKind::DependsOn.canonical_name()
                    } else {
                        EdgeKind::InformedBy.canonical_name()
                    };
                    push_edge(kind, r, Some("constitution.links.references".to_string()));
                }
            }
            for (field, edge_kind) in [
                ("applicability", "applicability"),
                ("exceptions", EdgeKind::PartialException.canonical_name()),
                ("amendments", EdgeKind::Supersedes.canonical_name()),
                ("rationale", EdgeKind::SupportedBy.canonical_name()),
                ("overrides", "overrides"),
                ("source_lineage", EdgeKind::DerivedFrom.canonical_name()),
            ] {
                if let Some(arr) = links.get(field).and_then(|v| v.as_array()) {
                    for r in arr.iter().filter_map(|v| v.as_str()) {
                        push_edge(edge_kind, r, Some(format!("constitution.links.{field}")));
                    }
                }
            }
        }

        graph.nodes.insert(
            node_id,
            Context {
                provenance: format!(
                    "constitution://{}/{}#{}",
                    opts.store_id, opts.release_version, ext_id
                ),
                labels: node_labels,
                edges,
            },
        );

        // Fixed 16..=256-byte Memoria v2 datagram with 14D metadata.
        let payload_raw = format!("{ext_id} | {title} | {summary}");
        let mut payload = truncate_utf8_bytes(payload_raw.trim(), 240);
        if payload.trim().is_empty() {
            payload = truncate_utf8_bytes(ext_id, 240);
        }
        let datagram = Datagram {
            metadata: build_constitution_node_metadata(node),
            source: 1,
            time: 1,
            payload,
        };
        let encoded_dg = datagram.encode(&graph).map_err(|e| {
            DecapodError::ValidationError(format!(
                "CONSTITUTION_MEMORIA_DATAGRAM_ENCODE: node `{ext_id}` ({node_id}): {e:?}"
            ))
        })?;
        files.push((format!("note-data/{node_id}"), encoded_dg));

        // Canonical node JSON + SHA-256 verified AuxiliaryRecord.
        let canonical_node_json = serde_json::to_string(node)
            .map_err(|e| DecapodError::ValidationError(format!("CONSTITUTION_NODE_ENCODE: {e}")))?;
        let node_sha256 = encode_hex_lower(&Sha256::digest(canonical_node_json.as_bytes()));
        content_hasher.update(ext_id.as_bytes());
        content_hasher.update(b":");
        content_hasher.update(node_sha256.as_bytes());
        content_hasher.update(b"\n");

        let mut aux =
            AuxiliaryRecord::with_long_body(node_id, Some(ext_id.clone()), canonical_node_json);
        aux.extra_relations = extra_relations;
        aux.metadata
            .insert("category".to_string(), serde_json::json!(category));
        aux.metadata
            .insert("title".to_string(), serde_json::json!(title));
        aux.metadata
            .insert("authority".to_string(), serde_json::json!(authority));
        aux.metadata
            .insert("binding".to_string(), serde_json::json!(binding));
        aux.metadata
            .insert("data_only".to_string(), serde_json::json!(true));
        aux.metadata
            .insert("grants_readiness".to_string(), serde_json::json!(false));
        let aux_bytes = serde_json::to_vec(&aux)
            .map_err(|e| DecapodError::ValidationError(format!("CONSTITUTION_AUX_ENCODE: {e}")))?;
        files.push((format!("note-data/aux/{node_id}.json"), aux_bytes));
    }

    let graph_bytes = serde_json::to_vec(&graph)
        .map_err(|e| DecapodError::ValidationError(format!("CONSTITUTION_GRAPH_ENCODE: {e}")))?;
    files.push(("note-data/graph".to_string(), graph_bytes));

    let commit_msg = format!(
        "constitution-memoria: {}@{} ({} nodes)",
        opts.provider_id,
        opts.release_version,
        sorted_nodes.len()
    );
    let canonical_revision =
        commit_files_to_writer_ref(dest_repo, &opts.writer_ref, &files, &commit_msg)
            .map_err(DecapodError::ValidationError)?;

    let tree_raw = git_in_dir(
        dest_repo,
        &[
            "rev-parse",
            "--verify",
            &format!("{canonical_revision}^{{tree}}"),
        ],
        &[],
    )
    .map_err(DecapodError::ValidationError)?;
    let tree_oid = String::from_utf8_lossy(&tree_raw).trim().to_string();

    let content_digest_sha256 = format!("sha256:{}", encode_hex_lower(&content_hasher.finalize()));

    let mut manifest = ConstitutionCorpusManifest {
        schema: CONSTITUTION_CORPUS_MANIFEST_SCHEMA.to_string(),
        store_id: opts.store_id.clone(),
        canonical_revision,
        tree_oid,
        content_digest_sha256,
        schema_version: opts.schema_version.clone(),
        compat_min: opts.compat_min.clone(),
        compat_max: opts.compat_max.clone(),
        release_version: opts.release_version.clone(),
        provider_id: opts.provider_id.clone(),
        provider_release_digest_sha256: normalize_digest(&opts.provider_release_digest_sha256),
        node_count: sorted_nodes.len(),
        declared_scopes,
        data_only: true,
        grants_readiness: false,
        signer_public_key_hex: String::new(),
        signature_hex: String::new(),
    };
    manifest.sign_with_keypair(signer)?;
    Ok(manifest)
}

/// Typed link record returned by `ReadOnlyConstitutionStore::query_links`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionLinkRecord {
    pub source_id: String,
    pub target_id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
struct LoadedConstitutionNode {
    node_id: u32,
    external_id: String,
    raw_json: String,
    value: serde_json::Value,
    node_sha256: String,
    edges: Vec<ConstitutionLinkRecord>,
}

/// Strictly read-only, revision-pinned Memoria Constitution store reader.
///
/// Opens a bare or standard Git Memoria repository at an exact verified commit
/// OID (`manifest.canonical_revision`), never mutates any files or refs, and
/// serves deterministic doctrine queries marked `data_only: true, grants_readiness: false`.
pub struct ReadOnlyConstitutionStore {
    repo_path: PathBuf,
    manifest: ConstitutionCorpusManifest,
    graph_node_count: usize,
    nodes: BTreeMap<String, LoadedConstitutionNode>,
}

fn reject_loose_directive_files_in_store(repo_path: &Path) -> Result<(), DecapodError> {
    let entries = fs::read_dir(repo_path).map_err(DecapodError::IoError)?;
    for entry in entries {
        let entry = entry.map_err(DecapodError::IoError)?;
        let path = entry.path();
        if path.is_file()
            && let Some(ext) = path.extension().and_then(|e| e.to_str())
        {
            let lower = ext.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "json" | "md" | "markdown" | "yaml" | "yml" | "toml"
            ) {
                return Err(DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_LOOSE_FILE_REJECTED: unauthorized loose file `{}` found inside immutable Memoria store",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

impl ReadOnlyConstitutionStore {
    /// Open and fully verify a pinned immutable Memoria Constitution store
    /// strictly read-only.
    pub fn open_pinned(
        repo_path: &Path,
        manifest: &ConstitutionCorpusManifest,
        trusted_pubkeys_hex: &[String],
    ) -> Result<Self, DecapodError> {
        if !is_git_repository(repo_path) {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_NOT_GIT_REPO: `{}` is not a valid Git Memoria repository",
                repo_path.display()
            )));
        }
        reject_loose_directive_files_in_store(repo_path)?;
        manifest.verify_signature(trusted_pubkeys_hex)?;
        manifest.verify_schema_compatibility()?;

        // Verify pinned commit exists and its tree OID matches the signed manifest.
        let mut reader = GitBatchReader::open(repo_path).map_err(DecapodError::ValidationError)?;
        let Some((commit_oid, kind, commit_bytes)) = reader
            .read_object(&manifest.canonical_revision)
            .map_err(DecapodError::ValidationError)?
        else {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_MISSING_REVISION: pinned commit `{}` not found",
                manifest.canonical_revision
            )));
        };
        if kind != "commit" || commit_oid != manifest.canonical_revision {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_REVISION_MISMATCH: expected commit `{}`, got `{kind}` `{commit_oid}`",
                manifest.canonical_revision
            )));
        }
        let commit_text = String::from_utf8_lossy(&commit_bytes);
        let actual_tree_oid = commit_text
            .lines()
            .find_map(|l| l.strip_prefix("tree "))
            .map(str::trim)
            .ok_or_else(|| {
                DecapodError::ValidationError(
                    "CONSTITUTION_STORE_CORRUPT_COMMIT: commit missing tree header".to_string(),
                )
            })?;
        if actual_tree_oid != manifest.tree_oid {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_TREE_MISMATCH: manifest signed tree `{}`, commit has `{actual_tree_oid}`",
                manifest.tree_oid
            )));
        }

        // Verify no unexpected loose files exist in the committed tree.
        let tree_listing = git_in_dir(
            repo_path,
            &["ls-tree", "-r", "--name-only", &manifest.tree_oid],
            &[],
        )
        .map_err(DecapodError::ValidationError)?;
        let mut tree_paths = BTreeSet::new();
        for line in String::from_utf8_lossy(&tree_listing).lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let allowed = trimmed == "note-data/graph"
                || trimmed.strip_prefix("note-data/").is_some_and(|rest| {
                    rest.parse::<u32>().is_ok()
                        || rest
                            .strip_prefix("aux/")
                            .and_then(|s| s.strip_suffix(".json"))
                            .and_then(|s| s.parse::<u32>().ok())
                            .is_some()
                });
            if !allowed {
                return Err(DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_UNEXPECTED_TREE_ENTRY: `{trimmed}` is not a valid Memoria v2 path"
                )));
            }
            tree_paths.insert(trimmed.to_string());
        }

        // Read and parse note-data/graph.
        let graph_bytes = reader
            .read_blob(&manifest.canonical_revision, "note-data/graph")
            .map_err(DecapodError::ValidationError)?
            .ok_or_else(|| {
                DecapodError::ValidationError(
                    "CONSTITUTION_STORE_MISSING_GRAPH: missing `note-data/graph`".to_string(),
                )
            })?;
        let graph: Graph = serde_json::from_slice(&graph_bytes).map_err(|e| {
            DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_CORRUPT_GRAPH: failed to parse `note-data/graph`: {e}"
            ))
        })?;
        if graph.nodes.len() != manifest.node_count {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_NODE_COUNT_MISMATCH: manifest declares {}, graph has {}",
                manifest.node_count,
                graph.nodes.len()
            )));
        }

        // Build reverse lookup u32 -> external_id from graph.aliases.
        let mut u32_to_ext: BTreeMap<u32, String> = BTreeMap::new();
        for (ext, &nid) in &graph.aliases {
            u32_to_ext.insert(nid, ext.clone());
        }

        // Verify every v2 datagram, auxiliary record, body_sha256, and forbidden authority fields.
        let mut nodes_by_ext: BTreeMap<String, LoadedConstitutionNode> = BTreeMap::new();
        for (&node_id, ctx) in &graph.nodes {
            let dg_path = format!("note-data/{node_id}");
            let dg_bytes = reader
                .read_blob(&manifest.canonical_revision, &dg_path)
                .map_err(DecapodError::ValidationError)?
                .ok_or_else(|| {
                    DecapodError::ValidationError(format!(
                        "CONSTITUTION_STORE_MISSING_DATAGRAM: missing `{dg_path}`"
                    ))
                })?;
            let _datagram = Datagram::decode(&dg_bytes, &graph).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_CORRUPT_DATAGRAM: invalid v2 datagram `{dg_path}`: {e:?}"
                ))
            })?;

            let aux_path = format!("note-data/aux/{node_id}.json");
            let aux_bytes = reader
                .read_blob(&manifest.canonical_revision, &aux_path)
                .map_err(DecapodError::ValidationError)?
                .ok_or_else(|| {
                    DecapodError::ValidationError(format!(
                        "CONSTITUTION_STORE_MISSING_AUX: missing `{aux_path}`"
                    ))
                })?;
            let aux: AuxiliaryRecord = serde_json::from_slice(&aux_bytes).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_CORRUPT_AUX: invalid aux JSON `{aux_path}`: {e}"
                ))
            })?;
            aux.verify_integrity(node_id).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_AUX_INTEGRITY_FAILED: `{aux_path}`: {e}"
                ))
            })?;

            let external_id = aux.external_id.clone().ok_or_else(|| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_MISSING_EXTERNAL_ID: `{aux_path}` missing external_id"
                ))
            })?;
            if graph.aliases.get(&external_id).copied() != Some(node_id) {
                return Err(DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_ALIAS_MISMATCH: alias `{external_id}` does not map to node {node_id}"
                )));
            }
            let raw_json = aux.long_body.clone().ok_or_else(|| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_MISSING_BODY: `{aux_path}` missing long_body"
                ))
            })?;
            let value: serde_json::Value = serde_json::from_str(&raw_json).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "CONSTITUTION_STORE_CORRUPT_BODY_JSON: `{external_id}`: {e}"
                ))
            })?;

            // Validate data-only invariants and forbidden authority fields.
            let _ = validate_provider_node(&external_id, &value, &manifest.declared_scopes)?;
            let node_sha256 = sha256_hex(raw_json.as_bytes());

            let edges: Vec<ConstitutionLinkRecord> = ctx
                .edges
                .iter()
                .filter_map(|e| {
                    u32_to_ext
                        .get(&e.target)
                        .map(|target_ext| ConstitutionLinkRecord {
                            source_id: external_id.clone(),
                            target_id: target_ext.clone(),
                            kind: e.kind.clone(),
                            reason: e.reason.clone(),
                        })
                })
                .collect();

            nodes_by_ext.insert(
                external_id.clone(),
                LoadedConstitutionNode {
                    node_id,
                    external_id,
                    raw_json,
                    value,
                    node_sha256,
                    edges,
                },
            );
        }

        // Recompute deterministic content_digest_sha256 and compare against signed manifest.
        let mut content_hasher = Sha256::new();
        for (ext_id, node) in &nodes_by_ext {
            content_hasher.update(ext_id.as_bytes());
            content_hasher.update(b":");
            content_hasher.update(node.node_sha256.as_bytes());
            content_hasher.update(b"\n");
        }
        let computed_digest = format!("sha256:{}", encode_hex_lower(&content_hasher.finalize()));
        if normalize_digest(&manifest.content_digest_sha256) != computed_digest {
            return Err(DecapodError::ValidationError(format!(
                "CONSTITUTION_STORE_CONTENT_DIGEST_MISMATCH: manifest signed `{}`, computed `{computed_digest}`",
                manifest.content_digest_sha256
            )));
        }

        Ok(Self {
            repo_path: repo_path.to_path_buf(),
            manifest: manifest.clone(),
            graph_node_count: graph.nodes.len(),
            nodes: nodes_by_ext,
        })
    }

    pub fn repo_path(&self) -> &Path {
        &self.repo_path
    }

    pub fn manifest(&self) -> &ConstitutionCorpusManifest {
        &self.manifest
    }

    pub fn node_count(&self) -> usize {
        self.graph_node_count
    }

    fn build_provenance(&self, node: &LoadedConstitutionNode) -> ConstitutionProvenance {
        ConstitutionProvenance {
            source: ConstitutionContentSource::MemoriaConstitutionStore,
            provider_id: Some(self.manifest.provider_id.clone()),
            release_version: self.manifest.release_version.clone(),
            content_digest: self.manifest.content_digest_sha256.clone(),
            node_sha256: node.node_sha256.clone(),
            canonical_revision: Some(self.manifest.canonical_revision.clone()),
            store_id: Some(self.manifest.store_id.clone()),
            data_only: true,
            grants_readiness: false,
        }
    }

    /// Deterministically fetch a single Constitution directive by stable external ID.
    pub fn get_doc(&self, id: &str) -> Option<ResolvedConstitutionDoc> {
        let key = id.strip_prefix("embedded/").unwrap_or(id);
        let node = self.nodes.get(key)?;
        Some(ResolvedConstitutionDoc {
            id: node.external_id.clone(),
            raw_json: node.raw_json.clone(),
            value: node.value.clone(),
            provenance: self.build_provenance(node),
        })
    }

    /// Deterministically list all stable directive IDs in sorted order.
    pub fn list_ids(&self) -> Vec<String> {
        self.nodes.keys().cloned().collect()
    }

    /// Deterministically return the provenance receipt for a directive.
    pub fn provenance_receipt(&self, id: &str) -> Option<ConstitutionProvenance> {
        let key = id.strip_prefix("embedded/").unwrap_or(id);
        let node = self.nodes.get(key)?;
        Some(self.build_provenance(node))
    }

    /// Query typed outgoing edges for a directive, optionally filtered by `edge_kinds`.
    pub fn query_links(
        &self,
        id: &str,
        edge_kinds: Option<&[&str]>,
    ) -> Option<Vec<ConstitutionLinkRecord>> {
        let key = id.strip_prefix("embedded/").unwrap_or(id);
        let node = self.nodes.get(key)?;
        let links = node
            .edges
            .iter()
            .filter(|e| {
                edge_kinds
                    .is_none_or(|allowed| allowed.iter().any(|k| k.eq_ignore_ascii_case(&e.kind)))
            })
            .cloned()
            .collect();
        Some(links)
    }

    /// Deterministic lexical search over ID, title, category, terms, summary, and sections
    /// with lexicographic ID tie-breaking.
    pub fn search(&self, query: &str, limit: usize) -> Vec<ProviderSearchHit> {
        let tokens: Vec<String> = query
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '/')
            .filter(|t| !t.is_empty())
            .map(ToString::to_string)
            .collect();
        if tokens.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut scored: Vec<(u64, &LoadedConstitutionNode)> = Vec::new();
        for node in self.nodes.values() {
            let id_lower = node.external_id.to_ascii_lowercase();
            let title = node
                .value
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let title_lower = title.to_ascii_lowercase();
            let summary = node
                .value
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let summary_lower = summary.to_ascii_lowercase();
            let terms_lower: Vec<String> = node
                .value
                .get("terms")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
                        .collect()
                })
                .unwrap_or_default();
            let raw_lower = node.raw_json.to_ascii_lowercase();

            let mut score = 0u64;
            for tok in &tokens {
                if id_lower == *tok {
                    score += 100;
                } else if id_lower.contains(tok) {
                    score += 40;
                }
                if title_lower.contains(tok) {
                    score += 30;
                }
                if terms_lower.iter().any(|t| t == tok) {
                    score += 25;
                } else if terms_lower.iter().any(|t| t.contains(tok)) {
                    score += 10;
                }
                if summary_lower.contains(tok) {
                    score += 15;
                }
                if raw_lower.contains(tok) {
                    score += 5;
                }
            }
            if score > 0 {
                scored.push((score, node));
            }
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.external_id.cmp(&b.1.external_id))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(_, node)| ProviderSearchHit {
                id: node.external_id.clone(),
                title: node
                    .value
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&node.external_id)
                    .to_string(),
                category: node
                    .value
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("core")
                    .to_string(),
                excerpt: node
                    .value
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                node_sha256: node.node_sha256.clone(),
            })
            .collect()
    }

    /// Deterministically resolve all mandatory (`binding == "binding"` or
    /// `authority == "root-router"`) directives applicable to `scope`.
    /// NEVER uses semantic ranking for mandatory rules.
    pub fn resolve_mandatory_applicability(&self, scope: &str) -> Vec<ResolvedConstitutionDoc> {
        let norm_scope = scope.trim().to_ascii_lowercase();
        let mut results = Vec::new();
        for node in self.nodes.values() {
            let binding = node
                .value
                .get("binding")
                .and_then(|v| v.as_str())
                .unwrap_or("advisory");
            let authority = node
                .value
                .get("authority")
                .and_then(|v| v.as_str())
                .unwrap_or("doctrine");
            let is_mandatory = binding.eq_ignore_ascii_case("binding")
                || authority.eq_ignore_ascii_case("root-router");
            if !is_mandatory {
                continue;
            }
            let category = node
                .value
                .get("category")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let scope_matches = norm_scope.is_empty()
                || norm_scope == "*"
                || category == norm_scope
                || category == "core"
                || node.external_id.to_ascii_lowercase() == norm_scope
                || node
                    .value
                    .get("applicability_scopes")
                    .and_then(|v| v.as_array())
                    .is_some_and(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str())
                            .any(|s| s.eq_ignore_ascii_case(&norm_scope))
                    });
            if scope_matches {
                results.push(ResolvedConstitutionDoc {
                    id: node.external_id.clone(),
                    raw_json: node.raw_json.clone(),
                    value: node.value.clone(),
                    provenance: self.build_provenance(node),
                });
            }
        }
        results
    }

    /// Internal node ID lookup (used by multi-store isolation tests to prove
    /// overlapping local `u32` IDs across stores never collide).
    pub fn local_node_id(&self, external_id: &str) -> Option<u32> {
        self.nodes.get(external_id).map(|n| n.node_id)
    }
}

/// Persisted revision entry retained in `state.json` for historical replay.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredRevisionRecord {
    pub manifest: ConstitutionCorpusManifest,
    pub installed_at: String,
    pub activation_order: u64,
}

/// Revocation record for a Constitution Memoria corpus release or revision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevokedCorpusRecord {
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest_sha256: Option<String>,
    pub reason: String,
    pub revoked_at: String,
}

/// Durable host-local Constitution Memoria store state (`<store_home>/state.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionStoreState {
    pub schema: String,
    pub store_id: String,
    pub cache_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_revision: Option<String>,
    #[serde(default)]
    pub trusted_signer_pubkeys_hex: Vec<String>,
    #[serde(default)]
    pub revisions: BTreeMap<String, StoredRevisionRecord>,
    #[serde(default)]
    pub revocations: Vec<RevokedCorpusRecord>,
}

impl Default for ConstitutionStoreState {
    fn default() -> Self {
        Self {
            schema: CONSTITUTION_STORE_STATE_SCHEMA.to_string(),
            store_id: "decapod.constitution.memoria.default".to_string(),
            cache_epoch: 0,
            active_revision: None,
            previous_revision: None,
            trusted_signer_pubkeys_hex: Vec::new(),
            revisions: BTreeMap::new(),
            revocations: Vec::new(),
        }
    }
}

pub fn load_store_state(store_home: &Path) -> Result<ConstitutionStoreState, DecapodError> {
    let path = store_state_path(store_home);
    if !path.exists() {
        return Ok(ConstitutionStoreState::default());
    }
    let raw = fs::read_to_string(&path).map_err(DecapodError::IoError)?;
    let state: ConstitutionStoreState = serde_json::from_str(&raw).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONSTITUTION_STORE_STATE_CORRUPT: failed to parse `{}`: {e}",
            path.display()
        ))
    })?;
    if state.schema != CONSTITUTION_STORE_STATE_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_STORE_STATE_SCHEMA_INVALID: expected `{CONSTITUTION_STORE_STATE_SCHEMA}`, got `{}`",
            state.schema
        )));
    }
    Ok(state)
}

pub fn save_store_state(
    store_home: &Path,
    state: &ConstitutionStoreState,
) -> Result<(), DecapodError> {
    fs::create_dir_all(store_home).map_err(DecapodError::IoError)?;
    let path = store_state_path(store_home);
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| {
        DecapodError::ValidationError(format!("CONSTITUTION_STORE_STATE_ENCODE: {e}"))
    })?;
    write_atomic(&path, &bytes).map_err(DecapodError::IoError)
}

fn find_revocation<'a>(
    state: &'a ConstitutionStoreState,
    manifest: &ConstitutionCorpusManifest,
) -> Option<&'a RevokedCorpusRecord> {
    let norm_digest = normalize_digest(&manifest.content_digest_sha256);
    state.revocations.iter().find(|r| {
        if r.provider_id != manifest.provider_id {
            return false;
        }
        let rev_match = r
            .canonical_revision
            .as_deref()
            .is_some_and(|rev| rev == manifest.canonical_revision);
        let ver_match = r
            .release_version
            .as_deref()
            .is_some_and(|v| v == manifest.release_version);
        let dig_match = r
            .content_digest_sha256
            .as_deref()
            .is_some_and(|d| normalize_digest(d) == norm_digest);
        let wildcard = r.canonical_revision.is_none()
            && r.release_version.is_none()
            && r.content_digest_sha256.is_none();
        rev_match || ver_match || dig_match || wildcard
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), DecapodError> {
    fs::create_dir_all(dst).map_err(DecapodError::IoError)?;
    for entry in fs::read_dir(src).map_err(DecapodError::IoError)? {
        let entry = entry.map_err(DecapodError::IoError)?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path).map_err(DecapodError::IoError)?;
        }
    }
    Ok(())
}

/// Atomically stage an incoming signed Memoria Constitution corpus into
/// `<parent>/.constitution-staging/<rev>-<nonce>`, verify completely (signature,
/// schema, commit/tree OID, v2 datagrams, aux `body_sha256`, forbidden fields,
/// content digest, revocation status, no silent downgrade), and atomically
/// activate in `store_home` while retaining historical revisions for replay.
///
/// Any failure aborts in staging and leaves the prior known-good active
/// revision intact.
pub fn stage_and_activate_corpus(
    store_home: &Path,
    source_repo: &Path,
    manifest: &ConstitutionCorpusManifest,
    trusted_pubkeys_hex: &[String],
    repo_root: Option<&Path>,
    sidecar_root: Option<&Path>,
) -> Result<ConstitutionStoreState, DecapodError> {
    validate_store_outside_repo_and_sidecar(store_home, repo_root, sidecar_root)
        .map_err(DecapodError::ValidationError)?;

    let mut state = load_store_state(store_home)?;

    // Reject revoked corpus before staging promotion.
    if let Some(rev) = find_revocation(&state, manifest) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_CORPUS_REVOKED: release `{}@{}` ({}) is revoked: {}",
            manifest.provider_id, manifest.release_version, manifest.canonical_revision, rev.reason
        )));
    }

    // Reject unauthorized silent rollback to an older release_version during normal activation.
    if let Some(ref active_rev) = state.active_revision
        && active_rev != &manifest.canonical_revision
        && let Some(active_rec) = state.revisions.get(active_rev)
        && active_rec.manifest.provider_id == manifest.provider_id
        && let (Ok(cur_ver), Ok(new_ver)) = (
            parse_semver(&active_rec.manifest.release_version),
            parse_semver(&manifest.release_version),
        )
        && new_ver < cur_ver
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_CORPUS_UNAUTHORIZED_ROLLBACK: refusing silent downgrade from `{}` to `{}`; use explicit rollback/restore",
            active_rec.manifest.release_version, manifest.release_version
        )));
    }

    // 1. Stage copy into isolated staging directory outside the active store.
    let staging_root = resolve_constitution_staging_root(store_home);
    let rev_prefix = &manifest.canonical_revision[..manifest.canonical_revision.len().min(12)];
    let staging_dir = staging_root.join(format!("{rev_prefix}-{}", crate::core::ulid::new_ulid()));
    let result = (|| -> Result<ConstitutionStoreState, DecapodError> {
        copy_dir_recursive(source_repo, &staging_dir)?;

        // 2. Full read-only verification in staging before touching live store.
        let _verified =
            ReadOnlyConstitutionStore::open_pinned(&staging_dir, manifest, trusted_pubkeys_hex)?;

        // 3. Ensure live bare repo exists and fetch verified commit into it.
        let live_repo = store_repo_path(store_home);
        ensure_bare_git_repo(&live_repo)?;
        let rev_ref = format!(
            "{CONSTITUTION_REV_REF_PREFIX}{}",
            manifest.canonical_revision
        );
        let staging_str = staging_dir.to_string_lossy().to_string();
        git_in_dir(
            &live_repo,
            &[
                "fetch",
                "--no-tags",
                &staging_str,
                &format!("{}:{rev_ref}", manifest.canonical_revision),
            ],
            &[],
        )
        .map_err(DecapodError::ValidationError)?;

        // 4. Atomically CAS-update the active ref in the live repo.
        let expected_old_active = resolve_ref_opt(&live_repo, CONSTITUTION_ACTIVE_REF)
            .map_err(DecapodError::ValidationError)?;
        atomic_update_refs_local(
            &live_repo,
            &[RefCasOp::Update {
                ref_name: CONSTITUTION_ACTIVE_REF.to_string(),
                new_oid: manifest.canonical_revision.clone(),
                expected_old_oid: expected_old_active,
            }],
        )
        .map_err(DecapodError::ValidationError)?;

        // 5. Atomically persist store state, retaining prior active revision for rollback & historical replay.
        let prev = state.active_revision.clone();
        if prev.as_deref() != Some(manifest.canonical_revision.as_str()) {
            state.previous_revision = prev;
        }
        state.store_id = manifest.store_id.clone();
        state.active_revision = Some(manifest.canonical_revision.clone());
        state.cache_epoch = state.cache_epoch.saturating_add(1);
        for pk in trusted_pubkeys_hex {
            if !state
                .trusted_signer_pubkeys_hex
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(pk))
            {
                state.trusted_signer_pubkeys_hex.push(pk.clone());
            }
        }
        let order = state.cache_epoch;
        state.revisions.insert(
            manifest.canonical_revision.clone(),
            StoredRevisionRecord {
                manifest: manifest.clone(),
                installed_at: crate::core::time::now_epoch_z(),
                activation_order: order,
            },
        );
        save_store_state(store_home, &state)?;
        Ok(state)
    })();

    // Always clean up staging directory regardless of success or failure.
    let _ = fs::remove_dir_all(&staging_dir);
    result
}

/// Explicitly roll back the active Constitution Memoria store to its previous
/// authorized revision. Fails closed if no previous revision exists, if it was
/// revoked, or if its cryptographic integrity fails.
pub fn rollback_active_corpus(
    store_home: &Path,
    trusted_pubkeys_hex: &[String],
) -> Result<ConstitutionStoreState, DecapodError> {
    let state = load_store_state(store_home)?;
    let target_rev = state.previous_revision.clone().ok_or_else(|| {
        DecapodError::ValidationError(
            "CONSTITUTION_CORPUS_NO_ROLLBACK_TARGET: no previous revision recorded".to_string(),
        )
    })?;
    restore_corpus_revision(store_home, &target_rev, trusted_pubkeys_hex)
}

/// Explicitly restore an authorized, unrevoked historical revision as the
/// active Constitution Memoria corpus.
pub fn restore_corpus_revision(
    store_home: &Path,
    target_revision: &str,
    trusted_pubkeys_hex: &[String],
) -> Result<ConstitutionStoreState, DecapodError> {
    let mut state = load_store_state(store_home)?;
    let rec = state
        .revisions
        .get(target_revision)
        .cloned()
        .ok_or_else(|| {
            DecapodError::NotFound(format!(
                "CONSTITUTION_CORPUS_REVISION_NOT_FOUND: `{target_revision}` is not retained in store"
            ))
        })?;
    if let Some(rev) = find_revocation(&state, &rec.manifest) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_CORPUS_RESTORE_REVOKED: revision `{target_revision}` is revoked ({}) and cannot be re-admitted",
            rev.reason
        )));
    }
    let live_repo = store_repo_path(store_home);
    let _verified =
        ReadOnlyConstitutionStore::open_pinned(&live_repo, &rec.manifest, trusted_pubkeys_hex)?;

    let expected_old_active = resolve_ref_opt(&live_repo, CONSTITUTION_ACTIVE_REF)
        .map_err(DecapodError::ValidationError)?;
    atomic_update_refs_local(
        &live_repo,
        &[RefCasOp::Update {
            ref_name: CONSTITUTION_ACTIVE_REF.to_string(),
            new_oid: target_revision.to_string(),
            expected_old_oid: expected_old_active,
        }],
    )
    .map_err(DecapodError::ValidationError)?;

    let old_active = state.active_revision.clone();
    if old_active.as_deref() != Some(target_revision) {
        state.previous_revision = old_active;
    }
    state.active_revision = Some(target_revision.to_string());
    state.cache_epoch = state.cache_epoch.saturating_add(1);
    save_store_state(store_home, &state)?;
    Ok(state)
}

/// Record a revocation against a Constitution Memoria release/revision and bump
/// `cache_epoch`. Does NOT delete historical Git objects so
/// `verify_historical_revision` continues to work offline.
pub fn revoke_corpus_revision(
    store_home: &Path,
    revocation: RevokedCorpusRecord,
) -> Result<ConstitutionStoreState, DecapodError> {
    let mut state = load_store_state(store_home)?;
    state.revocations.push(revocation);
    state.cache_epoch = state.cache_epoch.saturating_add(1);
    save_store_state(store_home, &state)?;
    Ok(state)
}

/// Uninstall the active Constitution Memoria corpus (clears `active_revision`
/// and removes `refs/decapod/constitution/active`) while retaining historical
/// revisions for offline `verify_historical_revision`.
pub fn uninstall_active_corpus(store_home: &Path) -> Result<ConstitutionStoreState, DecapodError> {
    let mut state = load_store_state(store_home)?;
    let live_repo = store_repo_path(store_home);
    if is_git_repository(&live_repo)
        && let Ok(Some(old_oid)) = resolve_ref_opt(&live_repo, CONSTITUTION_ACTIVE_REF)
    {
        atomic_update_refs_local(
            &live_repo,
            &[RefCasOp::Delete {
                ref_name: CONSTITUTION_ACTIVE_REF.to_string(),
                expected_old_oid: old_oid,
            }],
        )
        .map_err(DecapodError::ValidationError)?;
    }
    state.previous_revision = state.active_revision.take();
    state.cache_epoch = state.cache_epoch.saturating_add(1);
    save_store_state(store_home, &state)?;
    Ok(state)
}

/// Admit the currently active Constitution Memoria store for **current work**.
///
/// Enforces exact project pins (`provider_id`, `pinned_version`,
/// `pinned_revision`, `pinned_content_digest`, `store_id`), rejects revoked or
/// uninstalled releases, rejects silent substitution, and verifies full
/// cryptographic & v2 tree integrity read-only.
pub fn admit_active_revision(
    store_home: &Path,
    config: &ConstitutionProviderConfig,
    trusted_pubkeys_hex: &[String],
) -> Result<ReadOnlyConstitutionStore, DecapodError> {
    let state = load_store_state(store_home)?;
    let active_rev = state.active_revision.as_deref().ok_or_else(|| {
        DecapodError::ValidationError(
            "CONSTITUTION_STORE_NO_ACTIVE_REVISION: no active Constitution Memoria corpus is installed"
                .to_string(),
        )
    })?;
    let rec = state.revisions.get(active_rev).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "CONSTITUTION_STORE_ACTIVE_MANIFEST_MISSING: active revision `{active_rev}` missing from store state"
        ))
    })?;
    let manifest = &rec.manifest;

    if let Some(rev) = find_revocation(&state, manifest) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_CORPUS_REVOKED: active revision `{}` ({}) is revoked for current work: {}",
            manifest.canonical_revision, manifest.release_version, rev.reason
        )));
    }

    if let Some(ref pinned_id) = config.provider_id
        && manifest.provider_id != *pinned_id
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_ID_MISMATCH: project pins provider `{pinned_id}`, active store has `{}`",
            manifest.provider_id
        )));
    }
    if let Some(ref pinned_ver) = config.pinned_version
        && manifest.release_version != *pinned_ver
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_VERSION_MISMATCH: project pins version `{pinned_ver}`, active store has `{}`",
            manifest.release_version
        )));
    }
    if let Some(ref pinned_rev) = config.pinned_revision
        && manifest.canonical_revision != *pinned_rev
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_REVISION_MISMATCH: project pins revision `{pinned_rev}`, active store has `{}`",
            manifest.canonical_revision
        )));
    }
    if let Some(ref pinned_dig) = config.pinned_content_digest
        && normalize_digest(&manifest.content_digest_sha256) != normalize_digest(pinned_dig)
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_PROVIDER_DIGEST_MISMATCH: project pins digest `{pinned_dig}`, active store has `{}`",
            manifest.content_digest_sha256
        )));
    }
    if let Some(ref pinned_store_id) = config.store_id
        && manifest.store_id != *pinned_store_id
    {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_STORE_ID_MISMATCH: project pins store_id `{pinned_store_id}`, active store has `{}`",
            manifest.store_id
        )));
    }

    // Verify the active Git ref still points to the exact active revision (detect tampering).
    let live_repo = store_repo_path(store_home);
    let actual_ref = resolve_ref_opt(&live_repo, CONSTITUTION_ACTIVE_REF)
        .map_err(DecapodError::ValidationError)?;
    if actual_ref.as_deref() != Some(active_rev) {
        return Err(DecapodError::ValidationError(format!(
            "CONSTITUTION_STORE_REF_TAMPERED: `{CONSTITUTION_ACTIVE_REF}` points to `{actual_ref:?}`, expected `{active_rev}`"
        )));
    }

    let keys: Vec<String> = if trusted_pubkeys_hex.is_empty() {
        state.trusted_signer_pubkeys_hex.clone()
    } else {
        trusted_pubkeys_hex.to_vec()
    };

    ReadOnlyConstitutionStore::open_pinned(&live_repo, manifest, &keys)
}

/// Receipt returned by offline historical verification (strictly separated from
/// current work admission).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoricalVerificationReceipt {
    pub schema: String,
    pub store_id: String,
    pub canonical_revision: String,
    pub tree_oid: String,
    pub content_digest_sha256: String,
    pub provider_id: String,
    pub release_version: String,
    pub node_count: usize,
    pub signature_verified: bool,
    pub tree_integrity_verified: bool,
    pub currently_active: bool,
    pub revoked_for_current_work: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_reason: Option<String>,
    /// Explicitly distinguishes historical cryptographic verification from
    /// admission for new/current work.
    pub admissible_for_current_work: bool,
    pub data_only: bool,
    pub grants_readiness: bool,
}

/// Verify a retained historical Constitution Memoria revision offline, even if
/// that revision has since been superseded, revoked, or uninstalled.
///
/// Explicitly separates **historical verification** from **current admission**:
/// revoked or uninstalled revisions verify cryptographically with
/// `admissible_for_current_work: false`.
pub fn verify_historical_revision(
    store_home: &Path,
    target_revision: &str,
    trusted_pubkeys_hex: &[String],
) -> Result<(HistoricalVerificationReceipt, ReadOnlyConstitutionStore), DecapodError> {
    let state = load_store_state(store_home)?;
    let rec = state
        .revisions
        .get(target_revision)
        .ok_or_else(|| {
            DecapodError::NotFound(format!(
                "CONSTITUTION_HISTORICAL_REVISION_MISSING: revision `{target_revision}` is not retained in `{}`",
                store_home.display()
            ))
        })?;
    let keys: Vec<String> = if trusted_pubkeys_hex.is_empty() {
        state.trusted_signer_pubkeys_hex.clone()
    } else {
        trusted_pubkeys_hex.to_vec()
    };
    let live_repo = store_repo_path(store_home);
    let store = ReadOnlyConstitutionStore::open_pinned(&live_repo, &rec.manifest, &keys)?;

    let rev_record = find_revocation(&state, &rec.manifest);
    let revoked_for_current_work = rev_record.is_some();
    let currently_active = state.active_revision.as_deref() == Some(target_revision);
    let admissible_for_current_work = currently_active && !revoked_for_current_work;

    let receipt = HistoricalVerificationReceipt {
        schema: "decapod.constitution.historical-verification.v1".to_string(),
        store_id: rec.manifest.store_id.clone(),
        canonical_revision: rec.manifest.canonical_revision.clone(),
        tree_oid: rec.manifest.tree_oid.clone(),
        content_digest_sha256: rec.manifest.content_digest_sha256.clone(),
        provider_id: rec.manifest.provider_id.clone(),
        release_version: rec.manifest.release_version.clone(),
        node_count: store.node_count(),
        signature_verified: true,
        tree_integrity_verified: true,
        currently_active,
        revoked_for_current_work,
        revocation_reason: rev_record.map(|r| r.reason.clone()),
        admissible_for_current_work,
        data_only: true,
        grants_readiness: false,
    };
    Ok((receipt, store))
}
