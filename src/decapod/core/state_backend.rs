//! Backend-agnostic state traits and `[state]` sidecar configuration (`#2648`, `#2652`, `#2660`).
//!
//! ## Terraform State/Ops Mental Model
//! Decapod separates immutable per-commit repository governance from mutable multi-agent
//! operational state, exactly like Terraform separates `.tf` configuration from remote state:
//! - **Project repo (`<repo>/.decapod/`) — Plane 1 (Immutable per commit):**
//!   `config.toml`, `OVERRIDE.md`, `governance.json`, `managed/specs/*`, `.manifest.json`,
//!   `Dockerfile.decapod`, and agent entrypoints permanently stay in the project repo,
//!   cryptographically signed and attested on every commit.
//! - **State repo (`<parent>/<repo>.decapod` ↔ `<org>/<repo>.decapod`) — Planes 2 & 3:**
//!   An adjacent Git-native sibling repository powered by `memoria-core` serving three roles:
//!   1. **Orchestration Plane (Plane 3):** Hot active task frontier + atomic Git multi-ref CAS leases.
//!   2. **Knowledge Plane (Plane 2):** Live cross-agent and external non-coding Memoria capture/recall.
//!   3. **Governance Dataset (Plane 2 archive):** Immutable Glacier-scale historical audit/proof datagrams.
//! - **Host-local custody (`<repo>/.decapod/data/witnesses.db`) — Plane 4:**
//!   Nonces, causal execution witnesses, and durable flow taints that stay strictly host-local.
//!
//! There is no half-Decapod opt-out: every Decapod repository selects one complete state backend
//! (`sidecar`, legacy first-class `sqlite`, or commercial `cloud`).

#![forbid(unsafe_code)]

use crate::core::admission_receipt::ED25519_SPKI_DER_PREFIX;
use crate::core::crypto_agility::decode_hex;
use crate::core::error::DecapodError;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Default suffix appended to the project repository name to form the sibling state repository.
/// Example: `DecapodLabs/decapod` -> `DecapodLabs/decapod.decapod`.
pub const DEFAULT_STATE_REPO_SUFFIX: &str = ".decapod";

/// Default background/on-demand sync cadence hint in seconds.
pub const DEFAULT_STATE_SYNC_INTERVAL_SECS: u64 = 30;

/// Supported canonical operational state backends.
///
/// No opt-out mode exists: every Decapod repository operates with a full control-plane
/// state store, either Git-native sidecar (`v1.0.0` default), legacy local SQLite
/// (first-class `0.x` compatibility), or commercial hosted Cloud.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum StateBackendKind {
    /// Git-native sibling state repo (`<repo>.decapod`) powered by `memoria-core` (`[repo] backend = "local"`).
    #[serde(alias = "state", alias = "local")]
    #[clap(name = "sidecar", alias = "state", alias = "local")]
    Sidecar,
    /// First-class legacy local SQLite datastore (`.decapod/data/decapod.db`, `[repo] backend = "sqlite"`).
    #[default]
    #[clap(name = "sqlite")]
    Sqlite,
    /// Commercial hosted state backend (Darkmatter / Propodus / Dactyl, `[repo] backend = "darkmatter"`).
    #[serde(alias = "darkmatter")]
    #[clap(name = "cloud", alias = "darkmatter")]
    Cloud,
}

impl StateBackendKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sidecar => "sidecar",
            Self::Sqlite => "sqlite",
            Self::Cloud => "cloud",
        }
    }

    /// Map canonical `[repo].backend` (`local` | `darkmatter` | `sqlite`) into `StateBackendKind`.
    pub const fn from_repo_backend(backend: crate::cli::BackendType) -> Self {
        match backend {
            crate::cli::BackendType::Local => Self::Sidecar,
            crate::cli::BackendType::Cloud => Self::Cloud,
            crate::cli::BackendType::Sqlite => Self::Sqlite,
        }
    }

    /// Map `StateBackendKind` back into canonical `[repo].backend`.
    pub const fn to_repo_backend(self) -> crate::cli::BackendType {
        match self {
            Self::Sidecar => crate::cli::BackendType::Local,
            Self::Cloud => crate::cli::BackendType::Cloud,
            Self::Sqlite => crate::cli::BackendType::Sqlite,
        }
    }
}

/// Authority model for creating the remote `<org>/<repo>.decapod` Git repository.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum RemoteProvisioningMode {
    /// Human operator creates the private remote repository and attaches it (default).
    #[default]
    #[clap(name = "manual")]
    Manual,
    /// Explicit opt-in allowing Decapod-governed agent provisioning (`--private` enforced).
    #[clap(name = "agent_authorized", alias = "agent-authorized")]
    AgentAuthorized,
}

