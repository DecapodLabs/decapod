use crate::core::capsule_policy::CapsulePolicyBinding;
use crate::core::{
    assets, docs, error,
    project_specs::{config_input_hash, repo_signal_fingerprint, spec_input_hash},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContextCapsuleSource {
    pub path: String,
    pub section: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContextCapsuleSnippet {
    pub source_path: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeterministicContextCapsule {
    #[serde(default = "capsule_schema_version_default")]
    pub schema_version: String,
    pub topic: String,
    pub scope: String,
    pub task_id: Option<String>,
    pub workunit_id: Option<String>,
    pub sources: Vec<ContextCapsuleSource>,
    pub snippets: Vec<ContextCapsuleSnippet>,
    #[serde(default)]
    pub resolved_authority: Vec<assets::ResolvedOverrideEvidence>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub policy: CapsulePolicyBinding,
    pub capsule_hash: String,
    #[serde(default)]
    pub repo_signal_fingerprint: String,
    #[serde(default)]
    pub config_input_hash: String,
    #[serde(default)]
    pub spec_input_hash: String,
    /// Absent in legacy v1.2 capsules; omission preserves their canonical hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<docs::ContextSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge: Option<crate::plugins::knowledge::KnowledgeContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governed_plan: Option<crate::core::rpc::GovernedPlanContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
    /// Optional bounded read-only inquisition envelopes (#2447). Absent when omitted, preserving legacy capsule hashes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inquisition_results: Option<Vec<crate::core::inquisition::InquisitionEnvelope>>,
}

impl DeterministicContextCapsule {
    fn canonicalized_without_hash(&self) -> CanonicalCapsule {
        let mut sources = self.sources.clone();
        sources.sort();
        sources.dedup();

        let mut snippets = self.snippets.clone();
        snippets.sort();
        snippets.dedup();

        let mut capabilities = self.capabilities.clone();
        capabilities.sort();
        capabilities.dedup();

        CanonicalCapsule {
            schema_version: self.schema_version.clone(),
            topic: self.topic.clone(),
            scope: self.scope.clone(),
            task_id: self.task_id.clone(),
            workunit_id: self.workunit_id.clone(),
            sources,
            snippets,
            resolved_authority: self.resolved_authority.clone(),
            capabilities,
            policy: self.policy.clone(),
            config_input_hash: self.config_input_hash.clone(),
            spec_input_hash: self.spec_input_hash.clone(),
            selection: self.selection.clone(),
            knowledge: self.knowledge.clone(),
            governed_plan: self.governed_plan.clone(),
            authority_chain: self.authority_chain.clone(),
            inquisition_results: self.inquisition_results.clone(),
        }
    }

    pub fn canonical_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(&self.canonicalized_without_hash())
    }

    pub fn computed_hash_hex(&self) -> Result<String, serde_json::Error> {
        let bytes = self.canonical_json_bytes()?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        Ok(format!("{:x}", hasher.finalize()))
    }

    pub fn with_recomputed_hash(&self) -> Result<Self, serde_json::Error> {
        let mut out = self.clone();
        out.capsule_hash = out.computed_hash_hex()?;
        Ok(out)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CanonicalCapsule {
    #[serde(skip_serializing_if = "Option::is_none")]
    governed_plan: Option<crate::core::rpc::GovernedPlanContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    knowledge: Option<crate::plugins::knowledge::KnowledgeContext>,
    schema_version: String,
    topic: String,
    scope: String,
    task_id: Option<String>,
    workunit_id: Option<String>,
    sources: Vec<ContextCapsuleSource>,
    snippets: Vec<ContextCapsuleSnippet>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    resolved_authority: Vec<assets::ResolvedOverrideEvidence>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    capabilities: Vec<String>,
    policy: CapsulePolicyBinding,
    #[serde(skip_serializing_if = "String::is_empty")]
    config_input_hash: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    spec_input_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<docs::ContextSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inquisition_results: Option<Vec<crate::core::inquisition::InquisitionEnvelope>>,
}

fn capsule_schema_version_default() -> String {
    "1.2.0".to_string()
}

pub fn query_embedded_capsule(
    repo_root: &Path,
    topic: &str,
    scope: &str,
    task_id: Option<&str>,
    workunit_id: Option<&str>,
    limit: usize,
) -> Result<DeterministicContextCapsule, error::DecapodError> {
    query_embedded_capsule_governed(
        repo_root,
        topic,
        scope,
        task_id,
        workunit_id,
        limit,
        CapsulePolicyBinding::default(),
    )
}

pub fn query_embedded_capsule_governed(
    repo_root: &Path,
    topic: &str,
    scope: &str,
    task_id: Option<&str>,
    workunit_id: Option<&str>,
    limit: usize,
    policy: CapsulePolicyBinding,
) -> Result<DeterministicContextCapsule, error::DecapodError> {
    validate_scope(scope)?;
    if topic.trim().is_empty() || topic.len() > 4096 {
        return Err(error::DecapodError::ValidationError(
            "topic must contain 1..=4096 UTF-8 bytes".to_string(),
        ));
    }
    let authority_resolution = crate::core::org_overlay::resolve_authority_chain(repo_root)?;
    let resolved_authority = authority_resolution.evidence;

    let context =
        docs::resolve_scoped_context(repo_root, Some(topic), None, &[], &[], limit, Some(scope));

    let mut sources = Vec::new();
    let mut snippets = Vec::new();
    for fragment in context.fragments {
        let source_path = fragment
            .r#ref
            .split('#')
            .next()
            .unwrap_or(fragment.r#ref.as_str())
            .to_string();
        sources.push(ContextCapsuleSource {
            path: source_path.clone(),
            section: fragment.title.clone(),
        });
        snippets.push(ContextCapsuleSnippet {
            source_path,
            text: fragment.excerpt.trim().to_string(),
        });
    }

    let capsule = DeterministicContextCapsule {
        governed_plan: Some(crate::governed_plan_context(repo_root, task_id)?),
        knowledge: Some(crate::plugins::knowledge::resolve_context(
            &crate::core::store::Store {
                kind: crate::core::store::StoreKind::Repo,
                root: crate::core::store::find_governance_root(repo_root).join(".decapod/data"),
            },
            repo_root,
            Some(topic),
            task_id,
            &[],
            None,
        )?),
        authority_chain: Some(authority_resolution.chain),
        inquisition_results: None,
        schema_version: "1.4.0".to_string(),
        topic: topic.to_string(),
        scope: scope.to_string(),
        task_id: task_id.map(str::to_string),
        workunit_id: workunit_id.map(str::to_string),
        sources,
        snippets,
        resolved_authority,
        capabilities: declared_capabilities(repo_root),
        policy,
        capsule_hash: String::new(),
        repo_signal_fingerprint: repo_signal_fingerprint(repo_root).unwrap_or_default(),
        config_input_hash: config_input_hash(repo_root).unwrap_or_default(),
        spec_input_hash: spec_input_hash(repo_root).unwrap_or_default(),
        selection: Some(context.selection),
    };

    let mut capsule = capsule.with_recomputed_hash().map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to canonicalize context capsule: {e}"))
    })?;
    if serde_json::to_vec_pretty(&capsule)
        .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
        .len()
        > docs::MAX_CONTEXT_ENVELOPE_BYTES
    {
        // Gracefully abstain on knowledge payload under tight serialized budgets (#2626),
        // preserving conflicts and bounded omission counts rather than hard-crashing.
        if let Some(ref mut k) = capsule.knowledge {
            let omitted = k.records.len();
            k.records.clear();
            k.content_bytes = 0;
            if omitted > 0 {
                *k.excluded.entry("budget_truncated".into()).or_default() += omitted;
            }
            k.status = "abstained_tiny_budget".into();
        }
        capsule = capsule.with_recomputed_hash().map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "failed to canonicalize abstained context capsule: {e}"
            ))
        })?;
        if serde_json::to_vec_pretty(&capsule)
            .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
            .len()
            > docs::MAX_CONTEXT_ENVELOPE_BYTES
        {
            return Err(error::DecapodError::ValidationError(
                "CONTEXT_BUDGET_EXCEEDED: complete capsule exceeds 262144 bytes".into(),
            ));
        }
    }
    Ok(capsule)
}

