//! Commit-Throughline 22-entity, 6-stratum Causal SDLC Evidence Graph
//! (`decapod.causal-graph.v1`) and local-first, zero-egress external observation
//! ingestion seam (`DecapodLabs/decapod#2446`).
//!
//! Boundary invariants:
//! - Every read-only causal graph projection executes over a consistent WAL
//!   snapshot (`PRAGMA query_only = ON`) with zero SQLite, file, or Git writes.
//! - `grants_current_readiness` is unconditionally `false` on all read-only
//!   graph projections and external observations (also enforced at SQLite DDL
//!   level via `CHECK(grants_readiness = 0)`).
//! - Revision anchors support both SHA-1 (40-hex) and SHA-256 (64-hex) Git
//!   object formats alongside optional `branch` and `tag`; malformed, truncated,
//!   all-zero, or missing SHAs are never fabricated and surface explicitly as
//!   `unanchored_sha`.
//! - Local observation ingestion performs zero network egress, rejects raw
//!   secrets/credentials fail-closed, enforces payload (`<= 256 KiB`) and TTL
//!   (`<= 365 days`) bounds, externalizes larger payloads into
//!   `storage_components`, and fails closed without silent SQLite fallback when
//!   a repository uses a hosted remote backend.

use crate::core::cloud_observation::canonical_json_sha256;
use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::db_maintenance::redact_secrets;
use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::evidence_query::{
    AuthorityClass, CausalStratum, RelationshipBasis, SemanticEntityKind, TemporalFacets,
};
use crate::core::observability_projections::snapshot::{
    ObservationSnapshot, TaskRecordView, capture_observation_with, compute_repo_id,
    enumerate_live_workspace_inventory, is_cloud_backend, load_raw_governance_json_readonly,
    open_sqlite_readonly_typed, read_task_by_id_on_conn, read_tasks_on_conn,
    run_git_stdout_trimmed, task_record_view_from_frontier_task,
};
use crate::core::schemas;
use crate::core::time;
use crate::core::trace::redact_string;
use crate::core::trust_egress::scan_for_credential_leaks;
use crate::core::ulid;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const CAUSAL_GRAPH_SCHEMA_VERSION: &str = "decapod.causal-graph.v1";
pub const OBSERVATION_INGEST_SCHEMA_VERSION: &str = "decapod.observation.ingest.v1";
pub const EXTERNAL_OBSERVATION_COMPONENT_KIND: &str = "external_observation_v1";
pub const EXTERNAL_OBSERVATION_COMPONENT_CODEC_VERSION: i64 = 1;

pub const MAX_OBSERVATION_DOMAIN_BYTES: usize = 64;
pub const MAX_OBSERVATION_EXTENSION_ID_BYTES: usize = 128;
pub const MAX_OBSERVATION_SUBJECT_KEY_BYTES: usize = 256;
pub const MAX_OBSERVATION_PAYLOAD_BYTES: usize = 262_144; // 256 KiB
pub const INLINE_OBSERVATION_THRESHOLD_BYTES: usize = 4_096;
pub const MAX_OBSERVATION_TTL_SECONDS: i64 = 31_536_000; // 365 days
pub const DEFAULT_MAX_GRAPH_NODES: usize = 512;
pub const HARD_MAX_GRAPH_NODES: usize = 2_048;
pub const DEFAULT_MAX_GRAPH_EDGES: usize = 1_024;
pub const HARD_MAX_GRAPH_EDGES: usize = 4_096;
pub const DEFAULT_MAX_GIT_COMMITS: usize = 32;
pub const HARD_MAX_GIT_COMMITS: usize = 128;

// ---------------------------------------------------------------------------
// Dual-Hash Revision Anchor (SHA-1 & SHA-256) with Explicit unanchored_sha
// ---------------------------------------------------------------------------

/// Cryptographic Git object hash algorithm supported by `RevisionAnchor`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CommitHashAlg {
    Sha1,
    Sha256,
}

impl CommitHashAlg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
        }
    }

    pub const fn expected_hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 => 64,
        }
    }

    pub fn from_str_strict(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sha1" | "sha-1" => Ok(Self::Sha1),
            "sha256" | "sha-256" => Ok(Self::Sha256),
            other => Err(DecapodError::ValidationError(format!(
                "unanchored_sha: unsupported hash_alg '{other}'; expected 'sha1' or 'sha256'"
            ))),
        }
    }
}

/// Explicit provenance status of a revision anchor.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AnchorStatus {
    Anchored,
    UnanchoredSha,
}

impl AnchorStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anchored => "anchored",
            Self::UnanchoredSha => "unanchored_sha",
        }
    }
}

/// Validate a Git commit SHA against dual SHA-1 (40-hex) / SHA-256 (64-hex) rules.
/// Rejects abbreviated SHAs, uppercase/non-hex inputs, all-zero null OIDs, and
/// algorithm/length mismatches explicitly with `unanchored_sha`.
pub fn validate_commit_sha(
    sha: &str,
    declared_alg: Option<CommitHashAlg>,
) -> Result<(String, CommitHashAlg), DecapodError> {
    let trimmed = sha.trim();
    if trimmed.is_empty() {
        return Err(DecapodError::ValidationError(
            "unanchored_sha: commit_sha is empty".to_string(),
        ));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(DecapodError::ValidationError(format!(
            "unanchored_sha: commit_sha '{trimmed}' must be lowercase hexadecimal"
        )));
    }
    if trimmed.bytes().all(|b| b == b'0') {
        return Err(DecapodError::ValidationError(
            "unanchored_sha: all-zero null commit SHA is not a valid revision anchor".to_string(),
        ));
    }
    let detected = match trimmed.len() {
        40 => CommitHashAlg::Sha1,
        64 => CommitHashAlg::Sha256,
        len => {
            return Err(DecapodError::ValidationError(format!(
                "unanchored_sha: commit_sha length {len} is invalid; expected 40 (sha1) or 64 (sha256)"
            )));
        }
    };
    if let Some(expected) = declared_alg
        && expected != detected
    {
        return Err(DecapodError::ValidationError(format!(
            "unanchored_sha: commit_sha length {} ({}) contradicts declared hash_alg '{}'",
            trimmed.len(),
            detected.as_str(),
            expected.as_str()
        )));
    }
    Ok((trimmed.to_string(), detected))
}

/// Canonical commit-throughline revision anchor `(repo_id, commit_sha, hash_alg, branch, tag)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct RevisionAnchor {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_alg: Option<CommitHashAlg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub anchor_status: AnchorStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanchored_reason: Option<String>,
}

impl RevisionAnchor {
    /// Construct a strictly validated anchored revision tuple.
    pub fn anchored(
        repo_id: impl Into<String>,
        commit_sha: &str,
        declared_alg: Option<CommitHashAlg>,
        branch: Option<String>,
        tag: Option<String>,
    ) -> Result<Self, DecapodError> {
        let repo_id = repo_id.into();
        if repo_id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "unanchored_sha: repo_id must be non-empty".to_string(),
            ));
        }
        let (validated_sha, alg) = validate_commit_sha(commit_sha, declared_alg)?;
        Ok(Self {
            repo_id,
            commit_sha: Some(validated_sha),
            hash_alg: Some(alg),
            branch: branch.filter(|s| !s.trim().is_empty()),
            tag: tag.filter(|s| !s.trim().is_empty()),
            anchor_status: AnchorStatus::Anchored,
            unanchored_reason: None,
        })
    }

    /// Construct an explicit unanchored revision marker when verified commit
    /// provenance is unavailable (e.g., runtime alerts lacking commit metadata).
    pub fn unanchored(
        repo_id: impl Into<String>,
        branch: Option<String>,
        tag: Option<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            repo_id: repo_id.into(),
            commit_sha: None,
            hash_alg: None,
            branch: branch.filter(|s| !s.trim().is_empty()),
            tag: tag.filter(|s| !s.trim().is_empty()),
            anchor_status: AnchorStatus::UnanchoredSha,
            unanchored_reason: Some(reason.into()),
        }
    }

    /// Validate an optional SHA; rejects malformed SHAs fail-closed and classifies
    /// absent SHAs explicitly as `unanchored_sha` when `allow_unanchored` is true.
    pub fn from_optional_sha(
        repo_id: impl Into<String>,
        commit_sha: Option<&str>,
        declared_alg: Option<CommitHashAlg>,
        branch: Option<String>,
        tag: Option<String>,
        allow_unanchored: bool,
        missing_reason: &str,
    ) -> Result<Self, DecapodError> {
        let repo_id = repo_id.into();
        match commit_sha.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sha) => Self::anchored(repo_id, sha, declared_alg, branch, tag),
            None => {
                if declared_alg.is_some() {
                    return Err(DecapodError::ValidationError(
                        "unanchored_sha: hash_alg was specified without a commit_sha".to_string(),
                    ));
                }
                if allow_unanchored {
                    Ok(Self::unanchored(repo_id, branch, tag, missing_reason))
                } else {
                    Err(DecapodError::ValidationError(format!(
                        "unanchored_sha: {missing_reason}"
                    )))
                }
            }
        }
    }

    pub fn is_anchored(&self) -> bool {
        self.anchor_status == AnchorStatus::Anchored && self.commit_sha.is_some()
    }
}

/// Resolve the current repository's HEAD `RevisionAnchor` strictly read-only.
pub fn resolve_head_revision_anchor_readonly(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
) -> RevisionAnchor {
    let repo_id = snapshot.repository.repo_id.clone();
    let branch = snapshot.worktree.branch.clone();
    let tag = run_git_stdout_trimmed(repo_root, &["describe", "--tags", "--exact-match", "HEAD"]);
    match snapshot.worktree.head_commit.as_deref() {
        Some(sha) => {
            RevisionAnchor::anchored(repo_id.clone(), sha, None, branch.clone(), tag.clone())
                .unwrap_or_else(|err| {
                    RevisionAnchor::unanchored(repo_id, branch, tag, err.to_string())
                })
        }
        None => RevisionAnchor::unanchored(
            repo_id,
            branch,
            tag,
            "HEAD commit SHA unavailable in read-only Git inspection",
        ),
    }
}

// ---------------------------------------------------------------------------
// Directed Causal Edge & Graph Schema (`decapod.causal-graph.v1`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CausalEdgeKind {
    DerivedFrom,
    AnchoredTo,
    VerifiedBy,
    BlockedBy,
    Supersedes,
    Impacts,
    Implements,
    Governs,
    DependsOn,
    HandsOffTo,
    Refutes,
    ObservedIn,
    DeployedTo,
    TriggeredBy,
    Produces,
    LearnsFrom,
}

impl CausalEdgeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DerivedFrom => "derived_from",
            Self::AnchoredTo => "anchored_to",
            Self::VerifiedBy => "verified_by",
            Self::BlockedBy => "blocked_by",
            Self::Supersedes => "supersedes",
            Self::Impacts => "impacts",
            Self::Implements => "implements",
            Self::Governs => "governs",
            Self::DependsOn => "depends_on",
            Self::HandsOffTo => "hands_off_to",
            Self::Refutes => "refutes",
            Self::ObservedIn => "observed_in",
            Self::DeployedTo => "deployed_to",
            Self::TriggeredBy => "triggered_by",
            Self::Produces => "produces",
            Self::LearnsFrom => "learns_from",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "derived_from" => Some(Self::DerivedFrom),
            "anchored_to" => Some(Self::AnchoredTo),
            "verified_by" => Some(Self::VerifiedBy),
            "blocked_by" => Some(Self::BlockedBy),
            "supersedes" => Some(Self::Supersedes),
            "impacts" => Some(Self::Impacts),
            "implements" => Some(Self::Implements),
            "governs" => Some(Self::Governs),
            "depends_on" => Some(Self::DependsOn),
            "hands_off_to" => Some(Self::HandsOffTo),
            "refutes" => Some(Self::Refutes),
            "observed_in" => Some(Self::ObservedIn),
            "deployed_to" => Some(Self::DeployedTo),
            "triggered_by" => Some(Self::TriggeredBy),
            "produces" => Some(Self::Produces),
            "learns_from" => Some(Self::LearnsFrom),
            _ => None,
        }
    }
}

