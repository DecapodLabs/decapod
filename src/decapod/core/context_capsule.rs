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

    let capsule = capsule.with_recomputed_hash().map_err(|e| {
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