/// Build a deterministic context capsule optionally enriched with bounded
/// read-only inquisition envelopes (`#2447`).
#[allow(clippy::too_many_arguments)]
pub fn query_embedded_capsule_with_inquisitions(
    repo_root: &Path,
    topic: &str,
    scope: &str,
    task_id: Option<&str>,
    workunit_id: Option<&str>,
    limit: usize,
    policy: CapsulePolicyBinding,
    inquisition_queries: &[crate::core::inquisition::InquisitionQuerySpec],
) -> Result<DeterministicContextCapsule, error::DecapodError> {
    let mut capsule = query_embedded_capsule_governed(
        repo_root,
        topic,
        scope,
        task_id,
        workunit_id,
        limit,
        policy,
    )?;
    if !inquisition_queries.is_empty() {
        let results = crate::core::inquisition::execute_bounded_inquisition_batch(
            repo_root,
            inquisition_queries,
        )?;
        capsule.inquisition_results = Some(results);
        capsule = capsule.with_recomputed_hash().map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "failed to canonicalize context capsule with inquisitions: {e}"
            ))
        })?;
        if serde_json::to_vec_pretty(&capsule)
            .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
            .len()
            > docs::MAX_CONTEXT_ENVELOPE_BYTES
        {
            return Err(error::DecapodError::ValidationError(
                "CONTEXT_BUDGET_EXCEEDED: complete capsule with inquisitions exceeds 262144 bytes"
                    .into(),
            ));
        }
    }
    Ok(capsule)
}