/// Typed causal graph node in `decapod.causal-graph.v1`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalNode {
    /// Deterministic repo+kind-scoped node identifier (`{repo_id}:{entity_kind}:{entity_id}`).
    pub node_id: String,
    pub entity_kind: SemanticEntityKind,
    pub stratum: CausalStratum,
    pub entity_id: String,
    pub title: String,
    pub status: String,
    pub authority_class: AuthorityClass,
    pub revision_anchor: RevisionAnchor,
    pub temporal: TemporalFacets,
    /// Unconditionally `false` on read-only causal graph projections.
    pub grants_current_readiness: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, JsonValue>,
}

/// Typed directed causal edge in `decapod.causal-graph.v1`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalEdge {
    pub edge_id: String,
    pub from_node_id: String,
    pub to_node_id: String,
    pub edge_kind: CausalEdgeKind,
    pub relationship_basis: RelationshipBasis,
    pub revision_anchor: RevisionAnchor,
    pub temporal: TemporalFacets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    /// Unconditionally `false` on read-only causal graph projections.
    pub grants_current_readiness: bool,
}

/// Bounded read-only query options for projecting `decapod.causal-graph.v1`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalGraphQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strata: Vec<CausalStratum>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entity_kinds: Vec<SemanticEntityKind>,
    #[serde(default = "default_max_graph_nodes")]
    pub max_nodes: usize,
    #[serde(default = "default_max_graph_edges")]
    pub max_edges: usize,
    #[serde(default = "default_max_git_commits")]
    pub max_commits: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_intent_id: Option<String>,
}

fn default_max_graph_nodes() -> usize {
    DEFAULT_MAX_GRAPH_NODES
}

fn default_max_graph_edges() -> usize {
    DEFAULT_MAX_GRAPH_EDGES
}

fn default_max_git_commits() -> usize {
    DEFAULT_MAX_GIT_COMMITS
}

impl Default for CausalGraphQuery {
    fn default() -> Self {
        Self {
            target_commit: None,
            strata: Vec::new(),
            entity_kinds: Vec::new(),
            max_nodes: DEFAULT_MAX_GRAPH_NODES,
            max_edges: DEFAULT_MAX_GRAPH_EDGES,
            max_commits: DEFAULT_MAX_GIT_COMMITS,
            focus_task_id: None,
            focus_intent_id: None,
        }
    }
}

/// Complete deterministic `decapod.causal-graph.v1` projection envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalGraph {
    pub schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    /// Unconditionally `false` on read-only projections.
    pub grants_current_readiness: bool,
    pub snapshot_id: String,
    pub snapshot_revision: String,
    pub revision_anchor: RevisionAnchor,
    pub stratum_counts: BTreeMap<String, usize>,
    pub entity_kind_counts: BTreeMap<String, usize>,
    pub nodes: Vec<CausalNode>,
    pub edges: Vec<CausalEdge>,
    pub truncated_nodes: bool,
    pub truncated_edges: bool,
    #[serde(default)]
    pub source_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unanchored_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blind_spots: Vec<String>,
    pub graph_digest: String,
}

pub fn scoped_node_id(repo_id: &str, kind: SemanticEntityKind, entity_id: &str) -> String {
    format!("{repo_id}:{}:{entity_id}", kind.as_str())
}

pub fn deterministic_edge_id(
    from_node_id: &str,
    edge_kind: CausalEdgeKind,
    to_node_id: &str,
    basis: RelationshipBasis,
) -> String {
    let input = format!(
        "{from_node_id}|{}|{to_node_id}|{basis:?}",
        edge_kind.as_str()
    );
    let digest = Sha256::digest(input.as_bytes());
    format!("ce_{}", &format!("{digest:x}")[..24])
}

pub fn compute_snapshot_revision(snapshot: &ObservationSnapshot) -> String {
    let payload = json!({
        "repo_id": snapshot.repository.repo_id,
        "head_commit": snapshot.worktree.head_commit,
        "head_tree": snapshot.worktree.head_tree,
        "governance_doc_sha256": snapshot.governance_doc_sha256,
        "sqlite_data_version": snapshot.sqlite_revision.data_version,
        "sqlite_max_event_seq": snapshot.sqlite_revision.max_event_seq,
        "backend_profile": snapshot.backend_profile,
    });
    canonical_json_sha256(&payload).unwrap_or_else(|_| snapshot.snapshot_id.clone())
}

fn compute_graph_digest(nodes: &[CausalNode], edges: &[CausalEdge]) -> String {
    let payload = json!({
        "schema_version": CAUSAL_GRAPH_SCHEMA_VERSION,
        "nodes": nodes,
        "edges": edges,
    });
    canonical_json_sha256(&payload)
        .unwrap_or_else(|_| format!("sha256:{:x}", Sha256::digest(b"causal-graph-empty")))
}

// ---------------------------------------------------------------------------
// Deterministic Graph Builder (Strictly Zero-Write Projection)
// ---------------------------------------------------------------------------

pub(crate) struct GraphAccumulator {
    repo_id: String,
    nodes: BTreeMap<String, CausalNode>,
    edges: BTreeMap<String, CausalEdge>,
    blind_spots: BTreeSet<String>,
    source_truncated: bool,
}

impl GraphAccumulator {
    fn new(repo_id: String) -> Self {
        Self {
            repo_id,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            blind_spots: BTreeSet::new(),
            source_truncated: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_node(
        &mut self,
        entity_kind: SemanticEntityKind,
        entity_id: impl Into<String>,
        title: impl Into<String>,
        status: impl Into<String>,
        authority_class: AuthorityClass,
        revision_anchor: RevisionAnchor,
        temporal: TemporalFacets,
        attributes: BTreeMap<String, JsonValue>,
    ) -> String {
        let entity_id = entity_id.into();
        let node_id = scoped_node_id(&self.repo_id, entity_kind, &entity_id);
        let node = CausalNode {
            node_id: node_id.clone(),
            entity_kind,
            stratum: entity_kind.stratum(),
            entity_id,
            title: redact_secrets(&redact_string(&title.into())),
            status: status.into(),
            authority_class,
            revision_anchor,
            temporal,
            grants_current_readiness: false,
            attributes,
        };
        self.nodes.entry(node_id.clone()).or_insert(node);
        node_id
    }

    #[allow(clippy::too_many_arguments)]
    fn add_edge(
        &mut self,
        from_node_id: &str,
        to_node_id: &str,
        edge_kind: CausalEdgeKind,
        relationship_basis: RelationshipBasis,
        revision_anchor: RevisionAnchor,
        temporal: TemporalFacets,
        evidence_ref: Option<String>,
    ) {
        if !self.nodes.contains_key(from_node_id) || !self.nodes.contains_key(to_node_id) {
            return;
        }
        let edge_id =
            deterministic_edge_id(from_node_id, edge_kind, to_node_id, relationship_basis);
        let edge = CausalEdge {
            edge_id: edge_id.clone(),
            from_node_id: from_node_id.to_string(),
            to_node_id: to_node_id.to_string(),
            edge_kind,
            relationship_basis,
            revision_anchor,
            temporal,
            evidence_ref,
            grants_current_readiness: false,
        };
        self.edges.entry(edge_id).or_insert(edge);
    }
}

fn table_exists_readonly(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        params![table],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn extract_req_markers(text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        if let Some(rest) = token.strip_prefix("REQ-")
            && !rest.is_empty()
            && rest.len() <= 48
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            out.insert(token.to_string());
        }
    }
    out.into_iter().collect()
}

fn extract_repo_path_refs(text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for raw in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '(' | ')' | '[' | ']' | ',' | ';' | '"' | '\'')
    }) {
        let candidate = raw.trim_end_matches(['.', ':']);
        if (candidate.starts_with("src/")
            || candidate.starts_with("tests/")
            || candidate.starts_with("assets/")
            || candidate.starts_with(".github/")
            || candidate.starts_with(".decapod/"))
            && candidate.len() <= 180
            && !candidate.contains("..")
            && candidate.contains('.')
        {
            out.insert(candidate.to_string());
        }
    }
    out.into_iter().collect()
}

fn component_name_for_path(path: &str) -> Option<String> {
    if let Some(rest) = path.strip_prefix("src/decapod/") {
        let mut parts = rest.split('/');
        let first = parts.next()?;
        let second = parts.next().map(|s| s.trim_end_matches(".rs"));
        return match second {
            Some(sec) if !sec.is_empty() => Some(format!("decapod::{first}::{sec}")),
            _ => Some(format!("decapod::{}", first.trim_end_matches(".rs"))),
        };
    }
    if let Some(rest) = path.strip_prefix("src/") {
        let stem = rest
            .split('/')
            .next()
            .unwrap_or(rest)
            .trim_end_matches(".rs");
        if !stem.is_empty() {
            return Some(format!("crate::{stem}"));
        }
    }
    None
}

/// Scoped obligation row passed into coherent causal-graph assembly (#2881).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopedObligationRecord {
    pub id: String,
    pub intent_ref: String,
    pub risk_tier: String,
    pub status: String,
    pub updated_at: String,
}

pub(crate) type PreloadedObligations<'a> =
    (&'a [ScopedObligationRecord], &'a [(String, String)], bool);

/// Already-opened coherent observation inputs shared between `inquisition.handoff`
/// and `causal_graph` projection to prevent unsynchronized multi-read races (#2881).
pub(crate) struct CoherentCausalGraphInputs<'a> {
    pub gov: Option<&'a JsonValue>,
    pub sqlite_conn: Option<&'a Connection>,
    pub preloaded_tasks: Option<(&'a [TaskRecordView], bool)>,
    pub preloaded_obligations: Option<PreloadedObligations<'a>>,
    pub backend: crate::core::state_backend::StateBackendKind,
}

/// Project `decapod.causal-graph.v1` strictly read-only from live repository
/// governance state, living specs, Git history, local SQLite snapshot, and
/// ingested external observations.
pub fn project_causal_graph_readonly(
    repo_root: &Path,
    query: &CausalGraphQuery,
) -> Result<(ObservationSnapshot, CausalGraph), DecapodError> {
    if let Some(target_sha) = query.target_commit.as_deref() {
        validate_commit_sha(target_sha, None)?;
    }

    let (snapshot, acc) = capture_observation_with(repo_root, |root, data_root| {
        let backend = crate::core::state_runtime::effective_state_backend_for_project(root);
        let gov = load_raw_governance_json_readonly(root);
        let sqlite_conn = if backend == crate::core::state_backend::StateBackendKind::Sqlite {
            open_sqlite_readonly_typed(data_root).ok().flatten()
        } else {
            None
        };
        build_causal_graph_from_coherent_inputs(
            root,
            query,
            &CoherentCausalGraphInputs {
                gov: gov.as_ref(),
                sqlite_conn: sqlite_conn.as_deref(),
                preloaded_tasks: None,
                preloaded_obligations: None,
                backend,
            },
        )
    })?;

    let graph = finalize_causal_graph(repo_root, query, &snapshot, acc);
    Ok((snapshot, graph))
}