impl RemoteProvisioningMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::AgentAuthorized => "agent_authorized",
        }
    }
}

fn default_state_repo_suffix() -> String {
    DEFAULT_STATE_REPO_SUFFIX.to_string()
}

fn default_sync_interval_secs() -> u64 {
    DEFAULT_STATE_SYNC_INTERVAL_SECS
}

fn default_true() -> bool {
    true
}

/// Optional `[state]` section in `<repo>/.decapod/config.toml`.
///
/// Omitting `[state]` preserves 100% `0.x` legacy SQLite compatibility with zero warnings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StateRepoConfig {
    /// Selected state backend (`sidecar` | `sqlite` | `cloud`).
    /// `None` preserves pre-v1 default (`sqlite`) until opted in or migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<StateBackendKind>,
    /// Sibling repository name suffix (default `".decapod"`, yielding `<repo>.decapod`).
    #[serde(default = "default_state_repo_suffix")]
    pub suffix: String,
    /// Optional explicit local path override for the sibling state repository.
    /// Must NOT point inside the project repository worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    /// Optional explicit remote Git URL for the state repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// Remote repository creation authority (`manual` default, or `agent_authorized`).
    #[serde(default)]
    pub remote_provisioning: RemoteProvisioningMode,
    /// Enforce private-only remote provisioning (`true` by default; fail-closed if false).
    #[serde(default = "default_true")]
    pub private_only: bool,
    /// Sync freshness interval hint in seconds.
    #[serde(default = "default_sync_interval_secs")]
    pub sync_interval_secs: u64,
}

impl Default for StateRepoConfig {
    fn default() -> Self {
        Self {
            backend: None,
            suffix: default_state_repo_suffix(),
            local_path: None,
            remote_url: None,
            remote_provisioning: RemoteProvisioningMode::Manual,
            private_only: true,
            sync_interval_secs: default_sync_interval_secs(),
        }
    }
}

impl StateRepoConfig {
    pub fn is_default(&self) -> bool {
        self.backend.is_none()
            && self.suffix == DEFAULT_STATE_REPO_SUFFIX
            && self.local_path.is_none()
            && self.remote_url.is_none()
            && self.remote_provisioning == RemoteProvisioningMode::Manual
            && self.private_only
            && self.sync_interval_secs == DEFAULT_STATE_SYNC_INTERVAL_SECS
    }

    pub fn effective_backend(&self) -> StateBackendKind {
        self.backend.unwrap_or(StateBackendKind::Sqlite)
    }

    pub fn validate(&self) -> Result<(), String> {
        let suffix = self.suffix.trim();
        if suffix.is_empty()
            || suffix.contains('/')
            || suffix.contains('\\')
            || suffix.contains("..")
            || suffix == "."
        {
            return Err(format!(
                "[state].suffix must be a safe non-empty repository suffix like \".decapod\" (got {:?})",
                self.suffix
            ));
        }
        if !self.private_only {
            return Err(
                "[state].private_only cannot be disabled: operational state repositories carry task, audit, and private engineering memory and must remain private by default"
                    .to_string(),
            );
        }
        if let Some(ref local) = self.local_path
            && local.trim().is_empty()
        {
            return Err("[state].local_path must not be blank when set".to_string());
        }
        if let Some(ref remote) = self.remote_url
            && remote.trim().is_empty()
        {
            return Err("[state].remote_url must not be blank when set".to_string());
        }
        Ok(())
    }

