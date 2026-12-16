//! Forge-agnostic validation and proof carrier contract (#2272).
//!
//! Decapod's governance semantics are independent of any particular forge or CI
//! provider. This module defines the kernel-level contract for:
//!
//! 1. **Explicit forge and executor carrier declaration** (`[proof.carrier]`,
//!    schema `decapod.proof-carrier.v1`) supporting GitHub, Forgejo, Gitea,
//!    GitLab, self-hosted SSH/HTTPS Git remotes, and explicit local Git repos.
//! 2. **Separated source-of-truth Git acceptance** (`GitAcceptancePolicy` and
//!    `verify_git_acceptance`): target ref verification, fast-forward ancestry,
//!    clean committed tree check, and cryptographic commit signature
//!    verification pinned strictly to the accepted base commit's signers.
//! 3. **Pluggable independent proof executors** (`PinnedLocalCommand`,
//!    `PinnedLocalContainer`, `ForgejoActions`, `GiteaActions`, `GitlabCi`,
//!    `CustomRunner`) preserving the fundamental invariant that a candidate
//!    cannot authorize its own acceptance.

use crate::core::bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination};
use ring::signature::{ED25519, Ed25519KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path};
use std::process::Command;
use std::time::Duration;

/// Canonical schema version for `[proof.carrier]` in `.decapod/config.toml`.
pub const CARRIER_POLICY_SCHEMA: &str = "decapod.proof-carrier.v1";
/// Canonical schema version for verified source-of-truth Git acceptance receipts.
pub const GIT_ACCEPTANCE_SCHEMA: &str = "decapod.git-acceptance.v1";
/// Canonical schema version for signed external proof carrier envelopes.
pub const CARRIER_PROOF_ENVELOPE_SCHEMA: &str = "decapod.carrier-proof-envelope.v1";
/// Canonical schema version for pinned container runtime measurements.
pub const PINNED_CONTAINER_RECEIPT_SCHEMA: &str = "decapod.pinned-container-executor.v1";
/// Environment variable supplying an external carrier proof envelope path outside the checkout.
pub const CARRIER_PROOF_PATH_ENV: &str = "DECAPOD_CARRIER_PROOF_PATH";

const MAX_ENVELOPE_BYTES: u64 = 1024 * 1024;
const MAX_COMMITS_VERIFIED: usize = 4096;
const MAX_CONTAINER_TOOLCHAIN_BYTES: u64 = 128 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(60);

fn default_carrier_schema() -> String {
    CARRIER_POLICY_SCHEMA.to_string()
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Explicitly declared Git forge or hosting topology.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ForgeKind {
    Github,
    Forgejo,
    Gitea,
    Gitlab,
    SelfHostedGit,
    LocalGit,
}

impl ForgeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Forgejo => "forgejo",
            Self::Gitea => "gitea",
            Self::Gitlab => "gitlab",
            Self::SelfHostedGit => "self_hosted_git",
            Self::LocalGit => "local_git",
        }
    }

    pub const fn is_self_hosted_forge(self) -> bool {
        matches!(self, Self::Forgejo | Self::Gitea | Self::Gitlab)
    }

    /// Validate that the resolved repository remote and local-target mode match
    /// the independently accepted forge declaration.
    pub fn validate_remote_compatibility(
        self,
        remote_url: &str,
        canonical_local_target: bool,
    ) -> Result<(), String> {
        let trimmed = remote_url.trim();
        let is_github = crate::core::workspace::is_github_remote_url(trimmed);
        match self {
            Self::LocalGit => {
                if !canonical_local_target {
                    return Err(
                        "CARRIER_FORGE_REMOTE_MISMATCH: forge='local_git' requires accepted proof.repository_contract.canonical_local_target = true".into(),
                    );
                }
                Ok(())
            }
            Self::Github => {
                if canonical_local_target || !is_github {
                    return Err(
                        "CARRIER_FORGE_REMOTE_MISMATCH: forge='github' requires a canonical GitHub remote and canonical_local_target = false".into(),
                    );
                }
                Ok(())
            }
            Self::Forgejo | Self::Gitea | Self::Gitlab | Self::SelfHostedGit => {
                if canonical_local_target {
                    return Err(format!(
                        "CARRIER_FORGE_REMOTE_MISMATCH: forge='{}' cannot be combined with canonical_local_target = true",
                        self.as_str()
                    ));
                }
                if trimmed.is_empty() {
                    return Err(format!(
                        "CARRIER_FORGE_REMOTE_MISMATCH: forge='{}' requires an accepted Git remote URL",
                        self.as_str()
                    ));
                }
                if is_github {
                    return Err(format!(
                        "CARRIER_FORGE_REMOTE_MISMATCH: forge='{}' cannot target a github.com remote",
                        self.as_str()
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Explicitly declared independent proof executor carrier.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProofExecutorKind {
    PinnedLocalCommand,
    PinnedLocalContainer,
    ForgejoActions,
    GiteaActions,
    GitlabCi,
    CustomRunner,
}

impl ProofExecutorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PinnedLocalCommand => "pinned_local_command",
            Self::PinnedLocalContainer => "pinned_local_container",
            Self::ForgejoActions => "forgejo_actions",
            Self::GiteaActions => "gitea_actions",
            Self::GitlabCi => "gitlab_ci",
            Self::CustomRunner => "custom_runner",
        }
    }

    pub const fn is_local_executor(self) -> bool {
        matches!(self, Self::PinnedLocalCommand | Self::PinnedLocalContainer)
    }

    pub const fn is_external_attestation_executor(self) -> bool {
        matches!(
            self,
            Self::ForgejoActions | Self::GiteaActions | Self::GitlabCi | Self::CustomRunner
        )
    }
}

/// Source-of-truth Git acceptance policy, decoupled from forge PR/CI APIs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitAcceptancePolicy {
    /// Optional explicit accepted target ref (e.g. `refs/heads/main`).
    /// Defaults to `refs/heads/<base_branch>` when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
    /// Require the accepted base commit to be an ancestor of candidate HEAD.
    #[serde(default = "default_true")]
    pub require_fast_forward: bool,
    /// Require every commit in `accepted_base..HEAD` to carry a valid
    /// cryptographic Git signature against signers pinned on the accepted base.
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_signed_commits: bool,
    /// Repository-relative path to an SSH `allowed_signers` file read strictly
    /// from the accepted base commit (`git show <base>:<path>`), never HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_signers_path: Option<String>,
    /// Optional inline SSH `allowed_signers` entries pinned in accepted config.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_signers: Vec<String>,
    /// Require committed `HEAD^{tree}` to match a completely clean worktree/index.
    #[serde(default = "default_true")]
    pub require_clean_tree: bool,
}

impl Default for GitAcceptancePolicy {
    fn default() -> Self {
        Self {
            target_ref: None,
            require_fast_forward: true,
            require_signed_commits: false,
            allowed_signers_path: None,
            allowed_signers: Vec::new(),
            require_clean_tree: true,
        }
    }
}

impl GitAcceptancePolicy {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(target_ref) = &self.target_ref {
            let trimmed = target_ref.trim();
            if trimmed != target_ref
                || !trimmed.starts_with("refs/")
                || trimmed.contains([' ', '\t', '\n', '\r', '\0'])
                || trimmed.contains("..")
            {
                return Err(
                    "CARRIER_GIT_ACCEPTANCE_INVALID: git_acceptance.target_ref must be a canonical refs/* name".into(),
                );
            }
        }
        if let Some(path) = &self.allowed_signers_path
            && !is_safe_repo_relative_path(path)
        {
            return Err(
                "CARRIER_GIT_ACCEPTANCE_INVALID: git_acceptance.allowed_signers_path must be a safe repository-relative file path".into(),
            );
        }
        for line in &self.allowed_signers {
            if line.trim().is_empty() || line.contains(['\n', '\r', '\0']) {
                return Err(
                    "CARRIER_GIT_ACCEPTANCE_INVALID: git_acceptance.allowed_signers entries must be non-empty single lines".into(),
                );
            }
        }
        if self.require_signed_commits
            && self.allowed_signers_path.is_none()
            && self.allowed_signers.is_empty()
        {
            return Err(
                "CARRIER_GIT_ACCEPTANCE_INVALID: require_signed_commits = true requires accepted allowed_signers_path or allowed_signers".into(),
            );
        }
        Ok(())
    }
}

/// Explicit container network isolation policy for `pinned_local_container`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContainerNetworkMode {
    #[default]
    None,
    Bridge,
    Host,
}