pub(crate) fn build_causal_graph_from_coherent_inputs(
    root: &Path,
    query: &CausalGraphQuery,
    inputs: &CoherentCausalGraphInputs<'_>,
) -> Result<GraphAccumulator, DecapodError> {
    let max_commits = query.max_commits.clamp(1, HARD_MAX_GIT_COMMITS);
    let repo_id = compute_repo_id(root);
    let head_anchor = {
        let branch = run_git_stdout_trimmed(root, &["symbolic-ref", "--short", "HEAD"]);
        let tag = run_git_stdout_trimmed(root, &["describe", "--tags", "--exact-match", "HEAD"]);
        match run_git_stdout_trimmed(root, &["rev-parse", "HEAD"]) {
            Some(sha) => {
                RevisionAnchor::anchored(repo_id.clone(), &sha, None, branch.clone(), tag.clone())
                    .unwrap_or_else(|e| {
                        RevisionAnchor::unanchored(repo_id.clone(), branch, tag, e.to_string())
                    })
            }
            None => RevisionAnchor::unanchored(
                repo_id.clone(),
                branch,
                tag,
                "HEAD commit SHA unavailable",
            ),
        }
    };
    let observed_at = run_git_stdout_trimmed(root, &["log", "-1", "--format=%cI", "HEAD"])
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string());
    let mut acc = GraphAccumulator::new(repo_id.clone());
    let backend = inputs.backend;
    let default_temporal = TemporalFacets::observed_now(observed_at.clone(), observed_at.clone());

    // --- Stratum 3: Commits & SourceFiles & Components (read-only Git + live workspace) ---
    let mut commit_node_ids: BTreeMap<String, String> = BTreeMap::new();
    if let Some(head_sha) = head_anchor.commit_sha.clone() {
        let head_commit_nid = acc.add_node(
            SemanticEntityKind::Commit,
            head_sha.clone(),
            format!("Commit {}", &head_sha[..head_sha.len().min(12)]),
            "head",
            AuthorityClass::GovernedSource,
            head_anchor.clone(),
            default_temporal.clone(),
            {
                let mut m = BTreeMap::new();
                m.insert("is_head".into(), json!(true));
                if let Some(b) = &head_anchor.branch {
                    m.insert("branch".into(), json!(b));
                }
                if let Some(t) = &head_anchor.tag {
                    m.insert("tag".into(), json!(t));
                }
                m
            },
        );
        commit_node_ids.insert(head_sha, head_commit_nid);
    } else {
        acc.blind_spots.insert("UNANCHORED_GIT_HEAD".to_string());
    }

    // Bounded recent commits via git rev-list
    if let Some(log_out) = run_git_stdout_trimmed(
        root,
        &[
            "log",
            &format!("-n{max_commits}"),
            "--format=%H%x1f%P%x1f%cI%x1f%s",
        ],
    ) {
        for line in log_out.lines().take(max_commits) {
            let parts: Vec<&str> = line.split('\u{1f}').collect();
            if parts.len() < 4 {
                continue;
            }
            let sha = parts[0].trim();
            let parents = parts[1].trim();
            let committed_at = parts[2].trim();
            let subject = parts[3].trim();
            if let Ok(anchor) = RevisionAnchor::anchored(
                repo_id.clone(),
                sha,
                None,
                head_anchor.branch.clone(),
                None,
            ) {
                let temporal = TemporalFacets {
                    valid_from: Some(committed_at.to_string()),
                    valid_until: None,
                    observed_at: Some(observed_at.clone()),
                    recorded_at: Some(committed_at.to_string()),
                    fresh_until: None,
                    expires_at: None,
                };
                let mut attrs = BTreeMap::new();
                attrs.insert(
                    "subject".into(),
                    json!(redact_secrets(&redact_string(subject))),
                );
                if !parents.is_empty() {
                    attrs.insert(
                        "parents".into(),
                        json!(parents.split_whitespace().collect::<Vec<_>>()),
                    );
                }
                let cid = acc.add_node(
                    SemanticEntityKind::Commit,
                    sha,
                    subject,
                    "committed",
                    AuthorityClass::GovernedSource,
                    anchor.clone(),
                    temporal.clone(),
                    attrs,
                );
                commit_node_ids.insert(sha.to_string(), cid.clone());
            }
        }
        // Add parent ancestry edges (DerivedFrom)
        for line in log_out.lines().take(max_commits) {
            let parts: Vec<&str> = line.split('\u{1f}').collect();
            if parts.len() < 2 {
                continue;
            }
            let sha = parts[0].trim();
            let parents = parts[1].trim();
            if let Some(child_nid) = commit_node_ids.get(sha).cloned() {
                for parent_sha in parents.split_whitespace() {
                    if let Some(parent_nid) = commit_node_ids.get(parent_sha).cloned() {
                        acc.add_edge(
                            &child_nid,
                            &parent_nid,
                            CausalEdgeKind::DerivedFrom,
                            RelationshipBasis::CryptographicBinding,
                            head_anchor.clone(),
                            default_temporal.clone(),
                            Some(format!("git:parent:{parent_sha}")),
                        );
                    }
                }
            }
        }
    }

    // Changed / live workspace files -> SourceFile + Component
    let inventory = enumerate_live_workspace_inventory(root, "graph", 0, 256);
    let head_cid = head_anchor
        .commit_sha
        .as_deref()
        .and_then(|s| commit_node_ids.get(s))
        .cloned();
    for entry in &inventory.entries {
        let mut attrs = BTreeMap::new();
        attrs.insert("category".into(), json!(entry.category));
        attrs.insert("index_status".into(), json!(entry.index_status));
        attrs.insert("worktree_status".into(), json!(entry.worktree_status));
        if let Some(h) = &entry.working_sha256 {
            attrs.insert("working_sha256".into(), json!(h));
        }
        let file_nid = acc.add_node(
            SemanticEntityKind::SourceFile,
            entry.path.clone(),
            entry.path.clone(),
            if entry.worktree_status == "??" {
                "untracked"
            } else {
                "modified"
            },
            AuthorityClass::GovernedSource,
            head_anchor.clone(),
            default_temporal.clone(),
            attrs,
        );
        if let Some(cid) = &head_cid {
            acc.add_edge(
                cid,
                &file_nid,
                CausalEdgeKind::Impacts,
                RelationshipBasis::CryptographicBinding,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("workspace:file:{}", entry.path)),
            );
        }
        if let Some(comp) = component_name_for_path(&entry.path) {
            let comp_nid = acc.add_node(
                SemanticEntityKind::Component,
                comp.clone(),
                comp,
                "observed",
                AuthorityClass::GovernedSource,
                head_anchor.clone(),
                default_temporal.clone(),
                BTreeMap::new(),
            );
            acc.add_edge(
                &file_nid,
                &comp_nid,
                CausalEdgeKind::Implements,
                RelationshipBasis::ValidatedRef,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("module:path:{}", entry.path)),
            );
        }
    }

    // --- Stratum 1: Living Specs, Requirements, Invariants, Intents ---
    let mut intent_node_ids: BTreeMap<String, String> = BTreeMap::new();
    if let Some(gov) = inputs.gov
        && let Some(intents) = gov.get("intents").and_then(JsonValue::as_object)
    {
        for (intent_id, intent_obj) in intents {
            let title = intent_obj
                .get("refined_intent")
                .or_else(|| intent_obj.get("raw_intent"))
                .and_then(JsonValue::as_str)
                .unwrap_or(intent_id.as_str());
            let status = intent_obj
                .get("status")
                .and_then(JsonValue::as_str)
                .unwrap_or("active");
            let mut attrs = BTreeMap::new();
            if let Some(b) = intent_obj.get("boundaries") {
                attrs.insert("boundaries".into(), b.clone());
            }
            if let Some(c) = intent_obj.get("constraints") {
                attrs.insert("constraints".into(), c.clone());
            }
            let nid = acc.add_node(
                SemanticEntityKind::Intent,
                intent_id.clone(),
                title.lines().next().unwrap_or(title),
                status,
                AuthorityClass::GovernedSource,
                head_anchor.clone(),
                default_temporal.clone(),
                attrs,
            );
            intent_node_ids.insert(intent_id.clone(), nid);
        }
    }
    // Only bind a repository-wide primary intent when explicitly focused or when
    // literally one intent exists. Never pick by map/enumeration order (#2881).
    let primary_intent_nid: Option<String> = if let Some(focused) = query
        .focus_intent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        intent_node_ids.get(focused).cloned()
    } else if intent_node_ids.len() == 1 {
        intent_node_ids.values().next().cloned()
    } else {
        None
    };
    if let Some(gov) = inputs.gov {
        // Governance unresolved obligations & current-PR claims & checkpoints & validation receipt
        if let Some(unresolved) = gov
            .pointer("/baseline/unresolved")
            .and_then(JsonValue::as_object)
        {
            for (claim_id, claim_obj) in unresolved.iter().take(64) {
                let stmt = claim_obj
                    .get("statement")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(claim_id.as_str());
                let status = claim_obj
                    .get("status")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("open");
                let mut attrs = BTreeMap::new();
                if let Some(f) = claim_obj.get("falsifier") {
                    attrs.insert("falsifier".into(), f.clone());
                }
                if let Some(refs) = claim_obj.get("proof_refs") {
                    attrs.insert("proof_refs".into(), refs.clone());
                }
                let cnid = acc.add_node(
                    SemanticEntityKind::HealthClaim,
                    claim_id.clone(),
                    stmt,
                    status,
                    AuthorityClass::RecordedAssertion,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    attrs,
                );
                if let Some(inid) = &primary_intent_nid {
                    acc.add_edge(
                        &cnid,
                        inid,
                        CausalEdgeKind::DerivedFrom,
                        RelationshipBasis::RecordedAssertion,
                        head_anchor.clone(),
                        default_temporal.clone(),
                        Some(".decapod/governance.json#/baseline/unresolved".to_string()),
                    );
                }
            }
        }

        if let Some(claims) = gov
            .pointer("/claims")
            .or_else(|| gov.pointer("/sections/claims/claims"))
            .or_else(|| gov.pointer("/change/claims"))
            .and_then(JsonValue::as_object)
        {
            for (claim_id, claim_obj) in claims {
                let stmt = claim_obj
                    .get("statement")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(claim_id.as_str());
                let status = claim_obj
                    .get("status")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("open");
                let mut attrs = BTreeMap::new();
                attrs.insert("current_pr_claim".into(), json!(true));
                if let Some(f) = claim_obj.get("falsifier") {
                    attrs.insert("falsifier".into(), f.clone());
                }
                if let Some(refs) = claim_obj.get("proof_refs") {
                    attrs.insert("proof_refs".into(), refs.clone());
                }
                let cnid = acc.add_node(
                    SemanticEntityKind::HealthClaim,
                    claim_id.clone(),
                    stmt,
                    status,
                    AuthorityClass::RecordedAssertion,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    attrs,
                );
                if let Some(inid) = &primary_intent_nid {
                    acc.add_edge(
                        &cnid,
                        inid,
                        CausalEdgeKind::DerivedFrom,
                        RelationshipBasis::RecordedAssertion,
                        head_anchor.clone(),
                        default_temporal.clone(),
                        Some(".decapod/governance.json".to_string()),
                    );
                }
            }
        }

        // Governance validation receipt -> ProofEvent anchored to exact commit_sha
        if let Some(val_obj) = gov.pointer("/sections/validation")
            && let Some(val_status) = val_obj.get("status").and_then(JsonValue::as_str)
        {
            let receipt_sha = val_obj
                .get("git_revision")
                .or_else(|| val_obj.get("commit_sha"))
                .or_else(|| val_obj.get("candidate_sha"))
                .and_then(JsonValue::as_str);
            let receipt_anchor = RevisionAnchor::from_optional_sha(
                repo_id.clone(),
                receipt_sha,
                None,
                head_anchor.branch.clone(),
                head_anchor.tag.clone(),
                true,
                "validation section has no commit_sha binding",
            )
            .unwrap_or_else(|e| {
                RevisionAnchor::unanchored(
                    repo_id.clone(),
                    head_anchor.branch.clone(),
                    None,
                    e.to_string(),
                )
            });
            let mut attrs = BTreeMap::new();
            attrs.insert("validation_status".into(), json!(val_status));
            if let Some(pr) = val_obj.get("publication_ready") {
                attrs.insert("publication_ready".into(), pr.clone());
            }
            let pnid = acc.add_node(
                SemanticEntityKind::ProofEvent,
                "governance_validation_receipt",
                format!("Validation receipt ({val_status})"),
                val_status,
                AuthorityClass::ProofEvidence,
                receipt_anchor.clone(),
                default_temporal.clone(),
                attrs,
            );
            if let Some(sha) = receipt_anchor.commit_sha.as_deref()
                && let Some(cid) = commit_node_ids.get(sha).cloned()
            {
                acc.add_edge(
                    &cid,
                    &pnid,
                    CausalEdgeKind::VerifiedBy,
                    RelationshipBasis::CryptographicBinding,
                    receipt_anchor,
                    default_temporal.clone(),
                    Some(".decapod/governance.json#/sections/validation".to_string()),
                );
            }
        }
    } else {
        acc.blind_spots.insert("GOVERNANCE_JSON_ABSENT".to_string());
    }

    // Living specs under .decapod/managed/specs/*.md -> SpecDocument + Requirement + edges to SourceFile
    let specs_dir = root.join(".decapod/managed/specs");
    if specs_dir.is_dir()
        && let Ok(entries) = fs::read_dir(&specs_dir)
    {
        let mut spec_paths: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
            .collect();
        spec_paths.sort();
        for spec_path in spec_paths {
            let rel = spec_path
                .strip_prefix(root)
                .unwrap_or(&spec_path)
                .to_string_lossy()
                .replace('\\', "/");
            let text = fs::read_to_string(&spec_path).unwrap_or_default();
            let spec_nid = acc.add_node(
                SemanticEntityKind::SpecDocument,
                rel.clone(),
                rel.clone(),
                "present",
                AuthorityClass::GovernedSource,
                head_anchor.clone(),
                default_temporal.clone(),
                {
                    let mut m = BTreeMap::new();
                    m.insert("bytes".into(), json!(text.len()));
                    m
                },
            );
            if let Some(inid) = &primary_intent_nid {
                acc.add_edge(
                    &spec_nid,
                    inid,
                    CausalEdgeKind::DerivedFrom,
                    RelationshipBasis::ValidatedRef,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    Some(rel.clone()),
                );
            }
            for req_id in extract_req_markers(&text).into_iter().take(64) {
                let req_nid = acc.add_node(
                    SemanticEntityKind::Requirement,
                    req_id.clone(),
                    format!("Requirement {req_id}"),
                    "declared",
                    AuthorityClass::GovernedSource,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    {
                        let mut m = BTreeMap::new();
                        m.insert("spec_path".into(), json!(rel.clone()));
                        m
                    },
                );
                acc.add_edge(
                    &spec_nid,
                    &req_nid,
                    CausalEdgeKind::Governs,
                    RelationshipBasis::ValidatedRef,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    Some(format!("{rel}#{req_id}")),
                );
                if let Some(inid) = &primary_intent_nid {
                    acc.add_edge(
                        &req_nid,
                        inid,
                        CausalEdgeKind::DerivedFrom,
                        RelationshipBasis::RecordedAssertion,
                        head_anchor.clone(),
                        default_temporal.clone(),
                        Some(format!("{rel}#{req_id}")),
                    );
                }
            }
            for referenced in extract_repo_path_refs(&text).into_iter().take(64) {
                let target_file_nid =
                    scoped_node_id(&repo_id, SemanticEntityKind::SourceFile, &referenced);
                if acc.nodes.contains_key(&target_file_nid) {
                    acc.add_edge(
                        &spec_nid,
                        &target_file_nid,
                        CausalEdgeKind::Governs,
                        RelationshipBasis::ValidatedRef,
                        head_anchor.clone(),
                        default_temporal.clone(),
                        Some(rel.clone()),
                    );
                }
            }
        }
    }

    // Core kernel invariants from .decapod/config.toml
    if let Ok(cfg) = crate::cli::DecapodProjectConfig::load(root) {
        let mut inv_attrs = BTreeMap::new();
        inv_attrs.insert(
            "backend".into(),
            json!(if cfg.repo.effective_backend().is_cloud() {
                "darkmatter"
            } else {
                "local"
            }),
        );
        inv_attrs.insert("base_branch".into(), json!(cfg.repo.base_branch));
        inv_attrs.insert("isolation".into(), json!(cfg.custody.isolation));
        let inv_nid = acc.add_node(
            SemanticEntityKind::Invariant,
            "repo_governance_contract",
            "Repository Decapod Governance Contract",
            "active",
            AuthorityClass::BindingConstitution,
            head_anchor.clone(),
            default_temporal.clone(),
            inv_attrs,
        );
        if let Some(inid) = &primary_intent_nid {
            acc.add_edge(
                &inv_nid,
                inid,
                CausalEdgeKind::Governs,
                RelationshipBasis::ValidatedRef,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(".decapod/config.toml".to_string()),
            );
        }
    }

    // --- Stratum 2, 4, 5, 6 from active backend (zero local SQLite fallback on cloud/sidecar) ---
    let mut loaded_tasks: Vec<TaskRecordView> = Vec::new();
    if let Some((pre_tasks, pre_truncated)) = inputs.preloaded_tasks {
        loaded_tasks.extend_from_slice(pre_tasks);
        if pre_truncated {
            acc.source_truncated = true;
            acc.blind_spots.insert("TASKS_SOURCE_TRUNCATED".to_string());
        }
    } else {
        match backend {
            crate::core::state_backend::StateBackendKind::Cloud => {
                acc.blind_spots
                    .insert("CLOUD_BACKEND_NO_LOCAL_SQLITE_FALLBACK".to_string());
            }
            crate::core::state_backend::StateBackendKind::Sidecar => {
                if let Ok(target) = crate::core::state_runtime::resolve_target_for_project(root)
                    && memoria_core::git_transport::is_git_repository(&target.local_state_dir)
                    && let Ok(sidecar) =
                        crate::core::sidecar_state::SidecarStateRepo::open(&target.local_state_dir)
                {
                    if let Some(tid) = query.focus_task_id.as_deref() {
                        if let Ok((_, Some(ft), _)) = sidecar.get_task_readonly_offline(tid) {
                            loaded_tasks.push(task_record_view_from_frontier_task(&ft));
                        }
                    } else if let Ok((_, fts, truncated)) =
                        sidecar.list_active_readonly_offline(128)
                    {
                        if truncated {
                            acc.source_truncated = true;
                            acc.blind_spots.insert("TASKS_SOURCE_TRUNCATED".to_string());
                        }
                        loaded_tasks.extend(fts.iter().map(task_record_view_from_frontier_task));
                    }
                } else {
                    acc.blind_spots
                        .insert("SIDECAR_STATE_UNAVAILABLE".to_string());
                }
            }
            crate::core::state_backend::StateBackendKind::Sqlite => {
                if let Some(conn) = inputs.sqlite_conn {
                    if let Some(tid) = query.focus_task_id.as_deref() {
                        if let Ok(Some(task)) = read_task_by_id_on_conn(conn, tid) {
                            loaded_tasks.push(task);
                        }
                    } else if let Ok((tasks, has_more)) = read_tasks_on_conn(conn, 128) {
                        if has_more {
                            acc.source_truncated = true;
                            acc.blind_spots.insert("TASKS_SOURCE_TRUNCATED".to_string());
                        }
                        loaded_tasks = tasks;
                    }
                }
            }
        }
    }

    for task in &loaded_tasks {
        let mut attrs = BTreeMap::new();
        attrs.insert("owner".into(), json!(task.owner));
        attrs.insert("assigned_to".into(), json!(task.assigned_to));
        attrs.insert("priority".into(), json!(task.priority));
        attrs.insert("scope".into(), json!(task.scope));
        attrs.insert("lease_generation".into(), json!(task.lease_generation));
        attrs.insert("intent_anchor".into(), json!(task.intent_anchor));
        let tnid = acc.add_node(
            SemanticEntityKind::Task,
            task.id.clone(),
            task.title.clone(),
            task.status.clone(),
            AuthorityClass::GovernedSource,
            head_anchor.clone(),
            TemporalFacets {
                valid_from: Some(task.updated_at.clone()),
                valid_until: task.completed_at.clone(),
                observed_at: Some(observed_at.clone()),
                recorded_at: Some(task.updated_at.clone()),
                fresh_until: task.lease_expires_at.clone(),
                expires_at: task.lease_expires_at.clone(),
            },
            attrs,
        );
        // Never attach a task to a primary intent solely by map enumeration (#2881).
        let anchor = task.intent_anchor.trim();
        if !anchor.is_empty()
            && let Some(inid) = intent_node_ids.get(anchor)
        {
            acc.add_edge(
                &tnid,
                inid,
                CausalEdgeKind::DerivedFrom,
                RelationshipBasis::ValidatedRef,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("task:{}->intent:{anchor}", task.id)),
            );
        }
    }
    for task in &loaded_tasks {
        let from_nid = scoped_node_id(&repo_id, SemanticEntityKind::Task, &task.id);
        for dep in &task.depends_on {
            let to_nid = scoped_node_id(&repo_id, SemanticEntityKind::Task, dep);
            acc.add_edge(
                &from_nid,
                &to_nid,
                CausalEdgeKind::DependsOn,
                RelationshipBasis::ExplicitFk,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("task_dep:{}->{dep}", task.id)),
            );
        }
        for blocked in &task.blocks {
            let blocked_nid = scoped_node_id(&repo_id, SemanticEntityKind::Task, blocked);
            acc.add_edge(
                &blocked_nid,
                &from_nid,
                CausalEdgeKind::BlockedBy,
                RelationshipBasis::ExplicitFk,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("task_blocks:{}->{blocked}", task.id)),
            );
        }
    }

    // Obligations + obligation_edges
    if let Some((pre_obls, pre_edges, pre_truncated)) = inputs.preloaded_obligations {
        if pre_truncated {
            acc.source_truncated = true;
            acc.blind_spots
                .insert("OBLIGATIONS_SOURCE_TRUNCATED".to_string());
        }
        for obl in pre_obls {
            let mut attrs = BTreeMap::new();
            attrs.insert("intent_ref".into(), json!(obl.intent_ref));
            attrs.insert("risk_tier".into(), json!(obl.risk_tier));
            let onid = acc.add_node(
                SemanticEntityKind::Obligation,
                obl.id.clone(),
                format!("Obligation {} ({})", obl.id, obl.risk_tier),
                obl.status.clone(),
                AuthorityClass::GovernedSource,
                head_anchor.clone(),
                TemporalFacets::observed_now(obl.updated_at.clone(), obl.updated_at.clone()),
                attrs,
            );
            let iref = obl.intent_ref.trim();
            if !iref.is_empty()
                && let Some(inid) = intent_node_ids.get(iref)
            {
                acc.add_edge(
                    &onid,
                    inid,
                    CausalEdgeKind::DerivedFrom,
                    RelationshipBasis::ValidatedRef,
                    head_anchor.clone(),
                    default_temporal.clone(),
                    Some(format!("obligation:{}->intent:{iref}", obl.id)),
                );
            }
        }
        for (from_id, to_id) in pre_edges {
            let from_onid = scoped_node_id(&repo_id, SemanticEntityKind::Obligation, from_id);
            let to_onid = scoped_node_id(&repo_id, SemanticEntityKind::Obligation, to_id);
            acc.add_edge(
                &from_onid,
                &to_onid,
                CausalEdgeKind::DependsOn,
                RelationshipBasis::ExplicitFk,
                head_anchor.clone(),
                default_temporal.clone(),
                Some(format!("obligation_edge:{from_id}->{to_id}")),
            );
        }
    }

    if backend == crate::core::state_backend::StateBackendKind::Sqlite
        && let Some(conn) = inputs.sqlite_conn
    {
        if inputs.preloaded_obligations.is_none() && table_exists_readonly(conn, "obligations") {
            let mut obl_rows: Vec<ScopedObligationRecord> = Vec::new();
            if let Some(focused_intent) = query
                    .focus_intent_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let has_idx: bool = conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='obligation_intent_ref_v1')",
                            [],
                            |r| r.get(0),
                        )
                        .unwrap_or(false);
                    let sql = if has_idx {
                        "SELECT id, intent_ref, risk_tier, status, updated_at FROM obligations INDEXED BY obligation_intent_ref_v1 WHERE intent_ref = ?1 ORDER BY id ASC LIMIT 129"
                    } else {
                        "SELECT id, intent_ref, risk_tier, status, updated_at FROM obligations WHERE intent_ref = ?1 ORDER BY id ASC LIMIT 129"
                    };
                    if let Ok(mut stmt) = conn.prepare(sql)
                        && let Ok(rows) = stmt.query_map([focused_intent], |row| {
                            Ok(ScopedObligationRecord {
                                id: row.get(0)?,
                                intent_ref: row.get(1)?,
                                risk_tier: row.get(2)?,
                                status: row.get(3)?,
                                updated_at: row.get(4)?,
                            })
                        })
                    {
                        obl_rows.extend(rows.flatten());
                    }
                } else if let Ok(mut stmt) = conn.prepare(
                    "SELECT id, intent_ref, risk_tier, status, updated_at FROM obligations ORDER BY id ASC LIMIT 129",
                ) && let Ok(rows) = stmt.query_map([], |row| {
                    Ok(ScopedObligationRecord {
                        id: row.get(0)?,
                        intent_ref: row.get(1)?,
                        risk_tier: row.get(2)?,
                        status: row.get(3)?,
                        updated_at: row.get(4)?,
                    })
                }) {
                    obl_rows.extend(rows.flatten());
                }

            if obl_rows.len() > 128 {
                obl_rows.truncate(128);
                acc.source_truncated = true;
                acc.blind_spots
                    .insert("OBLIGATIONS_SOURCE_TRUNCATED".to_string());
            }
            for obl in &obl_rows {
                let mut attrs = BTreeMap::new();
                attrs.insert("intent_ref".into(), json!(obl.intent_ref));
                attrs.insert("risk_tier".into(), json!(obl.risk_tier));
                let onid = acc.add_node(
                    SemanticEntityKind::Obligation,
                    obl.id.clone(),
                    format!("Obligation {} ({})", obl.id, obl.risk_tier),
                    obl.status.clone(),
                    AuthorityClass::GovernedSource,
                    head_anchor.clone(),
                    TemporalFacets::observed_now(obl.updated_at.clone(), obl.updated_at.clone()),
                    attrs,
                );
                // Never attach an obligation to a primary intent solely by map enumeration (#2881).
                let iref = obl.intent_ref.trim();
                if !iref.is_empty()
                    && let Some(inid) = intent_node_ids.get(iref)
                {
                    acc.add_edge(
                        &onid,
                        inid,
                        CausalEdgeKind::DerivedFrom,
                        RelationshipBasis::ValidatedRef,
                        head_anchor.clone(),
                        default_temporal.clone(),
                        Some(format!("obligation:{}->intent:{iref}", obl.id)),
                    );
                }
            }
            if table_exists_readonly(conn, "obligation_edges")
                    && let Ok(mut estmt) = conn.prepare(
                        "SELECT from_id, to_id FROM obligation_edges ORDER BY from_id ASC, to_id ASC LIMIT 256",
                    )
                    && let Ok(erows) = estmt.query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                {
                    for (from_id, to_id) in erows.flatten() {
                        let from_onid =
                            scoped_node_id(&repo_id, SemanticEntityKind::Obligation, &from_id);
                        let to_onid =
                            scoped_node_id(&repo_id, SemanticEntityKind::Obligation, &to_id);
                        acc.add_edge(
                            &from_onid,
                            &to_onid,
                            CausalEdgeKind::DependsOn,
                            RelationshipBasis::ExplicitFk,
                            head_anchor.clone(),
                            default_temporal.clone(),
                            Some(format!("obligation_edge:{from_id}->{to_id}")),
                        );
                    }
                }
        }

        // Decisions (including structured rejected_alternatives & assumptions from user_note)
        if table_exists_readonly(conn, "decisions")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT id, session_id, question_id, chosen_label, rationale, user_note, created_at FROM decisions ORDER BY created_at DESC, id ASC LIMIT 128",
                    )
                    && let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                        ))
                    })
                {
                    let mut supersedes_links: Vec<(String, String)> = Vec::new();
                    for (did, sid, qid, chosen, rationale, user_note, created_at) in rows.flatten() {
                        let mut attrs = BTreeMap::new();
                        attrs.insert("session_id".into(), json!(sid));
                        attrs.insert("question_id".into(), json!(qid));
                        attrs.insert("chosen_label".into(), json!(chosen));
                        if !rationale.trim().is_empty() {
                            attrs.insert("rationale".into(), json!(redact_secrets(&redact_string(&rationale))));
                        }
                        let parsed_account = rationale
                            .strip_prefix("DECAPOD_MATERIAL_DECISION_V1:")
                            .and_then(|raw| serde_json::from_str::<JsonValue>(raw).ok())
                            .or_else(|| serde_json::from_str::<JsonValue>(&user_note).ok());
                        if let Some(acct) = parsed_account {
                            if let Some(alts) = acct.get("rejected_alternatives") {
                                attrs.insert("rejected_alternatives".into(), alts.clone());
                            }
                            if let Some(alts) = acct.get("alternatives_considered") {
                                attrs.insert("alternatives_considered".into(), alts.clone());
                            }
                            if let Some(assumptions) = acct.get("assumptions") {
                                attrs.insert("assumptions".into(), assumptions.clone());
                            }
                            if let Some(sup) = acct.get("supersedes_decision_id").and_then(JsonValue::as_str) {
                                supersedes_links.push((did.clone(), sup.to_string()));
                            }
                        }
                        let dnid = acc.add_node(
                            SemanticEntityKind::Decision,
                            did.clone(),
                            format!("Decision {qid}: {chosen}"),
                            "recorded",
                            AuthorityClass::DeclaredDecision,
                            head_anchor.clone(),
                            TemporalFacets::observed_now(created_at.clone(), created_at),
                            attrs,
                        );
                        if let Some(inid) = &primary_intent_nid {
                            acc.add_edge(
                                &dnid,
                                inid,
                                CausalEdgeKind::Governs,
                                RelationshipBasis::RecordedAssertion,
                                head_anchor.clone(),
                                default_temporal.clone(),
                                Some(format!("decision:{did}")),
                            );
                        }
                    }
                    for (newer, older) in supersedes_links {
                        let from = scoped_node_id(&repo_id, SemanticEntityKind::Decision, &newer);
                        let to = scoped_node_id(&repo_id, SemanticEntityKind::Decision, &older);
                        acc.add_edge(
                            &from,
                            &to,
                            CausalEdgeKind::Supersedes,
                            RelationshipBasis::ValidatedRef,
                            head_anchor.clone(),
                            default_temporal.clone(),
                            Some(format!("decision:{newer}->supersedes->{older}")),
                        );
                    }
                }

        // Health claims & Proof events
        if table_exists_readonly(conn, "claims")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT id, subject, kind, COALESCE(provenance, ''), created_at FROM claims ORDER BY id ASC LIMIT 128",
                    )
                    && let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    })
                {
                    for (cid, subject, kind, prov, created_at) in rows.flatten() {
                        let mut attrs = BTreeMap::new();
                        attrs.insert("kind".into(), json!(kind));
                        if !prov.is_empty() {
                            attrs.insert("provenance".into(), json!(prov));
                        }
                        acc.add_node(
                            SemanticEntityKind::HealthClaim,
                            cid,
                            subject,
                            "active",
                            AuthorityClass::RecordedAssertion,
                            head_anchor.clone(),
                            TemporalFacets::observed_now(created_at.clone(), created_at),
                            attrs,
                        );
                    }
                }

        if table_exists_readonly(conn, "proof_events")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events ORDER BY ts DESC, event_id ASC LIMIT 128",
                    )
                    && let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    })
                {
                    for (eid, claim_id, ts, surface, result, sla_seconds) in rows.flatten() {
                        let mut attrs = BTreeMap::new();
                        attrs.insert("claim_id".into(), json!(claim_id));
                        attrs.insert("surface".into(), json!(surface));
                        attrs.insert("sla_seconds".into(), json!(sla_seconds));
                        let pnid = acc.add_node(
                            SemanticEntityKind::ProofEvent,
                            eid.clone(),
                            format!("Proof {surface}: {result}"),
                            result.clone(),
                            AuthorityClass::ProofEvidence,
                            head_anchor.clone(),
                            TemporalFacets::observed_now(ts.clone(), ts),
                            attrs,
                        );
                        let claim_nid =
                            scoped_node_id(&repo_id, SemanticEntityKind::HealthClaim, &claim_id);
                        let edge_kind = if result.eq_ignore_ascii_case("fail")
                            || result.eq_ignore_ascii_case("failed")
                        {
                            CausalEdgeKind::Refutes
                        } else {
                            CausalEdgeKind::VerifiedBy
                        };
                        acc.add_edge(
                            &claim_nid,
                            &pnid,
                            edge_kind,
                            RelationshipBasis::ExplicitFk,
                            head_anchor.clone(),
                            default_temporal.clone(),
                            Some(format!("proof_event:{eid}")),
                        );
                    }
                }

        // Knowledge & Federation nodes (including institutional lessons)
        if table_exists_readonly(conn, "knowledge")
            && let Ok(mut stmt) = conn.prepare(
                "SELECT id, title, status, created_at FROM knowledge ORDER BY id ASC LIMIT 128",
            )
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
        {
            for (kid, title, status, created_at) in rows.flatten() {
                acc.add_node(
                    SemanticEntityKind::KnowledgeEntry,
                    kid,
                    title,
                    status,
                    AuthorityClass::AdvisoryKnowledge,
                    head_anchor.clone(),
                    TemporalFacets::observed_now(created_at.clone(), created_at),
                    BTreeMap::new(),
                );
            }
        }

        if table_exists_readonly(conn, "nodes")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT id, node_type, title, status, updated_at FROM nodes ORDER BY id ASC LIMIT 128",
                    )
                    && let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    })
                {
                    for (nid_raw, node_type, title, status, updated_at) in rows.flatten() {
                        let kind = if node_type.eq_ignore_ascii_case("lesson")
                            || node_type.eq_ignore_ascii_case("institutional_lesson")
                        {
                            SemanticEntityKind::InstitutionalLesson
                        } else {
                            SemanticEntityKind::FederationNode
                        };
                        let mut attrs = BTreeMap::new();
                        attrs.insert("node_type".into(), json!(node_type));
                        acc.add_node(
                            kind,
                            nid_raw,
                            title,
                            status,
                            AuthorityClass::AdvisoryKnowledge,
                            head_anchor.clone(),
                            TemporalFacets::observed_now(updated_at.clone(), updated_at),
                            attrs,
                        );
                    }
                }

        // Workunits, Handoffs, Counterexamples, Lesson->Regression closures from unified events table
        if table_exists_readonly(conn, "events")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT event_id, ts, stream, event_type, COALESCE(subject_id, ''), payload
                         FROM events
                         WHERE stream IN ('workunit', 'todo', 'federation', 'verification', 'observations')
                         ORDER BY seq DESC
                         LIMIT 256",
                    )
                    && let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                        ))
                    })
                {
                    for (eid, ts, stream, etype, subject_id, payload_str) in rows.flatten() {
                        let payload: JsonValue =
                            serde_json::from_str(&payload_str).unwrap_or(JsonValue::Null);
                        let ev_temporal = TemporalFacets::observed_now(ts.clone(), ts.clone());
                        if stream == events::WORKUNIT {
                            let wid = if subject_id.is_empty() {
                                eid.clone()
                            } else {
                                subject_id.clone()
                            };
                            let w_anchor = payload
                                .get("commit_sha")
                                .or_else(|| payload.pointer("/payload/commit_sha"))
                                .and_then(JsonValue::as_str)
                                .and_then(|s| {
                                    RevisionAnchor::anchored(
                                        repo_id.clone(),
                                        s,
                                        None,
                                        head_anchor.branch.clone(),
                                        None,
                                    )
                                    .ok()
                                })
                                .unwrap_or_else(|| head_anchor.clone());
                            let wnid = acc.add_node(
                                SemanticEntityKind::WorkUnit,
                                wid.clone(),
                                format!("WorkUnit {wid} ({etype})"),
                                etype.clone(),
                                AuthorityClass::GovernedSource,
                                w_anchor.clone(),
                                ev_temporal.clone(),
                                BTreeMap::new(),
                            );
                            let tnid = scoped_node_id(&repo_id, SemanticEntityKind::Task, &wid);
                            acc.add_edge(
                                &wnid,
                                &tnid,
                                CausalEdgeKind::Implements,
                                RelationshipBasis::ValidatedRef,
                                w_anchor.clone(),
                                ev_temporal.clone(),
                                Some(format!("event:{eid}")),
                            );
                            if let Some(sha) = w_anchor.commit_sha.as_deref()
                                && let Some(cid) = commit_node_ids.get(sha).cloned()
                            {
                                acc.add_edge(
                                    &wnid,
                                    &cid,
                                    CausalEdgeKind::AnchoredTo,
                                    RelationshipBasis::CryptographicBinding,
                                    w_anchor,
                                    ev_temporal,
                                    Some(format!("event:{eid}")),
                                );
                            }
                        } else if etype.contains("handoff") || etype.contains("transfer") {
                            let hnid = acc.add_node(
                                SemanticEntityKind::Handoff,
                                eid.clone(),
                                format!("Handoff {etype}"),
                                "recorded",
                                AuthorityClass::GovernedSource,
                                head_anchor.clone(),
                                ev_temporal.clone(),
                                BTreeMap::new(),
                            );
                            if !subject_id.is_empty() {
                                let tnid =
                                    scoped_node_id(&repo_id, SemanticEntityKind::Task, &subject_id);
                                acc.add_edge(
                                    &tnid,
                                    &hnid,
                                    CausalEdgeKind::HandsOffTo,
                                    RelationshipBasis::WitnessedEffect,
                                    head_anchor.clone(),
                                    ev_temporal,
                                    Some(format!("event:{eid}")),
                                );
                            }
                        } else if etype.contains("counterexample") {
                            acc.add_node(
                                SemanticEntityKind::Counterexample,
                                eid.clone(),
                                format!("Counterexample ({etype})"),
                                "recorded",
                                AuthorityClass::ProofEvidence,
                                head_anchor.clone(),
                                ev_temporal,
                                BTreeMap::new(),
                            );
                        } else if etype == "lesson.regression_task.linked" {
                            let lesson_id = payload
                                .get("lesson_id")
                                .or_else(|| payload.pointer("/payload/lesson_id"))
                                .and_then(JsonValue::as_str)
                                .unwrap_or(&eid);
                            let lesson_summary = payload
                                .get("lesson_summary")
                                .or_else(|| payload.pointer("/payload/lesson_summary"))
                                .and_then(JsonValue::as_str)
                                .unwrap_or("Institutional lesson");
                            let reg_task_id = payload
                                .get("regression_task_id")
                                .or_else(|| payload.pointer("/payload/regression_task_id"))
                                .and_then(JsonValue::as_str);
                            let lnid = acc.add_node(
                                SemanticEntityKind::InstitutionalLesson,
                                lesson_id,
                                lesson_summary,
                                "closed_loop",
                                AuthorityClass::AdvisoryKnowledge,
                                head_anchor.clone(),
                                ev_temporal.clone(),
                                BTreeMap::new(),
                            );
                            if let Some(rtid) = reg_task_id {
                                let tnid = scoped_node_id(&repo_id, SemanticEntityKind::Task, rtid);
                                acc.add_edge(
                                    &tnid,
                                    &lnid,
                                    CausalEdgeKind::LearnsFrom,
                                    RelationshipBasis::ValidatedRef,
                                    head_anchor.clone(),
                                    ev_temporal,
                                    Some(format!("event:{eid}")),
                                );
                            }
                        }
                    }
                }

        // Stratum 5 & 6: Ingested external_observations (if table exists; zero-write!)
        let mut observed_external_count = 0usize;
        if table_exists_readonly(conn, "external_observations")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT observation_id, extension_id, subject_key, domain, entity_kind,
                                commit_sha, hash_alg, branch, tag, anchor_status, unanchored_reason,
                                valid_from, valid_until, observed_at, recorded_at, fresh_until, expires_at,
                                content_sha256, component_kind, component_codec_version, payload_bytes,
                                inline_payload_json
                         FROM external_observations
                         WHERE repo_id = ?1
                         ORDER BY observed_at DESC, observation_id ASC
                         LIMIT 256",
                    )
                    && let Ok(rows) = stmt.query_map(params![repo_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, Option<String>>(6)?,
                            row.get::<_, Option<String>>(7)?,
                            row.get::<_, Option<String>>(8)?,
                            row.get::<_, String>(9)?,
                            row.get::<_, Option<String>>(10)?,
                            row.get::<_, Option<String>>(11)?,
                            row.get::<_, Option<String>>(12)?,
                            row.get::<_, String>(13)?,
                            row.get::<_, String>(14)?,
                            row.get::<_, Option<String>>(15)?,
                            row.get::<_, Option<String>>(16)?,
                            row.get::<_, String>(17)?,
                            row.get::<_, Option<String>>(18)?,
                            row.get::<_, Option<i64>>(19)?,
                            row.get::<_, i64>(20)?,
                            row.get::<_, Option<String>>(21)?,
                        ))
                    })
                {
                    for (
                        obs_id,
                        ext_id,
                        subj_key,
                        domain,
                        ekind_raw,
                        c_sha,
                        h_alg,
                        branch,
                        tag,
                        a_status,
                        unanchored_reason,
                        v_from,
                        v_until,
                        obs_at,
                        rec_at,
                        fresh_until,
                        expires_at,
                        content_sha256,
                        comp_kind,
                        comp_codec,
                        payload_bytes,
                        inline_json,
                    ) in rows.flatten()
                    {
                        observed_external_count += 1;
                        let ekind = SemanticEntityKind::from_str_loose(&ekind_raw)
                            .unwrap_or(SemanticEntityKind::RuntimeSignal);
                        let parsed_alg = h_alg
                            .as_deref()
                            .and_then(|a| CommitHashAlg::from_str_strict(a).ok());
                        let anchor = if a_status == "anchored" {
                            if let Some(sha) = c_sha.as_deref() {
                                RevisionAnchor::anchored(
                                    repo_id.clone(),
                                    sha,
                                    parsed_alg,
                                    branch.clone(),
                                    tag.clone(),
                                )
                                .unwrap_or_else(|e| {
                                    RevisionAnchor::unanchored(
                                        repo_id.clone(),
                                        branch.clone(),
                                        tag.clone(),
                                        e.to_string(),
                                    )
                                })
                            } else {
                                RevisionAnchor::unanchored(
                                    repo_id.clone(),
                                    branch.clone(),
                                    tag.clone(),
                                    "missing commit_sha in stored observation",
                                )
                            }
                        } else {
                            RevisionAnchor::unanchored(
                                repo_id.clone(),
                                branch.clone(),
                                tag.clone(),
                                unanchored_reason
                                    .unwrap_or_else(|| "external signal lacks verified commit SHA".to_string()),
                            )
                        };
                        let payload_val: JsonValue = if let Some(raw) = inline_json {
                            serde_json::from_str(&raw).unwrap_or(JsonValue::Null)
                        } else if let (Some(ck), Some(cv)) = (comp_kind, comp_codec) {
                            conn.query_row(
                                "SELECT stored_bytes FROM storage_components
                                 WHERE component_kind = ?1 AND codec_version = ?2 AND byte_len = ?3 AND content_sha256 = ?4",
                                params![ck, cv, payload_bytes, content_sha256],
                                |r| r.get::<_, Vec<u8>>(0),
                            )
                            .ok()
                            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                            .unwrap_or(JsonValue::Null)
                        } else {
                            JsonValue::Null
                        };
                        let status = payload_val
                            .get("status")
                            .and_then(JsonValue::as_str)
                            .unwrap_or("observed")
                            .to_string();
                        let title = payload_val
                            .get("title")
                            .and_then(JsonValue::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("{domain}:{subj_key}"));
                        let mut attrs = BTreeMap::new();
                        attrs.insert("extension_id".into(), json!(ext_id));
                        attrs.insert("subject_key".into(), json!(subj_key));
                        attrs.insert("domain".into(), json!(domain));
                        attrs.insert("content_sha256".into(), json!(content_sha256));
                        if !payload_val.is_null() {
                            attrs.insert("payload".into(), payload_val.clone());
                        }
                        let obs_temporal = TemporalFacets {
                            valid_from: v_from,
                            valid_until: v_until,
                            observed_at: Some(obs_at),
                            recorded_at: Some(rec_at),
                            fresh_until,
                            expires_at,
                        };
                        let onid = acc.add_node(
                            ekind,
                            obs_id.clone(),
                            title,
                            status,
                            AuthorityClass::AdvisoryKnowledge,
                            anchor.clone(),
                            obs_temporal.clone(),
                            attrs,
                        );
                        // Link anchored external observations to their Commit node
                        if let Some(sha) = anchor.commit_sha.as_deref()
                            && let Some(cid) = commit_node_ids.get(sha).cloned()
                        {
                            acc.add_edge(
                                &onid,
                                &cid,
                                CausalEdgeKind::AnchoredTo,
                                RelationshipBasis::ExternalObservation,
                                anchor.clone(),
                                obs_temporal.clone(),
                                Some(format!("external_observation:{obs_id}")),
                            );
                        }
                        // Link external observations targeting specific source paths or environments
                        if let Some(paths) = payload_val.get("affected_paths").and_then(JsonValue::as_array) {
                            for p in paths.iter().filter_map(JsonValue::as_str) {
                                let fnid =
                                    scoped_node_id(&repo_id, SemanticEntityKind::SourceFile, p);
                                acc.add_edge(
                                    &onid,
                                    &fnid,
                                    CausalEdgeKind::Impacts,
                                    RelationshipBasis::ExternalObservation,
                                    anchor.clone(),
                                    obs_temporal.clone(),
                                    Some(format!("external_observation:{obs_id}")),
                                );
                            }
                        }
                        if let Some(env_name) = payload_val.get("environment").and_then(JsonValue::as_str) {
                            let env_nid = acc.add_node(
                                SemanticEntityKind::Environment,
                                env_name,
                                format!("Environment {env_name}"),
                                "observed",
                                AuthorityClass::AdvisoryKnowledge,
                                anchor.clone(),
                                obs_temporal.clone(),
                                BTreeMap::new(),
                            );
                            let ek = match ekind {
                                SemanticEntityKind::Rollout => CausalEdgeKind::DeployedTo,
                                SemanticEntityKind::RuntimeSignal | SemanticEntityKind::Incident => {
                                    CausalEdgeKind::ObservedIn
                                }
                                _ => CausalEdgeKind::Impacts,
                            };
                            acc.add_edge(
                                &onid,
                                &env_nid,
                                ek,
                                RelationshipBasis::ExternalObservation,
                                anchor.clone(),
                                obs_temporal,
                                Some(format!("external_observation:{obs_id}")),
                            );
                        }
                    }
                }
        if observed_external_count == 0 {
            acc.blind_spots
                .insert("EXTERNAL_SDLC_OBSERVATIONS_ABSENT".to_string());
        }

        // Read persisted causal_edges projection rows if present (strictly read-only!)
        if table_exists_readonly(conn, "causal_edges")
                    && let Ok(mut stmt) = conn.prepare(
                        "SELECT from_kind, from_id, to_kind, to_id, edge_kind, relationship_basis,
                                commit_sha, hash_alg, branch, tag, observed_at, recorded_at, evidence_ref
                         FROM causal_edges
                         WHERE repo_id = ?1 AND grants_readiness = 0
                         ORDER BY edge_id ASC
                         LIMIT 512",
                    )
                    && let Ok(rows) = stmt.query_map(params![repo_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, Option<String>>(6)?,
                            row.get::<_, Option<String>>(7)?,
                            row.get::<_, Option<String>>(8)?,
                            row.get::<_, Option<String>>(9)?,
                            row.get::<_, String>(10)?,
                            row.get::<_, String>(11)?,
                            row.get::<_, Option<String>>(12)?,
                        ))
                    })
                {
                    for (
                        fk,
                        fid,
                        tk,
                        tid,
                        ek_raw,
                        basis_raw,
                        c_sha,
                        h_alg,
                        branch,
                        tag,
                        obs_at,
                        rec_at,
                        ev_ref,
                    ) in rows.flatten()
                    {
                        if let (Some(from_k), Some(to_k), Some(ek)) = (
                            SemanticEntityKind::from_str_loose(&fk),
                            SemanticEntityKind::from_str_loose(&tk),
                            CausalEdgeKind::from_str_loose(&ek_raw),
                        ) {
                            let from_nid = scoped_node_id(&repo_id, from_k, &fid);
                            let to_nid = scoped_node_id(&repo_id, to_k, &tid);
                            let basis = match basis_raw.as_str() {
                                "explicit_fk" => RelationshipBasis::ExplicitFk,
                                "validated_ref" => RelationshipBasis::ValidatedRef,
                                "recorded_assertion" => RelationshipBasis::RecordedAssertion,
                                "witnessed_effect" => RelationshipBasis::WitnessedEffect,
                                "cryptographic_binding" => RelationshipBasis::CryptographicBinding,
                                "external_observation" => RelationshipBasis::ExternalObservation,
                                _ => RelationshipBasis::AdvisoryLink,
                            };
                            let parsed_alg = h_alg
                                .as_deref()
                                .and_then(|a| CommitHashAlg::from_str_strict(a).ok());
                            let anchor = RevisionAnchor::from_optional_sha(
                                repo_id.clone(),
                                c_sha.as_deref(),
                                parsed_alg,
                                branch,
                                tag,
                                true,
                                "edge row unanchored",
                            )
                            .unwrap_or_else(|e| {
                                RevisionAnchor::unanchored(repo_id.clone(), None, None, e.to_string())
                            });
                            acc.add_edge(
                                &from_nid,
                                &to_nid,
                                ek,
                                basis,
                                anchor,
                                TemporalFacets::observed_now(obs_at, rec_at),
                                ev_ref,
                            );
                        }
                    }
                }
    }

    Ok(acc)
}