    /// Resolve the sibling local directory and derived remote URL for a project repository.
    ///
    /// Rejects any configuration that would nest the state repository inside the project
    /// repository (protecting the product codebase from superfluous state/note commits).
    pub fn resolve_target(
        &self,
        project_root: &Path,
        project_origin_url: Option<&str>,
    ) -> Result<ResolvedStateRepoTarget, DecapodError> {
        self.validate().map_err(DecapodError::Config)?;

        let canonical_project = project_root
            .canonicalize()
            .unwrap_or_else(|_| project_root.to_path_buf());
        let repo_name = canonical_project
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                DecapodError::Config(format!(
                    "cannot derive project repository name from path {}",
                    canonical_project.display()
                ))
            })?
            .to_string();
        let state_repo_name = format!("{repo_name}{}", self.suffix.trim());

        let local_state_dir = if let Some(ref explicit) = self.local_path {
            let p = PathBuf::from(explicit);
            if p.is_absolute() {
                p
            } else {
                canonical_project
                    .parent()
                    .unwrap_or(&canonical_project)
                    .join(p)
            }
        } else {
            let parent = canonical_project.parent().ok_or_else(|| {
                DecapodError::Config(format!(
                    "project root {} has no parent directory for sibling state repo",
                    canonical_project.display()
                ))
            })?;
            parent.join(&state_repo_name)
        };

        // Never allow nesting the state repo inside the project repo checkout.
        if local_state_dir == canonical_project || local_state_dir.starts_with(&canonical_project) {
            return Err(DecapodError::Config(format!(
                "STATE_REPO_NESTED_IN_PROJECT: state repo path '{}' must reside outside project repo '{}' (sibling convention: '../{}')",
                local_state_dir.display(),
                canonical_project.display(),
                state_repo_name
            )));
        }

        let (remote_url, github_slug) = if let Some(ref explicit) = self.remote_url {
            let slug = extract_github_slug(explicit);
            (Some(explicit.trim().to_string()), slug)
        } else if let Some(origin) = project_origin_url {
            match derive_state_remote_url(origin, self.suffix.trim()) {
                Some((url, slug)) => (Some(url), slug),
                None => (None, None),
            }
        } else {
            (None, None)
        };

        Ok(ResolvedStateRepoTarget {
            backend: self.effective_backend(),
            project_root: canonical_project,
            project_repo_name: repo_name,
            state_repo_name,
            local_state_dir,
            remote_url,
            github_slug,
            remote_provisioning: self.remote_provisioning,
            private_only: self.private_only,
        })
    }
}

/// Resolved filesystem and remote topology for `<repo>` ↔ `<repo>.decapod`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedStateRepoTarget {
    pub backend: StateBackendKind,
    pub project_root: PathBuf,
    pub project_repo_name: String,
    pub state_repo_name: String,
    pub local_state_dir: PathBuf,
    pub remote_url: Option<String>,
    pub github_slug: Option<String>,
    pub remote_provisioning: RemoteProvisioningMode,
    pub private_only: bool,
}

impl ResolvedStateRepoTarget {
    /// Human-readable Terraform-state/ops explanation surfaced by CLI help, `init`, and `state explain`.
    pub fn terraform_ops_explanation(&self) -> String {
        let remote_display = self
            .github_slug
            .as_deref()
            .or(self.remote_url.as_deref())
            .unwrap_or("<org>/<repo>.decapod (local-only until remote attached)");
        format!(
            "Decapod State Topology (Terraform State/Ops Model)\n\
             - Project repo (Plane 1 — declarative contract & signed specs): {}\n\
             - State repo   (Planes 2 & 3 — orchestration, knowledge & audit log): {}\n\
             - Remote state target (private): {}\n\
             - Host custody (Plane 4 — local nonces, witnesses & taints): {}/.decapod/data/witnesses.db\n\
             - Backend: {} | Remote provisioning: {}\n\
             Like Terraform separates declarative .tf code from locked remote state, keeping task claims,\n\
             cross-agent memory, and audit datagrams in '{}' prevents thousands of operational commits\n\
             from polluting '{}' while letting coding and external memory agents sync concurrently over Git.",
            self.project_root.display(),
            self.local_state_dir.display(),
            remote_display,
            self.project_root.display(),
            self.backend.as_str(),
            self.remote_provisioning.as_str(),
            self.state_repo_name,
            self.project_repo_name
        )
    }

    /// Exact shell instructions for creating and attaching a private remote state repo.
    pub fn manual_remote_provisioning_steps(&self) -> Vec<String> {
        let slug = self
            .github_slug
            .clone()
            .unwrap_or_else(|| format!("<org>/{}", self.state_repo_name));
        let remote = self
            .remote_url
            .clone()
            .unwrap_or_else(|| format!("https://github.com/{slug}.git"));
        vec![
            format!(
                "gh repo create {slug} --private --description \"Decapod state, orchestration & knowledge store for {}\"",
                self.project_repo_name
            ),
            format!(
                "git -C \"{}\" remote add origin \"{}\"",
                self.local_state_dir.display(),
                remote
            ),
            format!(
                "git -C \"{}\" push --all origin",
                self.local_state_dir.display()
            ),
        ]
    }
}

/// Derive `<org>/<repo>.decapod` remote URL from a project repository's `origin` URL.
///
/// Supports HTTPS (`https://host/org/repo[.git]`), SCP-style SSH (`git@host:org/repo[.git]`),
/// `ssh://` URLs, and bare local paths (`/path/to/repo.git`).
pub fn derive_state_remote_url(origin_url: &str, suffix: &str) -> Option<(String, Option<String>)> {
    let trimmed = origin_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let has_dot_git = trimmed.ends_with(".git");
    let stem = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    if stem.is_empty() {
        return None;
    }
    let derived = if has_dot_git {
        format!("{stem}{suffix}.git")
    } else {
        format!("{stem}{suffix}")
    };
    let slug = extract_github_slug(&derived);
    Some((derived, slug))
}