impl ContainerNetworkMode {
    pub const fn as_cli_value(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bridge => "bridge",
            Self::Host => "host",
        }
    }
}

/// Pinned local OCI/container proof executor declaration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PinnedContainerExecutorSpec {
    /// Absolute canonical path to an installed OCI runtime outside the checkout.
    pub runtime: String,
    /// Immutable digest-pinned OCI image reference (`<repo>@sha256:<64 hex>`).
    pub image: String,
    /// Network isolation mode (`none` by default for deterministic offline proof).
    #[serde(default)]
    pub network: ContainerNetworkMode,
    /// Mount container root filesystem read-only (default `true`).
    #[serde(default = "default_true")]
    pub read_only_root: bool,
    /// Optional extra reviewed host runtime files measured alongside `runtime`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub toolchain_files: BTreeMap<String, String>,
}

impl PinnedContainerExecutorSpec {
    pub fn validate(&self) -> Result<(), String> {
        let runtime_path = Path::new(&self.runtime);
        if self.runtime.trim().is_empty()
            || self.runtime.contains(['\n', '\r', '\0'])
            || !runtime_path.is_absolute()
        {
            return Err(
                "CARRIER_CONTAINER_INVALID: container.runtime must be an absolute path to an installed OCI runtime".into(),
            );
        }
        if !is_digest_pinned_image(&self.image) {
            return Err(
                "CARRIER_CONTAINER_IMAGE_UNPINNED: container.image must be an immutable digest-pinned reference (<name>@sha256:<64 lower hex>)".into(),
            );
        }
        for (label, file_path) in &self.toolchain_files {
            if label.trim().is_empty() || label == "runtime" {
                return Err(
                    "CARRIER_CONTAINER_INVALID: invalid container.toolchain_files label".into(),
                );
            }
            if !Path::new(file_path).is_absolute() || file_path.contains(['\n', '\r', '\0']) {
                return Err(format!(
                    "CARRIER_CONTAINER_INVALID: container.toolchain_files.{label} must be an absolute path"
                ));
            }
        }
        Ok(())
    }

    /// Build deterministic fail-closed OCI run arguments with zero shell interpretation.
    pub fn build_container_args(
        &self,
        snapshot_root: &Path,
        workdir: &str,
        command: &str,
        args: &[String],
    ) -> Result<Vec<String>, String> {
        if !snapshot_root.is_absolute() {
            return Err("CARRIER_CONTAINER_INVALID: snapshot_root must be an absolute path".into());
        }
        if command.trim().is_empty() || command.contains('\0') {
            return Err("CARRIER_CONTAINER_INVALID: command must be non-empty".into());
        }
        let container_workdir = if workdir.is_empty() || workdir == "." {
            "/workspace".to_string()
        } else {
            if !is_safe_repo_relative_path(workdir) {
                return Err(
                    "CARRIER_CONTAINER_INVALID: workdir must be a safe repository-relative path"
                        .into(),
                );
            }
            format!("/workspace/{workdir}")
        };
        let mut out = vec![
            "run".to_string(),
            "--rm".to_string(),
            format!("--network={}", self.network.as_cli_value()),
        ];
        if self.read_only_root {
            out.push("--read-only".to_string());
        }
        out.push("-v".to_string());
        out.push(format!("{}:/workspace:ro", snapshot_root.display()));
        out.push("-w".to_string());
        out.push(container_workdir);
        out.push(self.image.clone());
        out.push(command.to_string());
        out.extend(args.iter().cloned());
        Ok(out)
    }
}

/// Accepted external proof runner contract (Forgejo Actions, Gitea Actions,
/// GitLab CI, or custom webhook/runner).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExternalRunnerSpec {
    /// Expected independent runner identity pinned on the accepted target.
    pub runner_id: String,
    /// Optional HTTPS forge/runner API or webhook base URL (no embedded credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    /// 32-byte Ed25519 public key (64 lowercase hex chars) pinned on the accepted
    /// target for authenticating signed `CarrierProofEnvelope` receipts.
    pub attestation_public_key_hex: String,
    /// Required check/job names that must all succeed (`exit_code == 0 && passed`).
    pub required_checks: Vec<String>,
    /// Optional required artifact names that must carry `sha256:<64 hex>` digests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_artifacts: Vec<String>,
    /// Optional default external file path (must be absolute and outside the checkout).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation_file: Option<String>,
}

impl ExternalRunnerSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.runner_id.trim().is_empty()
            || self.runner_id.trim() != self.runner_id
            || self.runner_id.contains(['\n', '\r', '\0'])
        {
            return Err(
                "CARRIER_RUNNER_INVALID: external_runner.runner_id must be a non-empty identifier"
                    .into(),
            );
        }
        if decode_exact_hex_32(&self.attestation_public_key_hex).is_err() {
            return Err(
                "CARRIER_RUNNER_INVALID: external_runner.attestation_public_key_hex must be 64 lowercase hex chars (32-byte Ed25519 public key)".into(),
            );
        }
        if let Some(url) = &self.endpoint_url {
            let trimmed = url.trim();
            if trimmed != url
                || !trimmed.starts_with("https://")
                || trimmed.len() <= "https://".len()
                || trimmed.contains(['\n', '\r', '\0', ' '])
            {
                return Err(
                    "CARRIER_RUNNER_INVALID: external_runner.endpoint_url must be a clean https:// URL".into(),
                );
            }
            let authority = trimmed
                .strip_prefix("https://")
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            if authority.is_empty() || authority.contains('@') {
                return Err(
                    "CARRIER_RUNNER_INVALID: external_runner.endpoint_url must not contain embedded credentials".into(),
                );
            }
        }
        if self.required_checks.is_empty() {
            return Err(
                "CARRIER_RUNNER_INVALID: external_runner.required_checks must list at least one required check".into(),
            );
        }
        let mut seen_checks = BTreeSet::new();
        for check in &self.required_checks {
            if check.trim().is_empty()
                || check.trim() != check
                || !seen_checks.insert(check.as_str())
            {
                return Err(format!(
                    "CARRIER_RUNNER_INVALID: invalid or duplicate required_check '{check}'"
                ));
            }
        }
        let mut seen_artifacts = BTreeSet::new();
        for artifact in &self.required_artifacts {
            if artifact.trim().is_empty()
                || artifact.trim() != artifact
                || !seen_artifacts.insert(artifact.as_str())
            {
                return Err(format!(
                    "CARRIER_RUNNER_INVALID: invalid or duplicate required_artifact '{artifact}'"
                ));
            }
        }
        if let Some(path) = &self.attestation_file
            && (!Path::new(path).is_absolute() || path.contains(['\n', '\r', '\0']))
        {
            return Err(
                "CARRIER_RUNNER_INVALID: external_runner.attestation_file must be an absolute path outside the repository checkout".into(),
            );
        }
        Ok(())
    }
}