pub(crate) fn finalize_causal_graph(
    repo_root: &Path,
    query: &CausalGraphQuery,
    snapshot: &ObservationSnapshot,
    acc: GraphAccumulator,
) -> CausalGraph {
    let max_nodes = query.max_nodes.clamp(1, HARD_MAX_GRAPH_NODES);
    let max_edges = query.max_edges.clamp(1, HARD_MAX_GRAPH_EDGES);
    let head_anchor = resolve_head_revision_anchor_readonly(repo_root, snapshot);
    let snapshot_revision = compute_snapshot_revision(snapshot);
    let source_truncated = acc.source_truncated;

    // Apply optional stratum/entity_kind filters deterministically
    let strata_filter: BTreeSet<CausalStratum> = query.strata.iter().copied().collect();
    let kind_filter: BTreeSet<SemanticEntityKind> = query.entity_kinds.iter().copied().collect();

    let mut filtered_nodes: Vec<CausalNode> = acc
        .nodes
        .into_values()
        .filter(|n| strata_filter.is_empty() || strata_filter.contains(&n.stratum))
        .filter(|n| kind_filter.is_empty() || kind_filter.contains(&n.entity_kind))
        .collect();
    filtered_nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    let truncated_nodes = filtered_nodes.len() > max_nodes;
    filtered_nodes.truncate(max_nodes);

    let kept_node_ids: BTreeSet<String> =
        filtered_nodes.iter().map(|n| n.node_id.clone()).collect();
    let mut filtered_edges: Vec<CausalEdge> = acc
        .edges
        .into_values()
        .filter(|e| {
            kept_node_ids.contains(&e.from_node_id) && kept_node_ids.contains(&e.to_node_id)
        })
        .collect();
    filtered_edges.sort_by(|a, b| {
        (&a.from_node_id, a.edge_kind, &a.to_node_id, &a.edge_id).cmp(&(
            &b.from_node_id,
            b.edge_kind,
            &b.to_node_id,
            &b.edge_id,
        ))
    });
    let truncated_edges = filtered_edges.len() > max_edges;
    filtered_edges.truncate(max_edges);

    let mut stratum_counts: BTreeMap<String, usize> = CausalStratum::ALL
        .iter()
        .map(|s| (s.as_str().to_string(), 0usize))
        .collect();
    let mut entity_kind_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut unanchored_nodes = Vec::new();
    for node in &filtered_nodes {
        *stratum_counts
            .entry(node.stratum.as_str().to_string())
            .or_insert(0) += 1;
        *entity_kind_counts
            .entry(node.entity_kind.as_str().to_string())
            .or_insert(0) += 1;
        if !node.revision_anchor.is_anchored() {
            unanchored_nodes.push(node.node_id.clone());
        }
    }

    let graph_digest = compute_graph_digest(&filtered_nodes, &filtered_edges);
    CausalGraph {
        schema_version: CAUSAL_GRAPH_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        grants_current_readiness: false,
        snapshot_id: snapshot.snapshot_id.clone(),
        snapshot_revision,
        revision_anchor: head_anchor,
        stratum_counts,
        entity_kind_counts,
        nodes: filtered_nodes,
        edges: filtered_edges,
        truncated_nodes,
        truncated_edges,
        source_truncated,
        unanchored_nodes,
        blind_spots: acc.blind_spots.into_iter().collect(),
        graph_digest,
    }
}