/// Extract `<owner>/<repo>` slug from a GitHub HTTPS or SSH URL when recognizable.
pub fn extract_github_slug(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
    {
        let mut parts = rest.split('/');
        let owner = parts.next()?.trim();
        let repo = parts.next()?.trim();
        if !owner.is_empty() && !repo.is_empty() && parts.next().is_none() {
            return Some(format!("{owner}/{repo}"));
        }
    }
    None
}

// ============================================================================
// Backend-Agnostic Typed Domain Contracts (#2648, #2651, #2652)
// ============================================================================

/// Hard authority plane separation mirrored onto `memoria_core::DatagramPlane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityPlane {
    /// Non-authoritative engineering/external memory. Can NEVER mutate control plane
    /// state, forge approvals/leases, or discharge obligations.
    AdvisoryMemory,
    /// Authoritative Decapod operational/governance state (frontier, leases, grants, proofs).
    ControlPlane,
}

/// Truthful qualification of how a task lease was acquired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseAuthority {
    /// Atomically committed via remote multi-ref CAS (`git push --atomic --force-with-lease`).
    RemoteCasAuthoritative,
    /// Atomically committed via local multi-ref CAS (`git update-ref --stdin`) with no remote configured.
    LocalSingleHost,
    /// Acquired offline while a configured remote was unreachable; MUST be reconciled
    /// against remote CAS before PR publication or authoritative completion.
    LocalProvisionalOffline,
}

/// Active task state stored in the hot frontier (`Plane 3`).
///
/// Completed/archived tasks roll over into immutable Glacier `ControlPlane` records,
/// keeping the hot frontier O(|active_tasks|) independent of total historical volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierTask {
    pub id: String,
    #[serde(default)]
    pub hash: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub status: String,
    #[serde(default = "default_priority")]
    pub priority: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub component: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub dir_path: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub r#ref: String,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default)]
    pub one_shot: i32,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub blocks: Vec<String>,
    #[serde(default)]
    pub assigned_to: Option<String>,
    #[serde(default)]
    pub lease_generation: u64,
    #[serde(default)]
    pub lease_expires_at: Option<u64>,
    #[serde(default)]
    pub lease_authority: Option<LeaseAuthority>,
    #[serde(default)]
    pub resource_locks: Vec<String>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub intent_anchor: String,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub completed_at: Option<u64>,
}

/// Optional explicit decision binding attached to a completed/archived task receipt (#2811, #2737).
/// Preserves the exact adopted decision version and digest used when the work ran,
/// so later reversals back to the same wording never overwrite historical reliance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDecisionBinding {
    pub decision_record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_summary: Option<String>,
}

/// Atomic continuity evidence persisted in `ActiveFrontierState` ONLY when
/// automatic `session.expired` cleanup removes an authoritative exclusive lease (#2926).
///
/// Explicit release, yield, handoff, task edits, dependency mutations, and subsequent
/// claims never populate this record and clear any prior entry in the same CAS
/// transaction so post-expiry historical completion preserves strict custody invariants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpiredLeaseContinuity {
    /// Cause of automatic cleanup (strictly `"session.expired"`).
    pub reason: String,
    /// Exclusive lease holder at the moment automatic session-expiry cleanup ran.
    pub prior_assignee: String,
    /// Monotonic lease generation held prior to automatic cleanup.
    pub prior_lease_generation: u64,
    /// Lease ref revision prior to automatic cleanup.
    pub prior_lease_revision: u64,
    /// Frontier task revision BEFORE automatic cleanup incremented `task.revision`.
    pub prior_frontier_revision: u64,
    /// Frontier task revision AFTER automatic cleanup committed.
    pub post_expiry_frontier_revision: u64,
    /// Original deadline (`lease_expires_at`) of the expired lease.
    pub prior_lease_expires_at: u64,
    /// Authority of the expired lease (must not be `LocalProvisionalOffline`).
    pub prior_lease_authority: LeaseAuthority,
    /// Exact canonical task contract digest captured at `prior_frontier_revision`.
    pub prior_contract_digest: String,
    /// Unix epoch timestamp when automatic expiry cleanup committed.
    pub expired_at: u64,
}

/// Compute the canonical task contract digest for `task` at an explicit frontier revision.
pub fn frontier_task_contract_digest_at_revision(task: &FrontierTask, revision: u64) -> String {
    use sha2::{Digest, Sha256};
    let mut deps = task.depends_on.clone();
    deps.sort();
    deps.dedup();
    let mut tags = task.tags.clone();
    tags.sort();
    tags.dedup();
    let contract_payload = serde_json::json!({
        "id": task.id,
        "title": task.title,
        "description": task.description,
        "scope": task.scope,
        "depends_on": deps,
        "tags": tags,
        "revision": revision,
    });
    format!(
        "sha256:{:x}",
        Sha256::digest(contract_payload.to_string().as_bytes())
    )
}