fn declared_capabilities(repo_root: &Path) -> Vec<String> {
    let mut capabilities = crate::cli::DecapodProjectConfig::load(repo_root)
        .map(|config| config.repo.capabilities)
        .unwrap_or_default();
    capabilities.sort();
    capabilities.dedup();
    capabilities
}

fn validate_scope(scope: &str) -> Result<(), error::DecapodError> {
    match scope {
        "core" | "interfaces" | "plugins" | "specs" | "operations" | "runbooks" => Ok(()),
        _ => Err(error::DecapodError::ValidationError(format!(
            "invalid scope '{scope}': expected one of core|interfaces|plugins|specs|operations|runbooks"
        ))),
    }
}

pub fn context_capsules_dir(project_root: &Path) -> PathBuf {
    project_root
        .join(".decapod")
        .join("managed")
        .join("context")
}

pub fn context_capsule_path(project_root: &Path, capsule: &DeterministicContextCapsule) -> PathBuf {
    let file_stem = if let Some(workunit_id) = capsule.workunit_id.as_ref() {
        workunit_id.clone()
    } else if let Some(task_id) = capsule.task_id.as_ref() {
        task_id.clone()
    } else {
        let input = format!("{}::{}", capsule.scope, capsule.topic);
        let mut hasher = Sha256::new();
        hasher.update(input.as_bytes());
        let digest = format!("{:x}", hasher.finalize());
        format!("{}-{}", capsule.scope, &digest[..12])
    };
    context_capsules_dir(project_root).join(format!("{file_stem}.json"))
}

pub fn write_context_capsule(
    project_root: &Path,
    capsule: &DeterministicContextCapsule,
) -> Result<PathBuf, error::DecapodError> {
    let normalized = capsule.with_recomputed_hash().map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to canonicalize context capsule: {e}"))
    })?;
    if serde_json::to_vec_pretty(&capsule)
        .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
        .len()
        > docs::MAX_CONTEXT_ENVELOPE_BYTES
    {
        return Err(error::DecapodError::ValidationError(
            "CONTEXT_BUDGET_EXCEEDED: complete capsule exceeds 262144 bytes".into(),
        ));
    }
    let path = context_capsule_path(project_root, &normalized);
    let parent = path.parent().ok_or_else(|| {
        error::DecapodError::ValidationError("invalid context capsule parent path".to_string())
    })?;
    crate::core::fs_permissions::ensure_private_dir(parent)
        .map_err(error::DecapodError::IoError)?;
    let bytes = serde_json::to_vec_pretty(&normalized).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize context capsule: {e}"))
    })?;
    crate::core::fs_permissions::write_private(&path, bytes)
        .map_err(error::DecapodError::IoError)?;
    Ok(path)
}

// ============================================================================
// BOUNDED SOURCE-BOUND ARCHITECTURAL MICROGRAPHS & HANDOFF LINEAGE (#2040)
// ============================================================================

pub const MICROGRAPH_SCHEMA_VERSION: &str = "decapod.context-micrograph.v1";
pub const DEFAULT_MICROGRAPH_MAX_NODES: usize = 32;
pub const HARD_MICROGRAPH_MAX_NODES: usize = 128;
pub const DEFAULT_MICROGRAPH_MAX_EDGES: usize = 64;
pub const HARD_MICROGRAPH_MAX_EDGES: usize = 256;
pub const DEFAULT_MICROGRAPH_MAX_HANDOFFS: usize = 16;

/// Strict epistemic classification separating primary sources from decisions,
/// agent explanations, and inferred relationships (#2040).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum MicrographSourceKind {
    DirectPrimarySource,
    AuthorizedDecision,
    AgentDeclaredExplanation,
    InferredRelationship,
}

/// Lifecycle state of a micrograph node so superseded or contradictory history
/// remains inspectable without masquerading as currently operative.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MicrographNodeStatus {
    Current,
    Superseded {
        superseded_by: String,
    },
    Contradicted {
        conflicting_node_id: String,
        note: String,
    },
    Unverified,
}

/// Verification status of a primary-source locator checked against the repository (#2040).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PrimarySourceStatus {
    VerifiedCurrent {
        observed_sha256: String,
    },
    ChangedSinceCapture {
        expected_sha256: String,
        observed_sha256: String,
    },
    Missing,
    Revoked {
        reason: String,
    },
    Redacted {
        reason: String,
    },
    Inaccessible {
        reason: String,
    },
}

/// Bounded primary-source locator preserved across agent-to-agent handoffs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrimarySourceLocator {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    pub status: PrimarySourceStatus,
    /// Always `false`: citing or retelling a locator never establishes authority by itself.
    pub citation_establishes_authority: bool,
}