// ---------------------------------------------------------------------------
// Lazy SQLite Table Initialization & Rebuildable Projection
// ---------------------------------------------------------------------------

/// Lazily ensure `storage_components`, `storage_component_refs`, `causal_edges`,
/// and `external_observations` exist on a writable local SQLite connection.
/// NEVER called by read-only inquisition or observation query paths.
pub fn ensure_causal_graph_tables(conn: &Connection) -> Result<(), DecapodError> {
    conn.execute_batch(schemas::STORAGE_COMPONENTS_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    conn.execute_batch(schemas::STORAGE_COMPONENT_REFS_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    conn.execute_batch(schemas::CAUSAL_EDGES_TABLE_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    conn.execute_batch(schemas::EXTERNAL_OBSERVATIONS_TABLE_SCHEMA)
        .map_err(DecapodError::StorageError)?;
    Ok(())
}

/// Explicitly rebuild the local `causal_edges` projection table from the current
/// repository state (`grants_readiness = 0`).
pub fn rebuild_causal_edges_projection(
    repo_root: &Path,
    data_root: &Path,
) -> Result<usize, DecapodError> {
    if is_cloud_backend(repo_root) {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_REMOTE_TRANSPORT_DELEGATED: local causal_edges SQLite rebuild is disabled on hosted remote backends (zero silent SQLite fallback)".to_string(),
        ));
    }
    let (_snap, graph) = project_causal_graph_readonly(repo_root, &CausalGraphQuery::default())?;
    let db_path = events::canonical_db_path(data_root);
    let conn = Connection::open(&db_path).map_err(DecapodError::StorageError)?;
    ensure_causal_graph_tables(&conn)?;

    let repo_id = graph.revision_anchor.repo_id.clone();
    let node_lookup: BTreeMap<&str, &CausalNode> = graph
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();

    conn.execute(
        "DELETE FROM causal_edges WHERE repo_id = ?1",
        params![repo_id],
    )
    .map_err(DecapodError::StorageError)?;

    let mut written = 0usize;
    for edge in &graph.edges {
        let (Some(from_node), Some(to_node)) = (
            node_lookup.get(edge.from_node_id.as_str()),
            node_lookup.get(edge.to_node_id.as_str()),
        ) else {
            continue;
        };
        let basis_str = serde_json::to_value(edge.relationship_basis)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "advisory_link".to_string());
        conn.execute(
            "INSERT OR REPLACE INTO causal_edges (
                edge_id, repo_id, from_kind, from_id, to_kind, to_id, edge_kind,
                relationship_basis, commit_sha, hash_alg, branch, tag,
                valid_from, valid_until, observed_at, recorded_at, evidence_ref,
                grants_readiness, metadata_json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 0, '{}')",
            params![
                edge.edge_id,
                repo_id,
                from_node.entity_kind.as_str(),
                from_node.entity_id,
                to_node.entity_kind.as_str(),
                to_node.entity_id,
                edge.edge_kind.as_str(),
                basis_str,
                edge.revision_anchor.commit_sha,
                edge.revision_anchor.hash_alg.map(CommitHashAlg::as_str),
                edge.revision_anchor.branch,
                edge.revision_anchor.tag,
                edge.temporal.valid_from,
                edge.temporal.valid_until,
                edge.temporal
                    .observed_at
                    .clone()
                    .unwrap_or_else(time::now_epoch_z),
                edge.temporal
                    .recorded_at
                    .clone()
                    .unwrap_or_else(time::now_epoch_z),
                edge.evidence_ref,
            ],
        )
        .map_err(DecapodError::StorageError)?;
        written += 1;
    }
    Ok(written)
}