/// Compute the canonical task contract digest for `task` at its current frontier revision.
pub fn frontier_task_contract_digest(task: &FrontierTask) -> String {
    frontier_task_contract_digest_at_revision(task, task.revision)
}

fn default_priority() -> String {
    "medium".to_string()
}

fn default_scope() -> String {
    "repo".to_string()
}

/// Lease receipt returned on atomic task claim or heartbeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseReceipt {
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: u64,
    pub revision: u64,
    pub lease_expires_at: u64,
    pub authority: LeaseAuthority,
    pub resource_locks: Vec<String>,
    pub lease_ref: String,
}

fn default_done_status() -> String {
    "done".to_string()
}

fn default_knowledge_scope() -> String {
    "root".to_string()
}

fn default_knowledge_status() -> String {
    "active".to_string()
}

fn default_ttl_policy() -> String {
    "persistent".to_string()
}

/// Binding requirement selector parsed from task metadata/tags (#2479, #2781).
///
/// - `InForceRule`: the task requires evidence matching the currently effective
///   version of `rule_id`. A draft change leaves it intact; an effective replacement
///   invalidates prior applicability even if a later version repeats the old wording.
/// - `PinnedVersion`: the task is historically pinned to a specific `(rule_id, version_id)`
///   and remains distinct from in-force tasks when newer versions take effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TaskRequirementSelector {
    InForceRule { rule_id: String },
    PinnedVersion { rule_id: String, version_id: String },
}

impl TaskRequirementSelector {
    /// Parse an optional binding requirement selector from task tags:
    /// - `req:in_force:<rule_id>`
    /// - `req:pinned:<rule_id>@<version_id>`
    pub fn from_tags(tags: &[String]) -> Option<Self> {
        for raw in tags {
            let tag = raw.trim();
            if let Some(rule_id) = tag.strip_prefix("req:in_force:") {
                let rule_id = rule_id.trim();
                if !rule_id.is_empty() {
                    return Some(Self::InForceRule {
                        rule_id: rule_id.to_string(),
                    });
                }
            } else if let Some(rest) = tag.strip_prefix("req:pinned:")
                && let Some((rule_id, version_id)) = rest.split_once('@')
            {
                let rule_id = rule_id.trim();
                let version_id = version_id.trim();
                if !rule_id.is_empty() && !version_id.is_empty() {
                    return Some(Self::PinnedVersion {
                        rule_id: rule_id.to_string(),
                        version_id: version_id.to_string(),
                    });
                }
            }
        }
        None
    }

    pub fn rule_id(&self) -> &str {
        match self {
            Self::InForceRule { rule_id } | Self::PinnedVersion { rule_id, .. } => rule_id,
        }
    }
}

/// Lifecycle status of a versioned binding requirement recorded in Plane 2 `ControlPlane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementVersionStatus {
    Draft,
    Effective,
    Superseded,
    Revoked,
}

/// Immutable binding requirement version event stored in `refs/decapod/governance/requirements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementVersionRecord {
    pub rule_id: String,
    pub version_id: String,
    pub content_digest: String,
    pub status: RequirementVersionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_version_id: Option<String>,
    pub actor: String,
    pub recorded_at_secs: u64,
}

/// Immutable completion record archived to Glacier `ControlPlane` on task completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCompletionReceipt {
    pub task_id: String,
    #[serde(default)]
    pub hash: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_done_status")]
    pub status: String,
    #[serde(default = "default_priority")]
    pub priority: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub component: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub dir_path: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub r#ref: String,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default)]
    pub one_shot: i32,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: u64,
    pub completed_by: String,
    pub lease_generation: u64,
    pub final_revision: u64,
    pub proof_digest: String,
    pub completed_at: u64,
    pub archive_ref: String,
    #[serde(default)]
    pub migrated_no_proof: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_binding: Option<TaskDecisionBinding>,
    /// Explicit verification status recorded at completion (`VERIFIED` | `CLAIMED` | `ARCHIVED`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_status: Option<String>,
    /// Full candidate commit SHA bound by the canonical validation history record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_commit_sha: Option<String>,
    /// Canonical validation history record ID (`CompletionRecord.event_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_record_id: Option<String>,
    /// Canonical validation history record digest (`CompletionRecord.record_digest`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_record_digest: Option<String>,
    /// Canonical repository identity bound by the validation record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_identity: Option<String>,
    /// Optional binding requirement rule ID observed when proof was verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement_rule_id: Option<String>,
    /// Optional binding requirement version ID observed when proof was verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement_version_id: Option<String>,
    /// Monotonic proof-repair sequence for deterministic same-second receipt ordering
    /// without altering `completed_at` or `final_revision`.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub proof_revision: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