/// One typed node in a bounded subsystem architectural micrograph (#2040).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MicrographNode {
    pub id: String,
    /// One of `intent`, `constraint`, `decision`, `rule`, `assumption`, `evidence`.
    pub category: String,
    pub summary: String,
    pub source_kind: MicrographSourceKind,
    pub status: MicrographNodeStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives_considered: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primary_sources: Vec<PrimarySourceLocator>,
    pub recorded_by: String,
    /// Number of times this explanation was retold across handoffs (metadata only; never elevates authority).
    pub retelling_count: u32,
}

/// Directed typed relationship inside a subsystem micrograph.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MicrographEdge {
    pub from_id: String,
    pub to_id: String,
    pub relation: String,
    pub source_kind: MicrographSourceKind,
    pub basis: String,
}

/// Explicit disclosure of missing, changed, revoked, redacted, or truncated sources.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MicrographGap {
    pub code: String,
    pub subject: String,
    pub detail: String,
}

/// Bounded cross-agent handoff lineage record preserving primary-source locators.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffLineageEntry {
    pub sequence: usize,
    pub from_agent: String,
    pub to_agent: String,
    pub note: String,
    pub preserved_source_paths: Vec<String>,
}

/// Explicit budget enforcement summary for a bounded micrograph.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MicrographBudgetReport {
    pub max_nodes: usize,
    pub max_edges: usize,
    pub total_nodes_before_cap: usize,
    pub returned_nodes: usize,
    pub total_edges_before_cap: usize,
    pub returned_edges: usize,
    pub truncated: bool,
}

/// Caller input for assembling a bounded subsystem architectural micrograph (#2040).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicrographRequest {
    pub subsystem_id: String,
    pub repo_id: String,
    pub head_revision: String,
    pub nodes: Vec<MicrographNode>,
    pub edges: Vec<MicrographEdge>,
    #[serde(default)]
    pub revoked_paths: Vec<String>,
    #[serde(default = "default_micrograph_max_nodes")]
    pub max_nodes: usize,
    #[serde(default = "default_micrograph_max_edges")]
    pub max_edges: usize,
}

fn default_micrograph_max_nodes() -> usize {
    DEFAULT_MICROGRAPH_MAX_NODES
}

fn default_micrograph_max_edges() -> usize {
    DEFAULT_MICROGRAPH_MAX_EDGES
}

/// Derived, source-bound architectural micrograph for cross-agent reconstruction (#2040).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubsystemMicrograph {
    pub schema_version: String,
    pub subsystem_id: String,
    pub repo_id: String,
    pub head_revision: String,
    /// Always `true`: a micrograph is a derived projection, never the sole authoritative source.
    pub is_derived_projection: bool,
    /// Always `false`: reading or handing off a micrograph never grants execution authority.
    pub grants_execution_authority: bool,
    pub nodes: Vec<MicrographNode>,
    pub edges: Vec<MicrographEdge>,
    pub known_gaps: Vec<MicrographGap>,
    pub handoff_lineage: Vec<HandoffLineageEntry>,
    pub budget: MicrographBudgetReport,
    pub micrograph_digest: String,
}

fn is_unsafe_or_secret_micrograph_path(rel: &str) -> Option<&'static str> {
    let trimmed = rel.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        return Some("Path traversal or absolute locator rejected fail-closed");
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".env")
        || lower.contains("/.env")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.contains("secrets/")
        || lower.contains("credentials")
    {
        return Some("Secret-sensitive primary source redacted");
    }
    None
}

fn sha256_bytes_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