// ---------------------------------------------------------------------------
// Local-First, Zero-Egress Observation Ingestion Seam (`decapod observe ingest`)
// ---------------------------------------------------------------------------

/// Input envelope for `decapod observe ingest --file|--stdin` and `observe.ingest` RPC.
/// Aligned with the generic v2 subject-scoped observation transport contract
/// (`(extension_id, subject_key)`, dual SHA-1/SHA-256 anchoring, `grants_readiness = false`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExternalObservationIngestInput {
    #[serde(default = "default_ingest_schema_version")]
    pub schema_version: String,
    pub extension_id: String,
    pub subject_key: String,
    pub domain: String,
    pub entity_kind: String,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub hash_alg: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub valid_until: Option<String>,
    #[serde(default)]
    pub observed_at: Option<String>,
    #[serde(default)]
    pub fresh_until: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
    /// Explicitly checked fail-closed: setting `true` is rejected with `OBSERVATION_AUTHORITY_VIOLATION`.
    #[serde(default)]
    pub grants_readiness: bool,
    pub payload: JsonValue,
}

fn default_ingest_schema_version() -> String {
    OBSERVATION_INGEST_SCHEMA_VERSION.to_string()
}

/// Receipt emitted by `ingest_external_observation`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalObservationIngestReceipt {
    pub schema_version: String,
    pub observation_id: String,
    pub repo_id: String,
    pub extension_id: String,
    pub subject_key: String,
    pub domain: String,
    pub entity_kind: SemanticEntityKind,
    pub stratum: CausalStratum,
    pub revision_anchor: RevisionAnchor,
    pub content_sha256: String,
    pub payload_bytes: usize,
    pub externalized_to_storage_components: bool,
    pub deduplicated_replay: bool,
    pub grants_readiness: bool,
    pub network_egress_performed: bool,
    pub recorded_at: String,
}