/// Top-level `[proof.carrier]` declaration in `.decapod/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProofCarrierConfig {
    #[serde(default = "default_carrier_schema")]
    pub schema: String,
    pub forge: ForgeKind,
    pub executor: ProofExecutorKind,
    #[serde(default)]
    pub git_acceptance: GitAcceptancePolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<PinnedContainerExecutorSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_runner: Option<ExternalRunnerSpec>,
}

impl ProofCarrierConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CARRIER_POLICY_SCHEMA {
            return Err(format!(
                "CARRIER_SCHEMA_UNSUPPORTED: expected schema '{CARRIER_POLICY_SCHEMA}', got '{}'",
                self.schema
            ));
        }
        self.git_acceptance.validate()?;
        match self.executor {
            ProofExecutorKind::PinnedLocalCommand => {
                if self.container.is_some() {
                    return Err(
                        "CARRIER_CONFIG_CONFLICT: [proof.carrier.container] is only permitted when executor = 'pinned_local_container'".into(),
                    );
                }
                if self.external_runner.is_some() {
                    return Err(
                        "CARRIER_CONFIG_CONFLICT: [proof.carrier.external_runner] is not permitted when executor = 'pinned_local_command'".into(),
                    );
                }
            }
            ProofExecutorKind::PinnedLocalContainer => {
                let container = self.container.as_ref().ok_or_else(|| {
                    "CARRIER_CONTAINER_MISSING: executor = 'pinned_local_container' requires [proof.carrier.container]".to_string()
                })?;
                if self.external_runner.is_some() {
                    return Err(
                        "CARRIER_CONFIG_CONFLICT: [proof.carrier.external_runner] cannot be combined with executor = 'pinned_local_container'".into(),
                    );
                }
                container.validate()?;
            }
            ProofExecutorKind::ForgejoActions
            | ProofExecutorKind::GiteaActions
            | ProofExecutorKind::GitlabCi
            | ProofExecutorKind::CustomRunner => {
                if self.container.is_some() {
                    return Err(format!(
                        "CARRIER_CONFIG_CONFLICT: [proof.carrier.container] cannot be combined with executor = '{}'",
                        self.executor.as_str()
                    ));
                }
                let runner = self.external_runner.as_ref().ok_or_else(|| {
                    format!(
                        "CARRIER_RUNNER_MISSING: executor = '{}' requires [proof.carrier.external_runner]",
                        self.executor.as_str()
                    )
                })?;
                runner.validate()?;
            }
        }
        Ok(())
    }

    pub fn policy_digest(&self) -> Result<String, String> {
        let bytes =
            serde_json::to_vec(self).map_err(|e| format!("CARRIER_POLICY_SERIALIZATION: {e}"))?;
        Ok(sha256_prefixed(&bytes))
    }
}

/// Candidate-cannot-authorize-itself acceptance check for `[proof.carrier]`.
pub fn verify_carrier_acceptance(
    candidate: Option<&ProofCarrierConfig>,
    accepted: Option<&ProofCarrierConfig>,
    strict_decapod_profile: bool,
    uses_remote_preflight: bool,
    canonical_local_target: bool,
    remote_url: &str,
) -> Result<(), String> {
    if candidate != accepted {
        return Err(
            "CARRIER_POLICY_NOT_ACCEPTED: candidate cannot introduce, remove, or modify [proof.carrier]; the exact forge, executor, git_acceptance, container, and external_runner policy must already be accepted on the target base commit".into(),
        );
    }
    let Some(carrier) = candidate else {
        return Ok(());
    };
    carrier.validate()?;
    if strict_decapod_profile {
        return Err(
            "CARRIER_PROFILE_CONFLICT: [proof.carrier] cannot override or replace decapod.pr-readiness.v1 strict source-CI profile".into(),
        );
    }
    if uses_remote_preflight {
        return Err(
            "CARRIER_POLICY_CONFLICT: [proof.carrier] is mutually exclusive with validation_buildkite_preflights and validation_github_actions_preflights".into(),
        );
    }
    carrier
        .forge
        .validate_remote_compatibility(remote_url, canonical_local_target)?;
    Ok(())
}

/// Verified receipt emitted by source-of-truth Git acceptance verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitAcceptanceReceipt {
    pub schema: String,
    pub target_ref: String,
    pub accepted_base_revision: String,
    pub head_revision: String,
    pub tree_digest: String,
    pub fast_forward_verified: bool,
    pub clean_tree_verified: bool,
    pub commits_verified: usize,
    pub signed_commits_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signers_digest: Option<String>,
}