fn verify_primary_source_locator(
    repo_root: &Path,
    loc: &PrimarySourceLocator,
    revoked_paths: &[String],
    gaps: &mut Vec<MicrographGap>,
) -> PrimarySourceLocator {
    let norm = loc.path.trim().to_string();
    if revoked_paths.iter().any(|r| r.trim() == norm) {
        let reason = "Primary source explicitly revoked".to_string();
        gaps.push(MicrographGap {
            code: "PRIMARY_SOURCE_REVOKED".to_string(),
            subject: norm.clone(),
            detail: reason.clone(),
        });
        return PrimarySourceLocator {
            path: norm,
            revision: loc.revision.clone(),
            expected_sha256: loc.expected_sha256.clone(),
            status: PrimarySourceStatus::Revoked { reason },
            citation_establishes_authority: false,
        };
    }

    if let Some(reason) = is_unsafe_or_secret_micrograph_path(&norm) {
        let is_secret = reason.contains("Secret");
        gaps.push(MicrographGap {
            code: if is_secret {
                "PRIMARY_SOURCE_REDACTED".to_string()
            } else {
                "PRIMARY_SOURCE_INACCESSIBLE".to_string()
            },
            subject: norm.clone(),
            detail: reason.to_string(),
        });
        return PrimarySourceLocator {
            path: norm,
            revision: loc.revision.clone(),
            expected_sha256: loc.expected_sha256.clone(),
            status: if is_secret {
                PrimarySourceStatus::Redacted {
                    reason: reason.to_string(),
                }
            } else {
                PrimarySourceStatus::Inaccessible {
                    reason: reason.to_string(),
                }
            },
            citation_establishes_authority: false,
        };
    }

    let full = repo_root.join(&norm);
    match std::fs::read(&full) {
        Ok(bytes) => {
            let observed = sha256_bytes_prefixed(&bytes);
            if let Some(expected) = loc.expected_sha256.as_deref().map(str::trim)
                && !expected.is_empty()
                && expected != observed
            {
                gaps.push(MicrographGap {
                    code: "PRIMARY_SOURCE_CHANGED".to_string(),
                    subject: norm.clone(),
                    detail: format!(
                        "Primary source digest changed since capture (expected {expected}, observed {observed})."
                    ),
                });
                PrimarySourceLocator {
                    path: norm,
                    revision: loc.revision.clone(),
                    expected_sha256: Some(expected.to_string()),
                    status: PrimarySourceStatus::ChangedSinceCapture {
                        expected_sha256: expected.to_string(),
                        observed_sha256: observed,
                    },
                    citation_establishes_authority: false,
                }
            } else {
                PrimarySourceLocator {
                    path: norm,
                    revision: loc.revision.clone(),
                    expected_sha256: Some(observed.clone()),
                    status: PrimarySourceStatus::VerifiedCurrent {
                        observed_sha256: observed,
                    },
                    citation_establishes_authority: false,
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            gaps.push(MicrographGap {
                code: "PRIMARY_SOURCE_MISSING".to_string(),
                subject: norm.clone(),
                detail: "Primary source file does not exist in repository checkout.".to_string(),
            });
            PrimarySourceLocator {
                path: norm,
                revision: loc.revision.clone(),
                expected_sha256: loc.expected_sha256.clone(),
                status: PrimarySourceStatus::Missing,
                citation_establishes_authority: false,
            }
        }
        Err(err) => {
            let reason = format!("Unable to read primary source: {err}");
            gaps.push(MicrographGap {
                code: "PRIMARY_SOURCE_INACCESSIBLE".to_string(),
                subject: norm.clone(),
                detail: reason.clone(),
            });
            PrimarySourceLocator {
                path: norm,
                revision: loc.revision.clone(),
                expected_sha256: loc.expected_sha256.clone(),
                status: PrimarySourceStatus::Inaccessible { reason },
                citation_establishes_authority: false,
            }
        }
    }
}

fn compute_micrograph_digest(graph: &SubsystemMicrograph) -> String {
    let encoded = serde_json::to_vec(&(
        &graph.schema_version,
        &graph.subsystem_id,
        &graph.repo_id,
        &graph.head_revision,
        &graph.nodes,
        &graph.edges,
        &graph.known_gaps,
        &graph.handoff_lineage,
        &graph.budget,
    ))
    .unwrap_or_default();
    sha256_bytes_prefixed(&encoded)
}

/// Assemble a bounded, deterministic, source-verified subsystem architectural micrograph (#2040).
pub fn build_subsystem_micrograph(
    repo_root: &Path,
    request: &MicrographRequest,
) -> Result<SubsystemMicrograph, error::DecapodError> {
    if request.subsystem_id.trim().is_empty() || request.repo_id.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "MicrographRequest requires non-empty subsystem_id and repo_id.".into(),
        ));
    }

    let max_nodes = request.max_nodes.clamp(1, HARD_MICROGRAPH_MAX_NODES);
    let max_edges = request.max_edges.clamp(1, HARD_MICROGRAPH_MAX_EDGES);
    let mut known_gaps: Vec<MicrographGap> = Vec::new();

    // Verify primary-source locators for every node; never allow a DirectPrimarySource
    // node to claim validity without at least one verified locator.
    let mut verified_nodes: Vec<MicrographNode> = request
        .nodes
        .iter()
        .cloned()
        .map(|mut node| {
            let checked_sources: Vec<PrimarySourceLocator> = node
                .primary_sources
                .iter()
                .map(|loc| {
                    verify_primary_source_locator(
                        repo_root,
                        loc,
                        &request.revoked_paths,
                        &mut known_gaps,
                    )
                })
                .collect();
            if node.source_kind == MicrographSourceKind::DirectPrimarySource
                && !checked_sources
                    .iter()
                    .any(|s| matches!(s.status, PrimarySourceStatus::VerifiedCurrent { .. }))
            {
                known_gaps.push(MicrographGap {
                    code: "UNVERIFIED_PRIMARY_NODE".to_string(),
                    subject: node.id.clone(),
                    detail:
                        "DirectPrimarySource node has no currently verified primary source locator."
                            .to_string(),
                });
                node.status = MicrographNodeStatus::Unverified;
            }
            node.primary_sources = checked_sources;
            node
        })
        .collect();

    // Deterministic priority ordering:
    // 1. Current before Contradicted/Unverified/Superseded
    // 2. DirectPrimarySource -> AuthorizedDecision -> AgentDeclaredExplanation -> InferredRelationship
    // 3. Stable ID tiebreaker
    verified_nodes.sort_by(|a, b| {
        let rank_status = |s: &MicrographNodeStatus| match s {
            MicrographNodeStatus::Current => 0u8,
            MicrographNodeStatus::Contradicted { .. } => 1u8,
            MicrographNodeStatus::Unverified => 2u8,
            MicrographNodeStatus::Superseded { .. } => 3u8,
        };
        rank_status(&a.status)
            .cmp(&rank_status(&b.status))
            .then_with(|| a.source_kind.cmp(&b.source_kind))
            .then_with(|| a.id.cmp(&b.id))
    });

    let total_nodes_before_cap = verified_nodes.len();
    let mut truncated = false;
    if verified_nodes.len() > max_nodes {
        verified_nodes.truncate(max_nodes);
        truncated = true;
        known_gaps.push(MicrographGap {
            code: "MICROGRAPH_NODE_BUDGET_TRUNCATED".to_string(),
            subject: request.subsystem_id.clone(),
            detail: format!(
                "Node list bounded to {max_nodes} of {total_nodes_before_cap} candidate nodes."
            ),
        });
    }

    let kept_ids: std::collections::BTreeSet<&str> =
        verified_nodes.iter().map(|n| n.id.as_str()).collect();
    let mut edges: Vec<MicrographEdge> = request
        .edges
        .iter()
        .filter(|e| kept_ids.contains(e.from_id.as_str()) && kept_ids.contains(e.to_id.as_str()))
        .cloned()
        .collect();
    edges.sort_by(|a, b| {
        a.source_kind
            .cmp(&b.source_kind)
            .then_with(|| a.from_id.cmp(&b.from_id))
            .then_with(|| a.to_id.cmp(&b.to_id))
            .then_with(|| a.relation.cmp(&b.relation))
    });
    let total_edges_before_cap = edges.len();
    if edges.len() > max_edges {
        edges.truncate(max_edges);
        truncated = true;
        known_gaps.push(MicrographGap {
            code: "MICROGRAPH_EDGE_BUDGET_TRUNCATED".to_string(),
            subject: request.subsystem_id.clone(),
            detail: format!("Edge list bounded to {max_edges} of {total_edges_before_cap} edges."),
        });
    }

    let budget = MicrographBudgetReport {
        max_nodes,
        max_edges,
        total_nodes_before_cap,
        returned_nodes: verified_nodes.len(),
        total_edges_before_cap,
        returned_edges: edges.len(),
        truncated,
    };

    let mut graph = SubsystemMicrograph {
        schema_version: MICROGRAPH_SCHEMA_VERSION.to_string(),
        subsystem_id: request.subsystem_id.trim().to_string(),
        repo_id: request.repo_id.trim().to_string(),
        head_revision: request.head_revision.trim().to_string(),
        is_derived_projection: true,
        grants_execution_authority: false,
        nodes: verified_nodes,
        edges,
        known_gaps,
        handoff_lineage: Vec::new(),
        budget,
        micrograph_digest: String::new(),
    };
    graph.micrograph_digest = compute_micrograph_digest(&graph);

    if serde_json::to_vec(&graph)
        .map_err(|e| error::DecapodError::ValidationError(format!("micrograph encoding: {e}")))?
        .len()
        > docs::MAX_CONTEXT_ENVELOPE_BYTES
    {
        return Err(error::DecapodError::ValidationError(
            "MICROGRAPH_BUDGET_EXCEEDED: serialized micrograph exceeds 262144 bytes".into(),
        ));
    }

    Ok(graph)
}