impl TaskCompletionReceipt {
    pub fn is_archived(&self) -> bool {
        self.status.eq_ignore_ascii_case("archived")
            || self
                .verification_status
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("archived"))
    }

    pub fn is_claimed_only(&self) -> bool {
        if self.is_archived() || self.migrated_no_proof {
            return false;
        }
        if let Some(status) = self.verification_status.as_deref() {
            return status.eq_ignore_ascii_case("claimed")
                || status.eq_ignore_ascii_case("pending");
        }
        let digest = self.proof_digest.trim();
        digest.is_empty()
            || digest.starts_with("cli:claimed")
            || digest.eq_ignore_ascii_case("archived")
    }

    /// True when the receipt carries explicit commit-bound canonical validation provenance.
    pub fn has_commit_bound_proof(&self) -> bool {
        !self.is_archived()
            && !self.migrated_no_proof
            && !self.is_claimed_only()
            && self
                .validated_commit_sha
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            && self
                .validation_record_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            && self
                .validation_record_digest
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }
}

/// Audit-only comment entry persisted in Plane 2 `ControlPlane` (`task_comments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCommentRecord {
    pub task_id: String,
    pub ts: String,
    pub actor: String,
    pub comment: String,
    #[serde(default)]
    pub kind: String,
}

/// Disjoint per-agent presence record persisted at `refs/decapod/presence/<agent-id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceRecord {
    pub agent_id: String,
    pub last_seen: String,
    pub status: String,
    pub updated_at: String,
    #[serde(default)]
    pub recorded_at_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pushed_at_secs: Option<u64>,
}

/// Disjoint per-machine registration record persisted at `refs/decapod/machines/<machine-id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRegistrationRecord {
    pub schema_version: String,
    pub machine_id: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub last_seen_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pushed_at_secs: Option<u64>,
}

/// Cross-machine mirrored task flow taint record persisted at `refs/decapod/taints/<task-scope-hash>`.
///
/// Only bounded task-level provenance taint labels are mirrored across machines (union-merged
/// monotonically so taints can never be stripped); `AuthoringBinding`, nonces, and
/// `WorktreeFlowTaint` remain strictly host-local in Plane 4 `witnesses.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroredTaskFlowTaint {
    pub schema_version: String,
    pub task_scope_hash: String,
    pub org_id: String,
    pub repo_id: String,
    pub labels: BTreeSet<String>,
    pub source_operation_ids: Vec<String>,
    pub updated_at_epoch: u64,
    pub plane: AuthorityPlane,
}

/// Schema identifier for cached offline Ed25519 task leases (`#2775`).
pub const CACHED_OFFLINE_LEASE_SCHEMA: &str = "decapod.cached-offline-lease.v1";

/// Domain separator prefixed before canonical JSON bytes when signing/verifying offline leases.
pub const CACHED_OFFLINE_LEASE_DOMAIN_SEPARATOR: &str = "decapod.cached-offline-lease.v1\n";

/// Canonical payload for a cached offline Ed25519 lease (`#2775`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedOfflineLeasePayload {
    pub schema: String,
    pub lease_id: String,
    pub task_id: String,
    pub agent_id: String,
    pub repo_id: String,
    pub lease_generation: u64,
    pub issued_at_secs: u64,
    pub expires_at_secs: u64,
    pub key_id: String,
}

impl CachedOfflineLeasePayload {
    /// Deterministic compact JSON serialization with lexicographically sorted ASCII keys.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, DecapodError> {
        let mut map = BTreeMap::<&'static str, serde_json::Value>::new();
        map.insert("agent_id", serde_json::Value::String(self.agent_id.clone()));
        map.insert(
            "expires_at_secs",
            serde_json::Value::from(self.expires_at_secs),
        );
        map.insert(
            "issued_at_secs",
            serde_json::Value::from(self.issued_at_secs),
        );
        map.insert("key_id", serde_json::Value::String(self.key_id.clone()));
        map.insert(
            "lease_generation",
            serde_json::Value::from(self.lease_generation),
        );
        map.insert("lease_id", serde_json::Value::String(self.lease_id.clone()));
        map.insert("repo_id", serde_json::Value::String(self.repo_id.clone()));
        map.insert("schema", serde_json::Value::String(self.schema.clone()));
        map.insert("task_id", serde_json::Value::String(self.task_id.clone()));
        serde_json::to_vec(&map).map_err(|e| {
            DecapodError::ValidationError(format!(
                "OFFLINE_LEASE_CANONICALIZATION_FAILED: failed to serialize offline lease payload: {e}"
            ))
        })
    }

    /// Domain-separated signing transcript (`CACHED_OFFLINE_LEASE_DOMAIN_SEPARATOR || canonical_bytes`).
    pub fn signing_input(&self) -> Result<Vec<u8>, DecapodError> {
        let canonical = self.canonical_bytes()?;
        let mut out =
            Vec::with_capacity(CACHED_OFFLINE_LEASE_DOMAIN_SEPARATOR.len() + canonical.len());
        out.extend_from_slice(CACHED_OFFLINE_LEASE_DOMAIN_SEPARATOR.as_bytes());
        out.extend_from_slice(&canonical);
        Ok(out)
    }
}