/// Verify source-of-truth Git acceptance independently of any forge PR/CI API.
///
/// Signers for `require_signed_commits` are read strictly from `accepted_base_sha`
/// (and accepted inline config), never from the candidate worktree or candidate HEAD.
pub fn verify_git_acceptance(
    repo_root: &Path,
    git_program: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    default_target_ref: &str,
    policy: &GitAcceptancePolicy,
) -> Result<GitAcceptanceReceipt, String> {
    policy.validate()?;
    if !is_git_oid(accepted_base_sha) || !is_git_oid(candidate_head_sha) {
        return Err("GIT_ACCEPTANCE_INVALID_OID: expected canonical commit OIDs".into());
    }
    let target_ref = policy
        .target_ref
        .as_deref()
        .unwrap_or(default_target_ref)
        .to_string();
    if !target_ref.starts_with("refs/") {
        return Err("GIT_ACCEPTANCE_INVALID_TARGET_REF: expected canonical refs/* target".into());
    }
    run_git(
        repo_root,
        git_program,
        &["check-ref-format", &target_ref],
        "GIT_ACCEPTANCE_INVALID_TARGET_REF",
    )?;

    let clean_tree_verified = if policy.require_clean_tree {
        let porcelain = run_git(
            repo_root,
            git_program,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            "GIT_ACCEPTANCE_STATUS_FAILED",
        )?;
        if !porcelain.is_empty() {
            return Err(
                "GIT_ACCEPTANCE_DIRTY_TREE: candidate checkout has uncommitted changes".into(),
            );
        }
        true
    } else {
        false
    };

    let tree_digest = run_git_text(
        repo_root,
        git_program,
        &[
            "rev-parse",
            "--verify",
            &format!("{candidate_head_sha}^{{tree}}"),
        ],
        "GIT_ACCEPTANCE_TREE_INVALID",
    )?;
    if !is_git_oid(&tree_digest) {
        return Err("GIT_ACCEPTANCE_TREE_INVALID: candidate tree did not resolve to an OID".into());
    }

    let fast_forward_verified = if policy.require_fast_forward {
        run_git(
            repo_root,
            git_program,
            &[
                "merge-base",
                "--is-ancestor",
                accepted_base_sha,
                candidate_head_sha,
            ],
            "GIT_ACCEPTANCE_NOT_FAST_FORWARD",
        )
        .map_err(|_| {
            format!(
                "GIT_ACCEPTANCE_NOT_FAST_FORWARD: accepted base {accepted_base_sha} is not an ancestor of candidate HEAD {candidate_head_sha}"
            )
        })?;
        true
    } else {
        false
    };

    let rev_list_raw = run_git_text(
        repo_root,
        git_program,
        &[
            "rev-list",
            "--reverse",
            &format!("{accepted_base_sha}..{candidate_head_sha}"),
        ],
        "GIT_ACCEPTANCE_HISTORY_FAILED",
    )?;
    let commits: Vec<&str> = rev_list_raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if commits.len() > MAX_COMMITS_VERIFIED {
        return Err(format!(
            "GIT_ACCEPTANCE_HISTORY_TOO_LARGE: {} commits exceeds limit {MAX_COMMITS_VERIFIED}",
            commits.len()
        ));
    }

    let (signed_commits_verified, signers_digest) = if policy.require_signed_commits {
        let mut signers_buf = Vec::new();
        if let Some(signers_path) = &policy.allowed_signers_path {
            // Strictly read allowed_signers from the ACCEPTED BASE commit,
            // never from candidate HEAD or the mutable worktree.
            let blob = run_git(
                repo_root,
                git_program,
                &["show", &format!("{accepted_base_sha}:{signers_path}")],
                "GIT_ACCEPTANCE_SIGNERS_UNAVAILABLE",
            )
            .map_err(|_| {
                format!(
                    "GIT_ACCEPTANCE_SIGNERS_UNAVAILABLE: could not read accepted base allowed_signers at {accepted_base_sha}:{signers_path}"
                )
            })?;
            signers_buf.extend_from_slice(&blob);
            if !signers_buf.ends_with(b"\n") {
                signers_buf.push(b'\n');
            }
        }
        for line in &policy.allowed_signers {
            signers_buf.extend_from_slice(line.as_bytes());
            signers_buf.push(b'\n');
        }
        if signers_buf.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(
                "GIT_ACCEPTANCE_SIGNERS_EMPTY: accepted base allowed_signers contains no keys"
                    .into(),
            );
        }
        let digest = sha256_prefixed(&signers_buf);
        let temp_dir = tempfile::Builder::new()
            .prefix("decapod-accepted-signers-")
            .tempdir()
            .map_err(|e| format!("GIT_ACCEPTANCE_SIGNERS_IO: {e}"))?;
        let signers_file = temp_dir.path().join("allowed_signers");
        write_private_file(&signers_file, &signers_buf)?;
        let signers_cfg = format!("gpg.ssh.allowedSignersFile={}", signers_file.display());

        let targets: Vec<&str> = if commits.is_empty() {
            vec![candidate_head_sha]
        } else {
            commits.clone()
        };
        for commit in &targets {
            run_git(
                repo_root,
                git_program,
                &[
                    "-c",
                    "gpg.format=ssh",
                    "-c",
                    &signers_cfg,
                    "verify-commit",
                    commit,
                ],
                "GIT_ACCEPTANCE_SIGNATURE_FAILED",
            )
            .map_err(|_| {
                format!(
                    "GIT_ACCEPTANCE_SIGNATURE_FAILED: commit {commit} failed cryptographic signature verification against accepted base signers ({digest})"
                )
            })?;
        }
        (true, Some(digest))
    } else {
        (false, None)
    };

    Ok(GitAcceptanceReceipt {
        schema: GIT_ACCEPTANCE_SCHEMA.to_string(),
        target_ref,
        accepted_base_revision: accepted_base_sha.to_string(),
        head_revision: candidate_head_sha.to_string(),
        tree_digest,
        fast_forward_verified,
        clean_tree_verified,
        commits_verified: if commits.is_empty() { 1 } else { commits.len() },
        signed_commits_verified,
        signers_digest,
    })
}

/// Byte-measured receipt for a `pinned_local_container` executor runtime.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PinnedContainerMeasurement {
    pub schema: String,
    pub runtime: String,
    pub runtime_sha256: String,
    pub image: String,
    pub network: ContainerNetworkMode,
    pub read_only_root: bool,
    pub toolchain_digests: BTreeMap<String, String>,
}

/// Measure the pinned OCI runtime binary and any declared host toolchain files,
/// refusing symlinks, missing files, or files located inside the candidate checkout.
pub fn measure_pinned_container_runtime(
    repo_root: &Path,
    spec: &PinnedContainerExecutorSpec,
) -> Result<PinnedContainerMeasurement, String> {
    spec.validate()?;
    let canonical_root = repo_root
        .canonicalize()
        .map_err(|e| format!("CARRIER_CONTAINER_IO: cannot canonicalize repo root: {e}"))?;
    let runtime_path = Path::new(&spec.runtime);
    let runtime_sha256 = hash_external_regular_file(&canonical_root, runtime_path, "runtime")?;
    let mut toolchain_digests = BTreeMap::new();
    for (label, path) in &spec.toolchain_files {
        let digest = hash_external_regular_file(&canonical_root, Path::new(path), label)?;
        toolchain_digests.insert(label.clone(), digest);
    }
    Ok(PinnedContainerMeasurement {
        schema: PINNED_CONTAINER_RECEIPT_SCHEMA.to_string(),
        runtime: spec.runtime.clone(),
        runtime_sha256,
        image: spec.image.clone(),
        network: spec.network,
        read_only_root: spec.read_only_root,
        toolchain_digests,
    })
}

/// Single check outcome inside an independently signed external carrier envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CarrierCheckOutcome {
    pub name: String,
    pub exit_code: i32,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub artifacts: BTreeMap<String, String>,
}

/// Signed payload emitted by an independent external proof executor
/// (Forgejo Actions, Gitea Actions, GitLab CI, or custom webhook/runner).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CarrierProofPayload {
    pub schema: String,
    pub forge: ForgeKind,
    pub executor: ProofExecutorKind,
    pub runner_id: String,
    pub repository: String,
    pub work_branch: String,
    pub accepted_base_revision: String,
    pub head_revision: String,
    pub tree_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_plan_digest: Option<String>,
    pub checks: Vec<CarrierCheckOutcome>,
    pub issued_at_epoch: u64,
}

/// Cryptographically signed external proof carrier envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CarrierProofEnvelope {
    pub payload: CarrierProofPayload,
    /// 64-byte Ed25519 signature (128 lowercase hex chars) over canonical JSON of `payload`.
    pub signature_ed25519_hex: String,
    /// Optional explicit cryptographic agility descriptor (`decapod.crypto-agility.v1`, `#2454`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crypto_agility: Option<crate::core::crypto_agility::CryptoAgilityDescriptor>,
}

/// Sign a `CarrierProofPayload` with an Ed25519 PKCS#8 private key.
pub fn sign_carrier_proof_envelope(
    payload: CarrierProofPayload,
    pkcs8_key_bytes: &[u8],
) -> Result<CarrierProofEnvelope, String> {
    let key_pair = Ed25519KeyPair::from_pkcs8(pkcs8_key_bytes)
        .map_err(|_| "CARRIER_PROOF_SIGNING_KEY_INVALID: invalid Ed25519 PKCS#8 key".to_string())?;
    let canonical =
        serde_json::to_vec(&payload).map_err(|e| format!("CARRIER_PROOF_SERIALIZATION: {e}"))?;
    let sig = key_pair.sign(&canonical);
    Ok(CarrierProofEnvelope {
        payload,
        signature_ed25519_hex: encode_hex_lower(sig.as_ref()),
        crypto_agility: Some(
            crate::core::crypto_agility::CryptoAgilityDescriptor::classical_ed25519_sha256(),
        ),
    })
}

/// Expected identity binding supplied by the kernel validator (never from the envelope).
#[derive(Debug, Clone)]
pub struct ExternalProofExpectation<'a> {
    pub repository: &'a str,
    pub work_branch: &'a str,
    pub accepted_base_revision: &'a str,
    pub head_revision: &'a str,
    pub tree_digest: &'a str,
    pub expected_plan_digest: &'a str,
}