/// Re-verify a micrograph's primary-source locators across an isolated agent-to-agent handoff (#2040).
///
/// Preserves bounded primary-source locators, surfaces any files that changed/disappeared/were revoked
/// since capture, increments `retelling_count` without EVER elevating `source_kind`, and enforces
/// bounded handoff lineage length.
pub fn handoff_micrograph(
    parent: &SubsystemMicrograph,
    repo_root: &Path,
    from_agent: &str,
    to_agent: &str,
    handoff_note: &str,
    revoked_paths: &[String],
) -> Result<SubsystemMicrograph, error::DecapodError> {
    if from_agent.trim().is_empty() || to_agent.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "handoff_micrograph requires non-empty from_agent and to_agent.".into(),
        ));
    }

    let mut known_gaps: Vec<MicrographGap> = Vec::new();
    let mut preserved_paths: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    let updated_nodes: Vec<MicrographNode> = parent
        .nodes
        .iter()
        .cloned()
        .map(|mut node| {
            // Retelling increments audit counter ONLY; NEVER upgrades `source_kind`.
            node.retelling_count = node.retelling_count.saturating_add(1);
            let rechecked: Vec<PrimarySourceLocator> = node
                .primary_sources
                .iter()
                .map(|loc| {
                    preserved_paths.insert(loc.path.clone());
                    verify_primary_source_locator(repo_root, loc, revoked_paths, &mut known_gaps)
                })
                .collect();
            if node.source_kind == MicrographSourceKind::DirectPrimarySource
                && !rechecked
                    .iter()
                    .any(|s| matches!(s.status, PrimarySourceStatus::VerifiedCurrent { .. }))
            {
                node.status = MicrographNodeStatus::Unverified;
            }
            node.primary_sources = rechecked;
            node
        })
        .collect();

    let mut lineage = parent.handoff_lineage.clone();
    let next_seq = lineage.last().map_or(1, |e| e.sequence + 1);
    lineage.push(HandoffLineageEntry {
        sequence: next_seq,
        from_agent: from_agent.trim().to_string(),
        to_agent: to_agent.trim().to_string(),
        note: handoff_note.trim().to_string(),
        preserved_source_paths: preserved_paths.into_iter().collect(),
    });
    if lineage.len() > DEFAULT_MICROGRAPH_MAX_HANDOFFS {
        let drop_count = lineage.len() - DEFAULT_MICROGRAPH_MAX_HANDOFFS;
        lineage.drain(0..drop_count);
    }

    let mut out = SubsystemMicrograph {
        schema_version: MICROGRAPH_SCHEMA_VERSION.to_string(),
        subsystem_id: parent.subsystem_id.clone(),
        repo_id: parent.repo_id.clone(),
        head_revision: parent.head_revision.clone(),
        is_derived_projection: true,
        grants_execution_authority: false,
        nodes: updated_nodes,
        edges: parent.edges.clone(),
        known_gaps,
        handoff_lineage: lineage,
        budget: parent.budget.clone(),
        micrograph_digest: String::new(),
    };
    out.micrograph_digest = compute_micrograph_digest(&out);
    Ok(out)
}