/// Signed cached offline Ed25519 lease verified locally with zero outbound HTTP calls (`#2775`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedOfflineLease {
    pub payload: CachedOfflineLeasePayload,
    pub signature_hex: String,
}

/// Verify a cached offline Ed25519 lease locally via `ring::signature::ED25519`.
///
/// Performs zero outbound network/HTTP calls, completes in sub-millisecond time,
/// enforces domain-separated canonical JSON, verifies raw 32-byte or RFC 8410 SPKI DER
/// Ed25519 public key bytes, binds `task_id` and `agent_id`, and fails closed on expiry.
pub fn verify_offline_ed25519_lease(
    lease: &CachedOfflineLease,
    public_key_bytes: &[u8],
    expected_task_id: &str,
    expected_agent_id: &str,
    now_secs: u64,
) -> Result<(), DecapodError> {
    let p = &lease.payload;
    if p.schema != CACHED_OFFLINE_LEASE_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_INVALID_SCHEMA: expected `{CACHED_OFFLINE_LEASE_SCHEMA}`, got `{}`",
            p.schema
        )));
    }
    if p.lease_id.trim().is_empty() || p.key_id.trim().is_empty() || p.repo_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "OFFLINE_LEASE_INVALID_FIELDS: lease_id, key_id, and repo_id must be non-empty"
                .to_string(),
        ));
    }
    if p.task_id != expected_task_id {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_TASK_MISMATCH: expected task `{expected_task_id}`, got `{}`",
            p.task_id
        )));
    }
    if p.agent_id != expected_agent_id {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_AGENT_MISMATCH: expected agent `{expected_agent_id}`, got `{}`",
            p.agent_id
        )));
    }
    if p.issued_at_secs > p.expires_at_secs || now_secs >= p.expires_at_secs {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_EXPIRED: lease `{}` expired at {} (now={now_secs})",
            p.lease_id, p.expires_at_secs
        )));
    }

    let raw_pk: &[u8] = if public_key_bytes.len() == 32 {
        public_key_bytes
    } else if public_key_bytes.len() == ED25519_SPKI_DER_PREFIX.len() + 32
        && public_key_bytes.starts_with(&ED25519_SPKI_DER_PREFIX)
    {
        &public_key_bytes[ED25519_SPKI_DER_PREFIX.len()..]
    } else {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_INVALID_PUBLIC_KEY: expected 32-byte raw Ed25519 or 44-byte RFC 8410 SPKI DER key, got {} bytes",
            public_key_bytes.len()
        )));
    };

    let sig_bytes = decode_hex(&lease.signature_hex).map_err(|err| {
        DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_SIGNATURE_INVALID: invalid hex signature: {err}"
        ))
    })?;
    if sig_bytes.len() != 64 {
        return Err(DecapodError::ValidationError(format!(
            "OFFLINE_LEASE_SIGNATURE_INVALID: Ed25519 signature must be 64 bytes, got {}",
            sig_bytes.len()
        )));
    }

    let signing_input = p.signing_input()?;
    UnparsedPublicKey::new(&ED25519, raw_pk)
        .verify(&signing_input, &sig_bytes)
        .map_err(|_| {
            DecapodError::ValidationError(
                "OFFLINE_LEASE_SIGNATURE_INVALID: Ed25519 verification failed".to_string(),
            )
        })
}

/// Rich Decapod knowledge metadata stored alongside Glacier v2 advisory payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvisoryKnowledgeMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default = "default_knowledge_scope")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    #[serde(default = "default_knowledge_status")]
    pub status: String,
    #[serde(default = "default_ttl_policy")]
    pub ttl_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_id: Option<String>,
}

impl Default for AdvisoryKnowledgeMetadata {
    fn default() -> Self {
        Self {
            id: None,
            scope: default_knowledge_scope(),
            merge_key: None,
            supersedes_id: None,
            status: default_knowledge_status(),
            ttl_policy: default_ttl_policy(),
            expires_ts: None,
            claim_id: None,
        }
    }
}