/// Verified receipt emitted after authenticating an external proof carrier envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerifiedCarrierProof {
    pub schema: String,
    pub forge: ForgeKind,
    pub executor: ProofExecutorKind,
    pub runner_id: String,
    pub envelope_digest: String,
    pub verified_checks: Vec<String>,
    pub verified_artifacts: BTreeMap<String, String>,
    pub issued_at_epoch: u64,
}

/// Authenticate and verify an independently signed external proof carrier envelope.
///
/// Enforces candidate-cannot-authorize-itself:
/// - Refuses any envelope located inside the repository checkout or `.git` metadata.
/// - Verifies Ed25519 signature against the accepted-base-pinned public key.
/// - Verifies exact match against kernel-captured repository, branch, base, head,
///   tree digest, and optional `expected_plan_digest`.
/// - Verifies every accepted required check passed with `exit_code == 0` and every
///   accepted required artifact carries a valid `sha256:<64 hex>` digest.
pub fn verify_external_carrier_proof(
    envelope_path: &Path,
    repo_root: &Path,
    git_dir: &Path,
    carrier: &ProofCarrierConfig,
    expected: &ExternalProofExpectation<'_>,
) -> Result<VerifiedCarrierProof, String> {
    carrier.validate()?;
    let runner = carrier.external_runner.as_ref().ok_or_else(|| {
        "CARRIER_RUNNER_MISSING: external_runner contract is required for external carrier proof"
            .to_string()
    })?;
    if !envelope_path.is_absolute() {
        return Err(
            "CARRIER_PROOF_PATH_INVALID: external carrier proof path must be absolute".into(),
        );
    }
    let meta = fs::symlink_metadata(envelope_path).map_err(|e| {
        format!(
            "CARRIER_PROOF_UNAVAILABLE: cannot inspect carrier proof envelope at {}: {e}",
            envelope_path.display()
        )
    })?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(
            "CARRIER_PROOF_PATH_INVALID: carrier proof envelope must be a regular non-symlink file"
                .into(),
        );
    }
    if meta.len() == 0 || meta.len() > MAX_ENVELOPE_BYTES {
        return Err(
            "CARRIER_PROOF_SIZE_INVALID: carrier proof envelope must be 1..=1048576 bytes".into(),
        );
    }
    let canonical_envelope = envelope_path
        .canonicalize()
        .map_err(|e| format!("CARRIER_PROOF_UNAVAILABLE: {e}"))?;
    let canonical_root = repo_root
        .canonicalize()
        .map_err(|e| format!("CARRIER_PROOF_UNAVAILABLE: {e}"))?;
    let canonical_git = git_dir
        .canonicalize()
        .map_err(|e| format!("CARRIER_PROOF_UNAVAILABLE: {e}"))?;
    if canonical_envelope.starts_with(&canonical_root)
        || canonical_envelope.starts_with(&canonical_git)
    {
        return Err(
            "CARRIER_PROOF_IN_CHECKOUT_REJECTED: carrier proof envelope must reside outside the candidate repository checkout and Git metadata".into(),
        );
    }

    let raw_bytes = read_bounded_regular_file(&canonical_envelope, MAX_ENVELOPE_BYTES)?;
    let envelope_digest = sha256_prefixed(&raw_bytes);
    let envelope: CarrierProofEnvelope =
        serde_json::from_slice(&raw_bytes).map_err(|e| format!("CARRIER_PROOF_MALFORMED: {e}"))?;
    if let Some(ref agility) = envelope.crypto_agility {
        agility.validate()?;
    }
    let payload = &envelope.payload;

    if payload.schema != CARRIER_PROOF_ENVELOPE_SCHEMA {
        return Err(format!(
            "CARRIER_PROOF_SCHEMA_INVALID: expected '{CARRIER_PROOF_ENVELOPE_SCHEMA}', got '{}'",
            payload.schema
        ));
    }

    // Verify Ed25519 signature over canonical JSON bytes of `payload`.
    let pub_key = decode_exact_hex_32(&runner.attestation_public_key_hex)?;
    let sig_bytes = decode_exact_hex_64(&envelope.signature_ed25519_hex).map_err(|_| {
        "CARRIER_PROOF_SIGNATURE_INVALID: signature_ed25519_hex must be 128 lowercase hex chars"
            .to_string()
    })?;
    let canonical_payload =
        serde_json::to_vec(payload).map_err(|e| format!("CARRIER_PROOF_SERIALIZATION: {e}"))?;
    UnparsedPublicKey::new(&ED25519, &pub_key)
        .verify(&canonical_payload, &sig_bytes)
        .map_err(|_| {
            "CARRIER_PROOF_SIGNATURE_INVALID: Ed25519 signature verification failed against accepted base public key".to_string()
        })?;

    // Verify exact carrier, runner, and material identity binding.
    if payload.forge != carrier.forge
        || payload.executor != carrier.executor
        || payload.runner_id != runner.runner_id
        || payload.repository != expected.repository
        || payload.work_branch != expected.work_branch
        || payload.accepted_base_revision != expected.accepted_base_revision
        || payload.head_revision != expected.head_revision
        || payload.tree_digest != expected.tree_digest
    {
        return Err(
            "CARRIER_PROOF_IDENTITY_MISMATCH: signed envelope does not match current accepted forge, executor, runner_id, repository, branch, base, head, or tree_digest".into(),
        );
    }
    if let Some(plan_digest) = &payload.expected_plan_digest
        && plan_digest != expected.expected_plan_digest
    {
        return Err(
            "CARRIER_PROOF_IDENTITY_MISMATCH: signed envelope expected_plan_digest does not match kernel-derived proof plan".into(),
        );
    }

    // Verify all required checks passed with exit_code == 0 and collect artifacts.
    let mut by_name: BTreeMap<&str, &CarrierCheckOutcome> = BTreeMap::new();
    let mut all_artifacts: BTreeMap<String, String> = BTreeMap::new();
    for check in &payload.checks {
        if by_name.insert(check.name.as_str(), check).is_some() {
            return Err(format!(
                "CARRIER_PROOF_DUPLICATE_CHECK: duplicate check '{}' in signed envelope",
                check.name
            ));
        }
        for (art_name, art_digest) in &check.artifacts {
            if !is_sha256_digest(art_digest) {
                return Err(format!(
                    "CARRIER_PROOF_ARTIFACT_INVALID: artifact '{art_name}' in check '{}' lacks a valid sha256:<64 hex> digest",
                    check.name
                ));
            }
            if let Some(prev) = all_artifacts.insert(art_name.clone(), art_digest.clone())
                && prev != *art_digest
            {
                return Err(format!(
                    "CARRIER_PROOF_ARTIFACT_CONFLICT: artifact '{art_name}' reported conflicting digests"
                ));
            }
        }
    }

    let mut verified_checks = Vec::with_capacity(runner.required_checks.len());
    for req in &runner.required_checks {
        let Some(outcome) = by_name.get(req.as_str()) else {
            return Err(format!(
                "CARRIER_PROOF_CHECK_MISSING: required check '{req}' absent from signed carrier envelope"
            ));
        };
        if !outcome.passed || outcome.exit_code != 0 {
            return Err(format!(
                "CARRIER_PROOF_CHECK_FAILED: required check '{req}' did not pass (passed={}, exit_code={})",
                outcome.passed, outcome.exit_code
            ));
        }
        verified_checks.push(req.clone());
    }

    let mut verified_artifacts = BTreeMap::new();
    for req_art in &runner.required_artifacts {
        let Some(digest) = all_artifacts.get(req_art) else {
            return Err(format!(
                "CARRIER_PROOF_ARTIFACT_MISSING: required artifact '{req_art}' absent from signed carrier envelope"
            ));
        };
        verified_artifacts.insert(req_art.clone(), digest.clone());
    }

    Ok(VerifiedCarrierProof {
        schema: CARRIER_PROOF_ENVELOPE_SCHEMA.to_string(),
        forge: carrier.forge,
        executor: carrier.executor,
        runner_id: runner.runner_id.clone(),
        envelope_digest,
        verified_checks,
        verified_artifacts,
        issued_at_epoch: payload.issued_at_epoch,
    })
}