fn check_no_secrets_in_text(label: &str, text: &str) -> Result<(), DecapodError> {
    if redact_string(text) != text || redact_secrets(text) != text {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_SECRET_DETECTED: raw secret or credential pattern detected in '{label}'; redact before ingestion"
        )));
    }
    if let Err(reason) = scan_for_credential_leaks(text, &[]) {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_SECRET_DETECTED: credential leak detected in '{label}': {reason}"
        )));
    }
    // Additional fail-closed guard for common token prefixes & private key headers.
    let lower = text.to_ascii_lowercase();
    for marker in [
        "-----begin private key-----",
        "-----begin rsa private key-----",
        "-----begin openssh private key-----",
        "ghp_",
        "github_pat_",
        "sk_live_",
        "akia",
        "xoxb-",
        "bearer eyj",
    ] {
        if lower.contains(marker) {
            return Err(DecapodError::ValidationError(format!(
                "OBSERVATION_SECRET_DETECTED: forbidden credential marker detected in '{label}'"
            )));
        }
    }
    Ok(())
}

fn validate_bounded_label(
    name: &str,
    value: &str,
    max_bytes: usize,
) -> Result<String, DecapodError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_bytes || trimmed.chars().any(|c| c.is_control()) {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_FIELD_INVALID: '{name}' must be 1..={max_bytes} non-control UTF-8 bytes"
        )));
    }
    check_no_secrets_in_text(name, trimmed)?;
    Ok(trimmed.to_string())
}