#[cfg(test)]
mod micrograph_tests {
    use super::*;

    #[test]
    fn micrograph_separates_epistemic_classes_and_detects_changed_missing_redacted_sources_2040() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src")).expect("mkdir src");
        std::fs::write(root.join("src/kernel.rs"), b"pub fn kernel_v1() {}\n").expect("write");

        let req = MicrographRequest {
            subsystem_id: "kernel/context-graph".into(),
            repo_id: "DecapodLabs/decapod".into(),
            head_revision: "abc123".into(),
            nodes: vec![
                MicrographNode {
                    id: "node-src-1".into(),
                    category: "evidence".into(),
                    summary: "Kernel entrypoint source".into(),
                    source_kind: MicrographSourceKind::DirectPrimarySource,
                    status: MicrographNodeStatus::Current,
                    alternatives_considered: vec![],
                    primary_sources: vec![PrimarySourceLocator {
                        path: "src/kernel.rs".into(),
                        revision: Some("abc123".into()),
                        expected_sha256: None,
                        status: PrimarySourceStatus::Missing,
                        citation_establishes_authority: false,
                    }],
                    recorded_by: "agent-a".into(),
                    retelling_count: 0,
                },
                MicrographNode {
                    id: "node-dec-old".into(),
                    category: "decision".into(),
                    summary: "Old superseded caching design".into(),
                    source_kind: MicrographSourceKind::AuthorizedDecision,
                    status: MicrographNodeStatus::Superseded {
                        superseded_by: "node-dec-new".into(),
                    },
                    alternatives_considered: vec!["in-memory-lru".into()],
                    primary_sources: vec![],
                    recorded_by: "eng-alice".into(),
                    retelling_count: 0,
                },
                MicrographNode {
                    id: "node-agent-note".into(),
                    category: "assumption".into(),
                    summary: "Agent declared hypothesis about lock contention".into(),
                    source_kind: MicrographSourceKind::AgentDeclaredExplanation,
                    status: MicrographNodeStatus::Current,
                    alternatives_considered: vec![],
                    primary_sources: vec![PrimarySourceLocator {
                        path: "secrets/.env".into(),
                        revision: None,
                        expected_sha256: None,
                        status: PrimarySourceStatus::Missing,
                        citation_establishes_authority: false,
                    }],
                    recorded_by: "agent-a".into(),
                    retelling_count: 0,
                },
            ],
            edges: vec![MicrographEdge {
                from_id: "node-dec-old".into(),
                to_id: "node-src-1".into(),
                relation: "references".into(),
                source_kind: MicrographSourceKind::InferredRelationship,
                basis: "Co-located subsystem note".into(),
            }],
            revoked_paths: vec![],
            max_nodes: 8,
            max_edges: 8,
        };