/// Compact structured carrier summary surfaced in `ValidationReport` and CLI/RPC JSON.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CarrierReadinessSummary {
    pub schema: String,
    pub forge: ForgeKind,
    pub executor: ProofExecutorKind,
    pub policy_digest: String,
    pub git_acceptance: GitAcceptanceReceipt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_measurement: Option<PinnedContainerMeasurement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_proof: Option<VerifiedCarrierProof>,
}

fn is_safe_repo_relative_path(path: &str) -> bool {
    if path.trim().is_empty() || path.trim() != path || path.contains(['\n', '\r', '\0']) {
        return false;
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for comp in p.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            _ => return false,
        }
    }
    has_normal
}

fn is_digest_pinned_image(image: &str) -> bool {
    let trimmed = image.trim();
    if trimmed != image || trimmed.contains([' ', '\t', '\n', '\r', '\0']) {
        return false;
    }
    let Some((repo, digest)) = trimmed.rsplit_once("@sha256:") else {
        return false;
    };
    !repo.is_empty() && !repo.starts_with('-') && is_lower_hex_64(digest)
}

fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(is_lower_hex_64)
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_git_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_fixed<const N: usize>(hex: &str) -> Result<[u8; N], String> {
    if hex.len() != N * 2 {
        return Err(format!("expected {} lowercase hex chars", N * 2));
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; N];
    for i in 0..N {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err("expected lowercase hexadecimal character".into()),
    }
}

fn decode_exact_hex_32(hex: &str) -> Result<[u8; 32], String> {
    decode_hex_fixed::<32>(hex)
}

fn decode_exact_hex_64(hex: &str) -> Result<[u8; 64], String> {
    decode_hex_fixed::<64>(hex)
}

fn read_bounded_regular_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("CARRIER_IO_ERROR: cannot open {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("CARRIER_IO_ERROR: cannot stat {}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!(
            "CARRIER_IO_ERROR: {} is not a bounded regular file",
            path.display()
        ));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("CARRIER_IO_ERROR: cannot read {}: {e}", path.display()))?;
    if buf.len() as u64 > limit {
        return Err(format!(
            "CARRIER_IO_ERROR: {} exceeded size limit",
            path.display()
        ));
    }
    Ok(buf)
}

fn hash_external_regular_file(
    canonical_repo_root: &Path,
    path: &Path,
    label: &str,
) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        format!(
            "CARRIER_CONTAINER_TOOL_UNAVAILABLE: cannot stat {label} at {}: {e}",
            path.display()
        )
    })?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(format!(
            "CARRIER_CONTAINER_TOOL_INVALID: {label} at {} must be a canonical regular file (not a symlink)",
            path.display()
        ));
    }
    let canonical = path.canonicalize().map_err(|e| {
        format!(
            "CARRIER_CONTAINER_TOOL_UNAVAILABLE: cannot canonicalize {label} at {}: {e}",
            path.display()
        )
    })?;
    if canonical != path {
        return Err(format!(
            "CARRIER_CONTAINER_TOOL_INVALID: {label} path {} must be canonical (resolved to {})",
            path.display(),
            canonical.display()
        ));
    }
    if canonical.starts_with(canonical_repo_root) {
        return Err(format!(
            "CARRIER_CONTAINER_TOOL_IN_CHECKOUT: {label} at {} must reside outside the candidate repository checkout",
            canonical.display()
        ));
    }
    let bytes = read_bounded_regular_file(&canonical, MAX_CONTAINER_TOOLCHAIN_BYTES)?;
    Ok(sha256_prefixed(&bytes))
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("GIT_ACCEPTANCE_SIGNERS_IO: {e}"))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("GIT_ACCEPTANCE_SIGNERS_IO: {e}"))
}