/// Validate and locally persist a read-only external SDLC observation with zero
/// network egress, strict `CHECK(grants_readiness = 0)`, mandatory secret
/// rejection, explicit `unanchored_sha` honesty, TTL bounds, and automatic
/// `storage_components` externalization for large payloads.
pub fn ingest_external_observation(
    repo_root: &Path,
    data_root: &Path,
    input: &ExternalObservationIngestInput,
    actor: &str,
) -> Result<ExternalObservationIngestReceipt, DecapodError> {
    if input.grants_readiness {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_AUTHORITY_VIOLATION: external observations MUST set grants_readiness = false"
                .to_string(),
        ));
    }
    if is_cloud_backend(repo_root) {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_REMOTE_TRANSPORT_DELEGATED: repository uses a hosted remote backend; local SQLite observation ingestion is refused without silent fallback (remote observation transport is delegated to the v2 authenticated transport contract)"
                .to_string(),
        ));
    }

    let extension_id = validate_bounded_label(
        "extension_id",
        &input.extension_id,
        MAX_OBSERVATION_EXTENSION_ID_BYTES,
    )?;
    let subject_key = validate_bounded_label(
        "subject_key",
        &input.subject_key,
        MAX_OBSERVATION_SUBJECT_KEY_BYTES,
    )?;
    let domain = validate_bounded_label("domain", &input.domain, MAX_OBSERVATION_DOMAIN_BYTES)?;
    let entity_kind = SemanticEntityKind::from_str_loose(&input.entity_kind).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "OBSERVATION_ENTITY_KIND_INVALID: unknown entity_kind '{}'",
            input.entity_kind
        ))
    })?;

    if let Some(ttl) = input.ttl_seconds
        && (ttl <= 0 || ttl > MAX_OBSERVATION_TTL_SECONDS)
    {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_TTL_OUT_OF_BOUNDS: ttl_seconds must be within 1..={MAX_OBSERVATION_TTL_SECONDS}"
        )));
    }

    let payload_bytes_vec = serde_json::to_vec(&input.payload)
        .map_err(|e| DecapodError::ValidationError(format!("OBSERVATION_PAYLOAD_INVALID: {e}")))?;
    if payload_bytes_vec.len() > MAX_OBSERVATION_PAYLOAD_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_PAYLOAD_OVERSIZE: payload is {} bytes (max {MAX_OBSERVATION_PAYLOAD_BYTES} bytes)",
            payload_bytes_vec.len()
        )));
    }
    let payload_text = String::from_utf8(payload_bytes_vec.clone())
        .map_err(|e| DecapodError::ValidationError(format!("OBSERVATION_PAYLOAD_NON_UTF8: {e}")))?;
    check_no_secrets_in_text("payload", &payload_text)?;

    let declared_alg = match input.hash_alg.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(CommitHashAlg::from_str_strict(raw)?),
        _ => None,
    };
    let repo_id = compute_repo_id(repo_root);
    let revision_anchor = RevisionAnchor::from_optional_sha(
        repo_id.clone(),
        input.commit_sha.as_deref(),
        declared_alg,
        input.branch.clone(),
        input.tag.clone(),
        true,
        "external observation ingested without verified commit_sha provenance",
    )?;

    let content_sha256 = canonical_json_sha256(&input.payload)?;
    let recorded_at = time::now_epoch_z();
    let observed_at = input
        .observed_at
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| recorded_at.clone());

    fs::create_dir_all(data_root).map_err(DecapodError::IoError)?;
    let db_path = events::canonical_db_path(data_root);
    let conn = Connection::open(&db_path).map_err(DecapodError::StorageError)?;
    events::ensure_tables(&conn)?;
    ensure_causal_graph_tables(&conn)?;

    // Idempotent replay check on (repo_id, extension_id, subject_key, content_sha256)
    let existing: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT observation_id, recorded_at, component_kind
             FROM external_observations
             WHERE repo_id = ?1 AND extension_id = ?2 AND subject_key = ?3 AND content_sha256 = ?4",
            params![repo_id, extension_id, subject_key, content_sha256],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(DecapodError::StorageError)?;

    if let Some((obs_id, prev_recorded_at, comp_kind)) = existing {
        return Ok(ExternalObservationIngestReceipt {
            schema_version: OBSERVATION_INGEST_SCHEMA_VERSION.to_string(),
            observation_id: obs_id,
            repo_id,
            extension_id,
            subject_key,
            domain,
            entity_kind,
            stratum: entity_kind.stratum(),
            revision_anchor,
            content_sha256,
            payload_bytes: payload_bytes_vec.len(),
            externalized_to_storage_components: comp_kind.is_some(),
            deduplicated_replay: true,
            grants_readiness: false,
            network_egress_performed: false,
            recorded_at: prev_recorded_at,
        });
    }

    let observation_id = format!("obs_{}", ulid::new_ulid());
    let externalize = payload_bytes_vec.len() > INLINE_OBSERVATION_THRESHOLD_BYTES;
    let (comp_kind, comp_codec, inline_json) = if externalize {
        conn.execute(
            "INSERT OR IGNORE INTO storage_components (
                component_kind, codec_version, byte_len, content_sha256, stored_bytes, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                EXTERNAL_OBSERVATION_COMPONENT_KIND,
                EXTERNAL_OBSERVATION_COMPONENT_CODEC_VERSION,
                payload_bytes_vec.len() as i64,
                content_sha256,
                payload_bytes_vec.as_slice(),
                recorded_at,
            ],
        )
        .map_err(DecapodError::StorageError)?;
        conn.execute(
            "INSERT OR IGNORE INTO storage_component_refs (
                ref_scope, ref_id, component_kind, codec_version, byte_len, content_sha256
            ) VALUES ('external_observation', ?1, ?2, ?3, ?4, ?5)",
            params![
                observation_id,
                EXTERNAL_OBSERVATION_COMPONENT_KIND,
                EXTERNAL_OBSERVATION_COMPONENT_CODEC_VERSION,
                payload_bytes_vec.len() as i64,
                content_sha256,
            ],
        )
        .map_err(DecapodError::StorageError)?;
        (
            Some(EXTERNAL_OBSERVATION_COMPONENT_KIND.to_string()),
            Some(EXTERNAL_OBSERVATION_COMPONENT_CODEC_VERSION),
            None,
        )
    } else {
        (None, None, Some(payload_text))
    };

    conn.execute(
        "INSERT INTO external_observations (
            observation_id, repo_id, extension_id, subject_key, domain, entity_kind,
            schema_version, commit_sha, hash_alg, branch, tag, anchor_status, unanchored_reason,
            valid_from, valid_until, observed_at, recorded_at, fresh_until, expires_at,
            ttl_seconds, content_sha256, payload_bytes, component_kind, component_codec_version,
            inline_payload_json, grants_readiness
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18, ?19,
            ?20, ?21, ?22, ?23, ?24,
            ?25, 0
        )",
        params![
            observation_id,
            repo_id,
            extension_id,
            subject_key,
            domain,
            entity_kind.as_str(),
            input.schema_version,
            revision_anchor.commit_sha,
            revision_anchor.hash_alg.map(CommitHashAlg::as_str),
            revision_anchor.branch,
            revision_anchor.tag,
            revision_anchor.anchor_status.as_str(),
            revision_anchor.unanchored_reason,
            input.valid_from,
            input.valid_until,
            observed_at,
            recorded_at,
            input.fresh_until,
            input.expires_at,
            input.ttl_seconds,
            content_sha256,
            payload_bytes_vec.len() as i64,
            comp_kind,
            comp_codec,
            inline_json,
        ],
    )
    .map_err(DecapodError::StorageError)?;

    let _ = events::append_on_conn(
        &conn,
        events::OBSERVATIONS,
        &json!({
            "event_id": format!("ev_obs_{}", ulid::new_ulid()),
            "event_type": "observation.ingested",
            "observation_id": observation_id,
            "extension_id": extension_id,
            "subject_key": subject_key,
            "domain": domain,
            "entity_kind": entity_kind.as_str(),
            "anchor_status": revision_anchor.anchor_status.as_str(),
            "grants_readiness": false,
            "ts": recorded_at,
            "actor": actor,
        }),
    );

    Ok(ExternalObservationIngestReceipt {
        schema_version: OBSERVATION_INGEST_SCHEMA_VERSION.to_string(),
        observation_id,
        repo_id,
        extension_id,
        subject_key,
        domain,
        entity_kind,
        stratum: entity_kind.stratum(),
        revision_anchor,
        content_sha256,
        payload_bytes: payload_bytes_vec.len(),
        externalized_to_storage_components: externalize,
        deduplicated_replay: false,
        grants_readiness: false,
        network_egress_performed: false,
        recorded_at,
    })
}

pub fn render_causal_graph_human(graph: &CausalGraph) -> String {
    format!(
        "Decapod Causal Graph ({})\n  snapshot_id: {} | revision: {}\n  anchor: repo={} sha={} alg={} status={}\n  nodes: {} | edges: {} | unanchored: {} | blind_spots: {} | grants_current_readiness: {}\n  digest: {}\n",
        graph.schema_version,
        graph.snapshot_id,
        graph.snapshot_revision,
        graph.revision_anchor.repo_id,
        graph
            .revision_anchor
            .commit_sha
            .as_deref()
            .unwrap_or("<unanchored_sha>"),
        graph
            .revision_anchor
            .hash_alg
            .map(CommitHashAlg::as_str)
            .unwrap_or("<none>"),
        graph.revision_anchor.anchor_status.as_str(),
        graph.nodes.len(),
        graph.edges.len(),
        graph.unanchored_nodes.len(),
        graph.blind_spots.len(),
        graph.grants_current_readiness,
        graph.graph_digest,
    )
}