/// Policy approval record stored in Plane 3 control state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyApprovalRecord {
    pub approval_id: String,
    pub action_fingerprint: String,
    pub actor: String,
    pub ts: String,
    pub scope: String,
    pub expires_at: Option<String>,
}

/// Consumed policy transition receipt state stored alongside Plane 3 grants
/// (`refs/decapod/policy/grants`) to enforce atomic CAS single-use consumption
/// and fail-closed post-revocation replay denial (#2649).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyTransitionReceiptState {
    pub receipt_digest: String,
    pub transition_id: String,
    pub approval_id: String,
    pub scope: String,
    pub single_use: bool,
    pub consumed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    pub receipt_json: String,
}

/// Advisory knowledge record stored in Plane 2 (disjoint per-agent writer refs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvisoryKnowledgeInput {
    pub writer_id: String,
    pub title: String,
    pub body: String,
    pub source: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub edges: Vec<(String, String)>,
    pub event_time_secs: u64,
}

/// Retrieved advisory knowledge hit with provenance and plane qualification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvisoryKnowledgeHit {
    pub record_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    pub writer_id: String,
    pub source_ref: String,
    pub plane: AuthorityPlane,
    pub title: String,
    pub body: String,
    pub source: String,
    #[serde(default = "default_knowledge_scope")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    #[serde(default = "default_knowledge_status")]
    pub status: String,
    #[serde(default = "default_ttl_policy")]
    pub ttl_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_id: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub recorded_at_secs: u64,
    pub score: i64,
}

/// Immutable governance audit/proof entry written to Plane 2 Glacier `ControlPlane`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceAuditRecord {
    pub stream: String,
    pub event_id: String,
    pub actor: String,
    pub op: String,
    pub subject_id: Option<String>,
    pub recorded_at_secs: u64,
    pub payload_json: String,
    pub metadata: BTreeMap<String, String>,
}

/// Backend-agnostic orchestration contract (Plane 3).
pub trait FrontierTodoStore: Send + Sync {
    fn list_active(&self) -> Result<Vec<FrontierTask>, DecapodError>;
    fn get_task(&self, task_id: &str) -> Result<Option<FrontierTask>, DecapodError>;
    fn add_task(&self, task: FrontierTask) -> Result<FrontierTask, DecapodError>;
    fn add_dependency(&self, task_id: &str, depends_on: &str) -> Result<(), DecapodError>;
    fn claim_task(
        &self,
        task_id: &str,
        agent_id: &str,
        lease_secs: u64,
        resource_locks: &[String],
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError>;
    fn heartbeat_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        lease_secs: u64,
        now_secs: u64,
    ) -> Result<LeaseReceipt, DecapodError>;
    fn release_lease(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        now_secs: u64,
    ) -> Result<(), DecapodError>;
    fn complete_task(
        &self,
        task_id: &str,
        agent_id: &str,
        expected_generation: u64,
        expected_revision: u64,
        proof_digest: &str,
        now_secs: u64,
    ) -> Result<TaskCompletionReceipt, DecapodError>;
}

/// Backend-agnostic knowledge plane contract (Plane 2).
pub trait KnowledgePlaneStore: Send + Sync {
    fn capture_advisory(&self, input: &AdvisoryKnowledgeInput) -> Result<String, DecapodError>;
    fn query_advisory(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError>;
    fn list_writer_refs(&self) -> Result<Vec<String>, DecapodError>;
}

/// Backend-agnostic immutable governance dataset contract (Plane 2 `ControlPlane`).
pub trait AuditDatasetLog: Send + Sync {
    fn append_control_record(&self, record: &GovernanceAuditRecord)
    -> Result<String, DecapodError>;
    fn list_control_records(
        &self,
        stream: &str,
        limit: usize,
    ) -> Result<Vec<GovernanceAuditRecord>, DecapodError>;
}

/// Backend-agnostic policy grant contract (Plane 3).
pub trait PolicyGrantStore: Send + Sync {
    fn record_approval(&self, approval: &PolicyApprovalRecord) -> Result<(), DecapodError>;
    fn revoke_approval(&self, approval_id: &str) -> Result<bool, DecapodError>;
    fn list_approvals(&self) -> Result<Vec<PolicyApprovalRecord>, DecapodError>;
    fn consume_transition_receipt_cas(
        &self,
        receipt: &PolicyTransitionReceiptState,
        approval: Option<&PolicyApprovalRecord>,
    ) -> Result<(), DecapodError>;
    fn list_consumed_transition_receipts(
        &self,
        transition_id: &str,
    ) -> Result<Vec<PolicyTransitionReceiptState>, DecapodError>;
}