fn run_git(
    repo_root: &Path,
    git_program: &Path,
    args: &[&str],
    error_code: &str,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(git_program);
    cmd.current_dir(repo_root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .args(["--no-replace-objects", "-c", "protocol.allow=never"])
        .args(args);
    let capture = cmd
        .bounded_capture(
            ProcessLimits {
                timeout: GIT_TIMEOUT,
                max_output_bytes: 4 * 1024 * 1024,
            },
            &Cancellation::default(),
        )
        .map_err(|e| format!("{error_code}: git execution failed: {e}"))?;
    if capture.termination != Termination::Exited || !capture.output.status.success() {
        return Err(format!(
            "{error_code}: git {:?} failed (exit={:?})",
            args.first().copied().unwrap_or(""),
            capture.output.status.code()
        ));
    }
    Ok(capture.output.stdout)
}

fn run_git_text(
    repo_root: &Path,
    git_program: &Path,
    args: &[&str],
    error_code: &str,
) -> Result<String, String> {
    let bytes = run_git(repo_root, git_program, args, error_code)?;
    String::from_utf8(bytes)
        .map(|s| s.trim().to_string())
        .map_err(|_| format!("{error_code}: non-UTF8 git output"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::KeyPair;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn sample_keypair() -> (Vec<u8>, String) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("generate ed25519 pkcs8");
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse keypair");
        let pub_hex = encode_hex_lower(kp.public_key().as_ref());
        (pkcs8.as_ref().to_vec(), pub_hex)
    }

    fn forgejo_local_carrier() -> ProofCarrierConfig {
        ProofCarrierConfig {
            schema: CARRIER_POLICY_SCHEMA.to_string(),
            forge: ForgeKind::Forgejo,
            executor: ProofExecutorKind::PinnedLocalCommand,
            git_acceptance: GitAcceptancePolicy::default(),
            container: None,
            external_runner: None,
        }
    }

    fn git_bin() -> PathBuf {
        for candidate in [
            "/usr/bin/git",
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
        ] {
            let p = PathBuf::from(candidate);
            if p.is_file() {
                return p.canonicalize().unwrap_or(p);
            }
        }
        panic!("git binary not found");
    }

    fn run_git_raw(dir: &Path, args: &[&str]) -> String {
        let out = Command::new(git_bin())
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed:\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn carrier_config_validates_forges_executors_and_rejects_conflicts() {
        let valid = forgejo_local_carrier();
        assert!(valid.validate().is_ok());

        // Container executor requires digest-pinned image
        let mut container_cfg = ProofCarrierConfig {
            schema: CARRIER_POLICY_SCHEMA.to_string(),
            forge: ForgeKind::Gitea,
            executor: ProofExecutorKind::PinnedLocalContainer,
            git_acceptance: GitAcceptancePolicy::default(),
            container: Some(PinnedContainerExecutorSpec {
                runtime: "/usr/bin/podman".to_string(),
                image: "ghcr.io/example/ci:latest".to_string(),
                network: ContainerNetworkMode::None,
                read_only_root: true,
                toolchain_files: BTreeMap::new(),
            }),
            external_runner: None,
        };
        assert!(
            container_cfg
                .validate()
                .unwrap_err()
                .contains("CARRIER_CONTAINER_IMAGE_UNPINNED")
        );

        container_cfg.container.as_mut().unwrap().image =
            format!("ghcr.io/example/ci@sha256:{}", "a".repeat(64));
        assert!(container_cfg.validate().is_ok());

        // External runner requires valid Ed25519 hex key and non-empty checks
        let (_, pub_hex) = sample_keypair();
        let mut runner_cfg = ProofCarrierConfig {
            schema: CARRIER_POLICY_SCHEMA.to_string(),
            forge: ForgeKind::Forgejo,
            executor: ProofExecutorKind::ForgejoActions,
            git_acceptance: GitAcceptancePolicy::default(),
            container: None,
            external_runner: Some(ExternalRunnerSpec {
                runner_id: "forgejo-runner-01".to_string(),
                endpoint_url: Some("https://git.example.org/api/v1".to_string()),
                attestation_public_key_hex: pub_hex,
                required_checks: vec!["unit-tests".to_string()],
                required_artifacts: vec!["build-manifest".to_string()],
                attestation_file: None,
            }),
        };
        assert!(runner_cfg.validate().is_ok());

        // Embedded credentials in endpoint_url are rejected
        runner_cfg.external_runner.as_mut().unwrap().endpoint_url =
            Some("https://user:secret@git.example.org/api/v1".to_string());
        assert!(
            runner_cfg
                .validate()
                .unwrap_err()
                .contains("CARRIER_RUNNER_INVALID")
        );
    }

    #[test]
    fn candidate_cannot_introduce_or_mutate_carrier_policy() {
        let accepted = forgejo_local_carrier();
        // Candidate introducing carrier when accepted has none -> rejected
        let err = verify_carrier_acceptance(
            Some(&accepted),
            None,
            false,
            false,
            false,
            "https://codeberg.org/org/repo.git",
        )
        .unwrap_err();
        assert!(err.contains("CARRIER_POLICY_NOT_ACCEPTED"));

        // Candidate changing forge -> rejected
        let mut mutated = accepted.clone();
        mutated.forge = ForgeKind::Gitlab;
        let err = verify_carrier_acceptance(
            Some(&mutated),
            Some(&accepted),
            false,
            false,
            false,
            "https://codeberg.org/org/repo.git",
        )
        .unwrap_err();
        assert!(err.contains("CARRIER_POLICY_NOT_ACCEPTED"));

        // Matching accepted carrier on Forgejo remote succeeds
        assert!(
            verify_carrier_acceptance(
                Some(&accepted),
                Some(&accepted),
                false,
                false,
                false,
                "https://codeberg.org/org/repo.git",
            )
            .is_ok()
        );

        // Cannot override decapod.pr-readiness.v1 strict profile
        let err = verify_carrier_acceptance(
            Some(&accepted),
            Some(&accepted),
            true,
            false,
            false,
            "https://codeberg.org/org/repo.git",
        )
        .unwrap_err();
        assert!(err.contains("CARRIER_PROFILE_CONFLICT"));

        // Forgejo carrier cannot target github.com
        let err = verify_carrier_acceptance(
            Some(&accepted),
            Some(&accepted),
            false,
            false,
            false,
            "https://github.com/org/repo.git",
        )
        .unwrap_err();
        assert!(err.contains("CARRIER_FORGE_REMOTE_MISMATCH"));
    }

    #[test]
    fn signed_external_carrier_envelope_enforces_custody_and_negative_controls() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        let git_dir = repo.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        let (pkcs8, pub_hex) = sample_keypair();
        let (wrong_pkcs8, _) = sample_keypair();

        let carrier = ProofCarrierConfig {
            schema: CARRIER_POLICY_SCHEMA.to_string(),
            forge: ForgeKind::Forgejo,
            executor: ProofExecutorKind::ForgejoActions,
            git_acceptance: GitAcceptancePolicy::default(),
            container: None,
            external_runner: Some(ExternalRunnerSpec {
                runner_id: "forgejo-prod-1".to_string(),
                endpoint_url: Some("https://forgejo.example.org".to_string()),
                attestation_public_key_hex: pub_hex,
                required_checks: vec!["cargo-test".to_string(), "lint".to_string()],
                required_artifacts: vec!["test-report".to_string()],
                attestation_file: None,
            }),
        };

        let base = "1".repeat(40);
        let head = "2".repeat(40);
        let tree = "3".repeat(40);
        let plan_digest = format!("sha256:{}", "4".repeat(64));
        let artifact_digest = format!("sha256:{}", "5".repeat(64));

        let expected = ExternalProofExpectation {
            repository: "git-remote:abc",
            work_branch: "agent/test/feat_1",
            accepted_base_revision: &base,
            head_revision: &head,
            tree_digest: &tree,
            expected_plan_digest: &plan_digest,
        };

        let make_payload = || CarrierProofPayload {
            schema: CARRIER_PROOF_ENVELOPE_SCHEMA.to_string(),
            forge: ForgeKind::Forgejo,
            executor: ProofExecutorKind::ForgejoActions,
            runner_id: "forgejo-prod-1".to_string(),
            repository: "git-remote:abc".to_string(),
            work_branch: "agent/test/feat_1".to_string(),
            accepted_base_revision: base.clone(),
            head_revision: head.clone(),
            tree_digest: tree.clone(),
            expected_plan_digest: Some(plan_digest.clone()),
            checks: vec![
                CarrierCheckOutcome {
                    name: "cargo-test".to_string(),
                    exit_code: 0,
                    passed: true,
                    artifacts: BTreeMap::from([(
                        "test-report".to_string(),
                        artifact_digest.clone(),
                    )]),
                },
                CarrierCheckOutcome {
                    name: "lint".to_string(),
                    exit_code: 0,
                    passed: true,
                    artifacts: BTreeMap::new(),
                },
            ],
            issued_at_epoch: 1_796_900_000,
        };

        // Positive control: external signed envelope verifies cleanly
        let env_ok = sign_carrier_proof_envelope(make_payload(), &pkcs8).unwrap();
        let ext_path = tmp.path().join("carrier-proof.json");
        fs::write(&ext_path, serde_json::to_vec_pretty(&env_ok).unwrap()).unwrap();
        let verified =
            verify_external_carrier_proof(&ext_path, &repo, &git_dir, &carrier, &expected).unwrap();
        assert_eq!(verified.runner_id, "forgejo-prod-1");
        assert_eq!(verified.verified_checks, vec!["cargo-test", "lint"]);
        assert_eq!(
            verified.verified_artifacts.get("test-report"),
            Some(&artifact_digest)
        );

        // Negative 1: envelope placed INSIDE candidate checkout is rejected!
        let in_repo = repo.join("forged-proof.json");
        fs::write(&in_repo, serde_json::to_vec_pretty(&env_ok).unwrap()).unwrap();
        let err = verify_external_carrier_proof(&in_repo, &repo, &git_dir, &carrier, &expected)
            .unwrap_err();
        assert!(err.contains("CARRIER_PROOF_IN_CHECKOUT_REJECTED"));

        // Negative 2: wrong Ed25519 signing key is rejected!
        let env_bad_key = sign_carrier_proof_envelope(make_payload(), &wrong_pkcs8).unwrap();
        let bad_key_path = tmp.path().join("bad-key.json");
        fs::write(
            &bad_key_path,
            serde_json::to_vec_pretty(&env_bad_key).unwrap(),
        )
        .unwrap();
        let err =
            verify_external_carrier_proof(&bad_key_path, &repo, &git_dir, &carrier, &expected)
                .unwrap_err();
        assert!(err.contains("CARRIER_PROOF_SIGNATURE_INVALID"));

        // Negative 3: failing exit code on required check is rejected!
        let mut failed_payload = make_payload();
        failed_payload.checks[0].exit_code = 1;
        failed_payload.checks[0].passed = false;
        let env_failed = sign_carrier_proof_envelope(failed_payload, &pkcs8).unwrap();
        let failed_path = tmp.path().join("failed.json");
        fs::write(
            &failed_path,
            serde_json::to_vec_pretty(&env_failed).unwrap(),
        )
        .unwrap();
        let err = verify_external_carrier_proof(&failed_path, &repo, &git_dir, &carrier, &expected)
            .unwrap_err();
        assert!(err.contains("CARRIER_PROOF_CHECK_FAILED"));

        // Negative 4: mismatched head_revision is rejected!
        let mut stale_payload = make_payload();
        stale_payload.head_revision = "9".repeat(40);
        let env_stale = sign_carrier_proof_envelope(stale_payload, &pkcs8).unwrap();
        let stale_path = tmp.path().join("stale.json");
        fs::write(&stale_path, serde_json::to_vec_pretty(&env_stale).unwrap()).unwrap();
        let err = verify_external_carrier_proof(&stale_path, &repo, &git_dir, &carrier, &expected)
            .unwrap_err();
        assert!(err.contains("CARRIER_PROOF_IDENTITY_MISMATCH"));
    }

    #[test]
    fn git_acceptance_enforces_fast_forward_clean_tree_and_accepted_base_signers() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        run_git_raw(&repo, &["init", "-b", "main"]);
        run_git_raw(&repo, &["config", "user.name", "Carrier Test"]);
        run_git_raw(&repo, &["config", "user.email", "carrier@example.org"]);

        // Generate two distinct Ed25519 SSH signing keys: accepted vs rogue candidate
        let keys_dir = tmp.path().join("keys");
        fs::create_dir_all(&keys_dir).unwrap();
        let accepted_key = keys_dir.join("accepted_ed25519");
        let rogue_key = keys_dir.join("rogue_ed25519");
        for key in [&accepted_key, &rogue_key] {
            let status = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()])
                .status()
                .expect("run ssh-keygen");
            assert!(status.success(), "ssh-keygen failed");
        }
        let accepted_pub = fs::read_to_string(keys_dir.join("accepted_ed25519.pub")).unwrap();
        let rogue_pub = fs::read_to_string(keys_dir.join("rogue_ed25519.pub")).unwrap();

        // Commit accepted base with `.decapod/allowed_signers` containing ONLY accepted_key
        fs::create_dir_all(repo.join(".decapod")).unwrap();
        fs::write(
            repo.join(".decapod/allowed_signers"),
            format!("carrier@example.org {}", accepted_pub.trim()),
        )
        .unwrap();
        run_git_raw(&repo, &["add", ".decapod/allowed_signers"]);
        run_git_raw(&repo, &["commit", "-m", "chore: accepted base signers"]);
        let base_sha = run_git_raw(&repo, &["rev-parse", "HEAD"]);

        let policy = GitAcceptancePolicy {
            target_ref: Some("refs/heads/main".to_string()),
            require_fast_forward: true,
            require_signed_commits: true,
            allowed_signers_path: Some(".decapod/allowed_signers".to_string()),
            allowed_signers: Vec::new(),
            require_clean_tree: true,
        };

        // Positive: commit signed with accepted key passes
        run_git_raw(&repo, &["checkout", "-b", "feature/signed"]);
        fs::write(repo.join("work.txt"), "verified\n").unwrap();
        run_git_raw(&repo, &["add", "work.txt"]);
        run_git_raw(
            &repo,
            &[
                "-c",
                "gpg.format=ssh",
                "-c",
                &format!("user.signingkey={}", accepted_key.display()),
                "commit",
                "-S",
                "-m",
                "feat: signed by accepted maintainer",
            ],
        );
        let signed_head = run_git_raw(&repo, &["rev-parse", "HEAD"]);
        let receipt = verify_git_acceptance(
            &repo,
            &git_bin(),
            &base_sha,
            &signed_head,
            "refs/heads/main",
            &policy,
        )
        .unwrap();
        assert!(receipt.fast_forward_verified);
        assert!(receipt.clean_tree_verified);
        assert!(receipt.signed_commits_verified);
        assert_eq!(receipt.commits_verified, 1);
        assert!(receipt.signers_digest.is_some());

        // Negative 1: dirty worktree fails closed
        fs::write(repo.join("untracked.txt"), "dirty\n").unwrap();
        let err = verify_git_acceptance(
            &repo,
            &git_bin(),
            &base_sha,
            &signed_head,
            "refs/heads/main",
            &policy,
        )
        .unwrap_err();
        assert!(err.contains("GIT_ACCEPTANCE_DIRTY_TREE"));
        fs::remove_file(repo.join("untracked.txt")).unwrap();

        // Negative 2: candidate-self-authorization attack — candidate appends rogue_key
        // to `.decapod/allowed_signers` and signs commit with rogue_key -> MUST FAIL!
        run_git_raw(
            &repo,
            &["checkout", "-b", "feature/rogue-signer", &base_sha],
        );
        fs::write(
            repo.join(".decapod/allowed_signers"),
            format!(
                "carrier@example.org {}\ncarrier@example.org {}\n",
                accepted_pub.trim(),
                rogue_pub.trim()
            ),
        )
        .unwrap();
        run_git_raw(&repo, &["add", ".decapod/allowed_signers"]);
        run_git_raw(
            &repo,
            &[
                "-c",
                "gpg.format=ssh",
                "-c",
                &format!("user.signingkey={}", rogue_key.display()),
                "commit",
                "-S",
                "-m",
                "attack: self-authorize rogue signing key",
            ],
        );
        let rogue_head = run_git_raw(&repo, &["rev-parse", "HEAD"]);
        let err = verify_git_acceptance(
            &repo,
            &git_bin(),
            &base_sha,
            &rogue_head,
            "refs/heads/main",
            &policy,
        )
        .unwrap_err();
        assert!(err.contains("GIT_ACCEPTANCE_SIGNATURE_FAILED"));
    }

    #[test]
    fn pinned_container_executor_measures_external_runtime_and_rejects_in_repo_binary() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let external_runtime = tmp.path().join("fake-podman");
        fs::write(&external_runtime, b"#!/bin/sh\necho ok\n").unwrap();
        let canonical_runtime = external_runtime.canonicalize().unwrap();

        let spec = PinnedContainerExecutorSpec {
            runtime: canonical_runtime.to_string_lossy().into_owned(),
            image: format!("registry.example.org/ci@sha256:{}", "b".repeat(64)),
            network: ContainerNetworkMode::None,
            read_only_root: true,
            toolchain_files: BTreeMap::new(),
        };
        let measured = measure_pinned_container_runtime(&repo, &spec).unwrap();
        assert!(is_sha256_digest(&measured.runtime_sha256));
        assert_eq!(measured.network, ContainerNetworkMode::None);

        let args = spec
            .build_container_args(
                &tmp.path().join("snap"),
                ".",
                "cargo",
                &["test".to_string()],
            )
            .unwrap();
        assert_eq!(args[0], "run");
        assert!(args.contains(&"--network=none".to_string()));
        assert!(args.contains(&"--read-only".to_string()));

        // Runtime located inside candidate checkout is rejected!
        let in_repo_runtime = repo.join("evil-docker");
        fs::write(&in_repo_runtime, b"#!/bin/sh\nexit 0\n").unwrap();
        let bad_spec = PinnedContainerExecutorSpec {
            runtime: in_repo_runtime
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            ..spec
        };
        let err = measure_pinned_container_runtime(&repo, &bad_spec).unwrap_err();
        assert!(err.contains("CARRIER_CONTAINER_TOOL_IN_CHECKOUT"));
    }
}