        let g1 = build_subsystem_micrograph(root, &req).expect("build micrograph");
        assert!(g1.is_derived_projection);
        assert!(!g1.grants_execution_authority);
        assert_eq!(g1.nodes.len(), 3);
        // Secret-sensitive locator must be explicitly redacted & surfaced in known_gaps.
        assert!(
            g1.known_gaps
                .iter()
                .any(|gap| gap.code == "PRIMARY_SOURCE_REDACTED" && gap.subject == "secrets/.env")
        );
        // Verified current node has SHA-256 bound.
        let src_node = g1.nodes.iter().find(|n| n.id == "node-src-1").unwrap();
        assert!(matches!(
            src_node.primary_sources[0].status,
            PrimarySourceStatus::VerifiedCurrent { .. }
        ));
        assert!(!src_node.primary_sources[0].citation_establishes_authority);

        // Mutate primary source file on disk before cross-agent handoff!
        std::fs::write(
            root.join("src/kernel.rs"),
            b"pub fn kernel_v2_changed() {}\n",
        )
        .expect("mutate");

        let g2 = handoff_micrograph(
            &g1,
            root,
            "agent-a",
            "agent-b",
            "Handing off subsystem context",
            &[],
        )
        .expect("handoff");

        assert!(g2.is_derived_projection);
        assert!(!g2.grants_execution_authority);
        assert_eq!(g2.handoff_lineage.len(), 1);
        assert!(
            g2.handoff_lineage[0]
                .preserved_source_paths
                .contains(&"src/kernel.rs".to_string())
        );
        // Changed file MUST be surfaced explicitly, and DirectPrimarySource downgrades to Unverified!
        assert!(
            g2.known_gaps
                .iter()
                .any(|gap| gap.code == "PRIMARY_SOURCE_CHANGED" && gap.subject == "src/kernel.rs")
        );
        let src_after = g2.nodes.iter().find(|n| n.id == "node-src-1").unwrap();
        assert_eq!(src_after.status, MicrographNodeStatus::Unverified);
        // Repeated retelling NEVER elevates AgentDeclaredExplanation into primary/authorized authority!
        let note_after = g2.nodes.iter().find(|n| n.id == "node-agent-note").unwrap();
        assert_eq!(
            note_after.source_kind,
            MicrographSourceKind::AgentDeclaredExplanation
        );
        assert_eq!(note_after.retelling_count, 1);
    }

    #[test]
    fn micrograph_enforces_budget_bounds_revocation_and_traversal_refusal_2040() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join("ok.txt"), b"ok").expect("write");

        let req = MicrographRequest {
            subsystem_id: "kernel/budget".into(),
            repo_id: "DecapodLabs/decapod".into(),
            head_revision: "def456".into(),
            nodes: vec![
                MicrographNode {
                    id: "n1".into(),
                    category: "intent".into(),
                    summary: "First".into(),
                    source_kind: MicrographSourceKind::DirectPrimarySource,
                    status: MicrographNodeStatus::Current,
                    alternatives_considered: vec![],
                    primary_sources: vec![PrimarySourceLocator {
                        path: "../outside.txt".into(),
                        revision: None,
                        expected_sha256: None,
                        status: PrimarySourceStatus::Missing,
                        citation_establishes_authority: false,
                    }],
                    recorded_by: "agent-a".into(),
                    retelling_count: 0,
                },
                MicrographNode {
                    id: "n2".into(),
                    category: "rule".into(),
                    summary: "Revoked source".into(),
                    source_kind: MicrographSourceKind::AuthorizedDecision,
                    status: MicrographNodeStatus::Current,
                    alternatives_considered: vec![],
                    primary_sources: vec![PrimarySourceLocator {
                        path: "ok.txt".into(),
                        revision: None,
                        expected_sha256: None,
                        status: PrimarySourceStatus::Missing,
                        citation_establishes_authority: false,
                    }],
                    recorded_by: "eng-bob".into(),
                    retelling_count: 0,
                },
                MicrographNode {
                    id: "n3".into(),
                    category: "assumption".into(),
                    summary: "Overflow node".into(),
                    source_kind: MicrographSourceKind::InferredRelationship,
                    status: MicrographNodeStatus::Current,
                    alternatives_considered: vec![],
                    primary_sources: vec![],
                    recorded_by: "agent-a".into(),
                    retelling_count: 0,
                },
            ],
            edges: vec![],
            revoked_paths: vec!["ok.txt".into()],
            max_nodes: 2,
            max_edges: 2,
        };

        let g = build_subsystem_micrograph(root, &req).expect("build bounded");
        assert!(g.budget.truncated);
        assert_eq!(g.nodes.len(), 2);
        assert!(
            g.known_gaps
                .iter()
                .any(|gap| gap.code == "PRIMARY_SOURCE_INACCESSIBLE")
        );
        assert!(
            g.known_gaps
                .iter()
                .any(|gap| gap.code == "PRIMARY_SOURCE_REVOKED" && gap.subject == "ok.txt")
        );
        assert!(
            g.known_gaps
                .iter()
                .any(|gap| gap.code == "MICROGRAPH_NODE_BUDGET_TRUNCATED")
        );
    }
}
