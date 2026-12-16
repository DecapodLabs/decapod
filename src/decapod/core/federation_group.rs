//! Federated repository-group manifest (`decapod.federation.group.v1`),
//! local-first zero-egress discovery, bounded read-only cross-repo inquisition
//! projections, canonical `xrepo:` provenance refs, and non-spoofing
//! `CrossRepoReceiptRef` verification (`DecapodLabs/decapod#2448`).
//!
//! Hard invariants:
//! - **Local-first & zero-egress**: discovery and projections only inspect local
//!   checkouts via read-only Git/filesystem queries and never write to member
//!   repositories or contact remote networks.
//! - **No false global atomicity**: every discovery and projection envelope
//!   records independent per-repo `(repo_id, commit_sha, hash_alg, branch, tag,
//!   tree_sha)` watermarks with explicit `atomic_global_snapshot: false` and
//!   explicit `unobserved` / `stale` disclosures.
//! - **Bounded traversal**: cross-repo blast-radius and lineage projections are
//!   hard-bounded to at most `MAX_FEDERATION_HOPS` (`4`) hops.
//! - **Hard non-spoofing**: an upstream repository's verified receipt acts
//!   strictly as an input precondition (`grants_downstream_readiness: false`)
//!   and NEVER satisfies or weakens downstream `decapod validate` or
//!   `CompositionalAuthority`.

use crate::core::error::DecapodError;
use clap::{Args, Subcommand};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FEDERATION_GROUP_SCHEMA_VERSION: &str = "decapod.federation.group.v1";
pub const FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA: &str = "decapod.federation.group-bundle.v1";
pub const FEDERATION_GROUP_DISCOVERY_SCHEMA: &str = "decapod.federation.group-discovery.v1";
pub const FEDERATION_GROUP_CONVERGENCE_SCHEMA: &str = "decapod.federation.group-convergence.v1";
pub const FEDERATION_GROUP_BLAST_RADIUS_SCHEMA: &str = "decapod.federation.group-blast-radius.v1";
pub const FEDERATION_GROUP_LINEAGE_SCHEMA: &str = "decapod.federation.group-lineage.v1";
pub const CROSS_REPO_RECEIPT_REF_SCHEMA: &str = "decapod.xrepo-receipt-ref.v1";

pub const MAX_FEDERATION_HOPS: usize = 4;
pub const MAX_GROUP_MANIFEST_BYTES: usize = 512 * 1024;
pub const MAX_GROUP_MEMBERS: usize = 256;
pub const MAX_GROUP_EDGES: usize = 1024;
pub const MAX_RELEASE_TRAINS: usize = 64;

pub const DEFAULT_GROUP_MANIFEST_CANDIDATES: &[&str] = &[
    "decapod-group.toml",
    ".decapod/federation-group.toml",
    "decapod-group.json",
    ".decapod/federation-group.json",
];

/// Supported Git object hash algorithms for per-repo commit/tree anchors.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum GitHashAlg {
    #[default]
    Sha1,
    Sha256,
}

impl GitHashAlg {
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

    pub fn validate_sha(self, sha: &str) -> Result<(), DecapodError> {
        let trimmed = sha.trim();
        let expected = self.expected_hex_len();
        if trimmed.len() != expected
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || trimmed.bytes().all(|b| b == b'0')
        {
            return Err(DecapodError::ValidationError(format!(
                "INVALID_COMMIT_SHA: expected {expected} lowercase hex chars for {}, got '{trimmed}'",
                self.as_str()
            )));
        }
        Ok(())
    }

    pub fn detect_from_sha(sha: &str) -> Option<Self> {
        let trimmed = sha.trim();
        if trimmed.len() == 40
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && !trimmed.bytes().all(|b| b == b'0')
        {
            Some(Self::Sha1)
        } else if trimmed.len() == 64
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && !trimmed.bytes().all(|b| b == b'0')
        {
            Some(Self::Sha256)
        } else {
            None
        }
    }
}

/// Typed cross-repo dependency edge kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossRepoEdgeKind {
    Contract,
    Artifact,
    Iac,
    Runtime,
}

impl CrossRepoEdgeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Contract => "contract",
            Self::Artifact => "artifact",
            Self::Iac => "iac",
            Self::Runtime => "runtime",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_schema_version() -> String {
    FEDERATION_GROUP_SCHEMA_VERSION.to_string()
}

/// Member repository declared in a `decapod.federation.group.v1` manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupMemberRepo {
    /// Canonical repository identifier (e.g. `org/repo` or `github.com/org/repo`).
    pub canonical_repo: String,
    /// Engineering role (e.g. `core_library`, `storage_crate`, `service`, `client`, `iac`, `toolchain`).
    pub role: String,
    /// Accepted default branch name (e.g. `main` or `master`).
    pub default_branch: String,
    /// Optional local relative checkout path under the discovery workspace root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    /// Expected Git object hash algorithm for this member repo.
    #[serde(default)]
    pub hash_alg: GitHashAlg,
}

/// Directed cross-repo contract, artifact, IaC, or runtime dependency edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossRepoEdge {
    pub edge_id: String,
    pub kind: CrossRepoEdgeKind,
    /// Upstream producer repository (`canonical_repo`).
    pub from_repo: String,
    /// Downstream consumer repository (`canonical_repo`).
    pub to_repo: String,
    /// Versioned contract/artifact/IaC identifier (e.g. `schema:events.v1` or `crate:core-db`).
    pub contract_ref: String,
    /// Optional pinned version or digest expected across this edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_version_or_digest: Option<String>,
    #[serde(default = "default_true")]
    pub required: bool,
}

/// Ordered release-train stage grouping repositories that promote together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseTrainStage {
    pub stage_index: u32,
    pub name: String,
    pub repos: Vec<String>,
    #[serde(default = "default_true")]
    pub requires_prior_stage_green: bool,
}

/// Multi-stage release train declared in a repo-group manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseTrain {
    pub train_id: String,
    pub stages: Vec<ReleaseTrainStage>,
}

/// Canonical `decapod.federation.group.v1` repository-group manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FederationGroupManifest {
    #[serde(default = "default_schema_version")]
    pub schema: String,
    pub group_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Must always remain `false`; cross-repo discovery never claims global atomic snapshots.
    #[serde(default)]
    pub atomic_global_snapshot: bool,
    #[serde(default)]
    pub members: Vec<GroupMemberRepo>,
    #[serde(default)]
    pub edges: Vec<CrossRepoEdge>,
    #[serde(default)]
    pub release_trains: Vec<ReleaseTrain>,
}

impl FederationGroupManifest {
    /// Parse a manifest deterministically from either JSON or TOML and validate all invariants.
    pub fn parse_str(raw: &str) -> Result<Self, DecapodError> {
        if raw.len() > MAX_GROUP_MANIFEST_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_MANIFEST_TOO_LARGE: manifest exceeds {MAX_GROUP_MANIFEST_BYTES} bytes"
            )));
        }
        let trimmed = raw.trim();
        let manifest: Self = if trimmed.starts_with('{') {
            serde_json::from_str(trimmed).map_err(|err| {
                DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_PARSE_ERROR: invalid JSON manifest: {err}"
                ))
            })?
        } else {
            toml::from_str(trimmed).map_err(|err| {
                DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_PARSE_ERROR: invalid TOML manifest: {err}"
                ))
            })?
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn load_from_path(path: &Path) -> Result<Self, DecapodError> {
        let raw = fs::read_to_string(path).map_err(DecapodError::IoError)?;
        Self::parse_str(&raw)
    }

    /// Locate a default manifest file under `root` without modifying any files.
    pub fn resolve_manifest_path(
        root: &Path,
        explicit: Option<&Path>,
    ) -> Result<PathBuf, DecapodError> {
        if let Some(path) = explicit {
            let candidate = if path.is_absolute() {
                path.to_path_buf()
            } else {
                root.join(path)
            };
            if !candidate.is_file() {
                return Err(DecapodError::NotFound(format!(
                    "federation group manifest not found at {}",
                    candidate.display()
                )));
            }
            return Ok(candidate);
        }
        for rel in DEFAULT_GROUP_MANIFEST_CANDIDATES {
            let candidate = root.join(rel);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        Err(DecapodError::NotFound(format!(
            "no federation group manifest found under {} (checked {})",
            root.display(),
            DEFAULT_GROUP_MANIFEST_CANDIDATES.join(", ")
        )))
    }

    /// Validate structural, path-safety, referential, and non-atomicity invariants.
    pub fn validate(&self) -> Result<(), DecapodError> {
        if self.schema != FEDERATION_GROUP_SCHEMA_VERSION {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_MANIFEST_SCHEMA_MISMATCH: expected '{FEDERATION_GROUP_SCHEMA_VERSION}', got '{}'",
                self.schema
            )));
        }
        if self.atomic_global_snapshot {
            return Err(DecapodError::ValidationError(
                "ATOMIC_GLOBAL_SNAPSHOT_FORBIDDEN: federation group manifests MUST preserve atomic_global_snapshot=false"
                    .to_string(),
            ));
        }
        validate_identifier("group_id", &self.group_id)?;
        if self.members.is_empty() {
            return Err(DecapodError::ValidationError(
                "GROUP_MANIFEST_EMPTY: at least one member repository is required".to_string(),
            ));
        }
        if self.members.len() > MAX_GROUP_MEMBERS {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_MANIFEST_TOO_MANY_MEMBERS: {} exceeds limit {MAX_GROUP_MEMBERS}",
                self.members.len()
            )));
        }
        if self.edges.len() > MAX_GROUP_EDGES {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_MANIFEST_TOO_MANY_EDGES: {} exceeds limit {MAX_GROUP_EDGES}",
                self.edges.len()
            )));
        }
        if self.release_trains.len() > MAX_RELEASE_TRAINS {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_MANIFEST_TOO_MANY_TRAINS: {} exceeds limit {MAX_RELEASE_TRAINS}",
                self.release_trains.len()
            )));
        }

        let mut member_ids = BTreeSet::new();
        for member in &self.members {
            validate_canonical_repo_id(&member.canonical_repo)?;
            if !member_ids.insert(member.canonical_repo.clone()) {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_DUPLICATE_MEMBER: duplicate canonical_repo '{}'",
                    member.canonical_repo
                )));
            }
            validate_identifier("member.role", &member.role)?;
            if member.default_branch.trim().is_empty()
                || member.default_branch.contains("..")
                || member.default_branch.chars().any(char::is_whitespace)
            {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_INVALID_BRANCH: invalid default_branch '{}' for '{}'",
                    member.default_branch, member.canonical_repo
                )));
            }
            if let Some(rel) = &member.local_path {
                validate_safe_relative_path(rel)?;
            }
        }

        let mut edge_ids = BTreeSet::new();
        for edge in &self.edges {
            validate_identifier("edge.edge_id", &edge.edge_id)?;
            if !edge_ids.insert(edge.edge_id.clone()) {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_DUPLICATE_EDGE: duplicate edge_id '{}'",
                    edge.edge_id
                )));
            }
            if !member_ids.contains(&edge.from_repo) {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_UNKNOWN_EDGE_SOURCE: from_repo '{}' is not a declared member",
                    edge.from_repo
                )));
            }
            if !member_ids.contains(&edge.to_repo) {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_UNKNOWN_EDGE_TARGET: to_repo '{}' is not a declared member",
                    edge.to_repo
                )));
            }
            if edge.from_repo == edge.to_repo {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_SELF_EDGE: edge '{}' cannot link '{}' to itself",
                    edge.edge_id, edge.from_repo
                )));
            }
            if edge.contract_ref.trim().is_empty() || edge.contract_ref.len() > 256 {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_INVALID_CONTRACT_REF: edge '{}' has invalid contract_ref",
                    edge.edge_id
                )));
            }
        }

        let mut train_ids = BTreeSet::new();
        for train in &self.release_trains {
            validate_identifier("release_train.train_id", &train.train_id)?;
            if !train_ids.insert(train.train_id.clone()) {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_DUPLICATE_TRAIN: duplicate train_id '{}'",
                    train.train_id
                )));
            }
            if train.stages.is_empty() {
                return Err(DecapodError::ValidationError(format!(
                    "GROUP_MANIFEST_EMPTY_TRAIN: release train '{}' must define at least one stage",
                    train.train_id
                )));
            }
            let mut stage_indices = BTreeSet::new();
            let mut prev_idx: Option<u32> = None;
            for stage in &train.stages {
                if !stage_indices.insert(stage.stage_index) {
                    return Err(DecapodError::ValidationError(format!(
                        "GROUP_MANIFEST_DUPLICATE_STAGE: duplicate stage_index {} in train '{}'",
                        stage.stage_index, train.train_id
                    )));
                }
                if let Some(prev) = prev_idx
                    && stage.stage_index <= prev
                {
                    return Err(DecapodError::ValidationError(format!(
                        "GROUP_MANIFEST_UNORDERED_STAGE: stage_index {} must be strictly increasing in train '{}'",
                        stage.stage_index, train.train_id
                    )));
                }
                prev_idx = Some(stage.stage_index);
                validate_identifier("stage.name", &stage.name)?;
                if stage.repos.is_empty() {
                    return Err(DecapodError::ValidationError(format!(
                        "GROUP_MANIFEST_EMPTY_STAGE: stage '{}' in train '{}' must list at least one repo",
                        stage.name, train.train_id
                    )));
                }
                for repo in &stage.repos {
                    if !member_ids.contains(repo) {
                        return Err(DecapodError::ValidationError(format!(
                            "GROUP_MANIFEST_UNKNOWN_STAGE_REPO: repo '{}' in train '{}' stage '{}' is not a declared member",
                            repo, train.train_id, stage.name
                        )));
                    }
                }
            }
        }

        Ok(())
    }

    /// Return a deterministically sorted canonical clone for hashing and signing.
    pub fn canonicalized(&self) -> Self {
        let mut clone = self.clone();
        clone
            .members
            .sort_by(|a, b| a.canonical_repo.cmp(&b.canonical_repo));
        clone.edges.sort_by(|a, b| a.edge_id.cmp(&b.edge_id));
        clone
            .release_trains
            .sort_by(|a, b| a.train_id.cmp(&b.train_id));
        for train in &mut clone.release_trains {
            train.stages.sort_by_key(|s| s.stage_index);
            for stage in &mut train.stages {
                stage.repos.sort();
                stage.repos.dedup();
            }
        }
        clone
    }

    /// Deterministic SHA-256 hex digest of the canonical manifest representation.
    pub fn canonical_sha256(&self) -> Result<String, DecapodError> {
        let canonical = self.canonicalized();
        let bytes = serde_json::to_vec(&canonical).map_err(|err| {
            DecapodError::ValidationError(format!("manifest canonicalization failed: {err}"))
        })?;
        Ok(sha256_hex(&bytes))
    }
}

/// Optional signed bundle parity with `core/org_overlay.rs` for offline
/// cryptographic verification of shared group manifests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedFederationGroupBundle {
    pub schema: String,
    pub manifest: FederationGroupManifest,
    pub issued_at_unix: u64,
    pub signer_key_id: String,
    pub bundle_sha256: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedGroupVerification {
    pub verified: bool,
    pub group_id: String,
    pub signer_key_id: String,
    pub bundle_sha256: String,
    pub issued_at_unix: u64,
}

impl SignedFederationGroupBundle {
    pub fn canonical_signing_payload(
        manifest: &FederationGroupManifest,
        issued_at_unix: u64,
        signer_key_id: &str,
    ) -> Result<(Vec<u8>, String), DecapodError> {
        manifest.validate()?;
        let payload = serde_json::json!({
            "schema": FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA,
            "manifest": manifest.canonicalized(),
            "issued_at_unix": issued_at_unix,
            "signer_key_id": signer_key_id,
        });
        let bytes = serde_json::to_vec(&payload).map_err(|err| {
            DecapodError::ValidationError(format!(
                "bundle signing payload serialization failed: {err}"
            ))
        })?;
        let digest = sha256_hex(&bytes);
        Ok((bytes, digest))
    }

    /// Offline Ed25519 signature and digest verification (zero network egress).
    pub fn verify_offline(
        &self,
        expected_public_key_hex: &str,
        expected_bundle_sha256: Option<&str>,
    ) -> Result<SignedGroupVerification, DecapodError> {
        if self.schema != FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_BUNDLE_SCHEMA_MISMATCH: expected '{FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA}', got '{}'",
                self.schema
            )));
        }
        validate_identifier("signer_key_id", &self.signer_key_id)?;
        let (payload_bytes, computed_sha) = Self::canonical_signing_payload(
            &self.manifest,
            self.issued_at_unix,
            &self.signer_key_id,
        )?;
        if computed_sha != self.bundle_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_BUNDLE_DIGEST_MISMATCH: expected '{}', computed '{computed_sha}'",
                self.bundle_sha256
            )));
        }
        if let Some(pinned) = expected_bundle_sha256
            && pinned != computed_sha
        {
            return Err(DecapodError::ValidationError(format!(
                "GROUP_BUNDLE_PIN_MISMATCH: expected pinned sha256 '{pinned}', got '{computed_sha}'"
            )));
        }
        let pubkey_bytes = decode_hex_fixed::<32>(expected_public_key_hex, "public_key_hex")?;
        let sig_bytes = decode_hex_fixed::<64>(&self.signature_hex, "signature_hex")?;
        let verifier = UnparsedPublicKey::new(&ED25519, &pubkey_bytes);
        verifier.verify(&payload_bytes, &sig_bytes).map_err(|_| {
            DecapodError::ValidationError(
                "GROUP_BUNDLE_SIGNATURE_INVALID: Ed25519 signature verification failed".to_string(),
            )
        })?;
        Ok(SignedGroupVerification {
            verified: true,
            group_id: self.manifest.group_id.clone(),
            signer_key_id: self.signer_key_id.clone(),
            bundle_sha256: computed_sha,
            issued_at_unix: self.issued_at_unix,
        })
    }
}

/// Independent per-repository observation status. Never collapses unobserved/stale into observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoObservationStatus {
    Observed,
    Stale,
    Unobserved,
    MissingLocalCheckout,
    Unreadable,
}

impl RepoObservationStatus {
    pub const fn is_fresh_observed(self) -> bool {
        matches!(self, Self::Observed)
    }
}

/// Independent per-repository Git/Decapod watermark anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoWatermark {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub hash_alg: GitHashAlg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
    pub decapod_managed: bool,
    pub observation_status: RepoObservationStatus,
    pub observed_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staleness_reason: Option<String>,
}

/// Result of zero-egress local-first repo-group discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupDiscoveryReport {
    pub schema: String,
    pub group_id: String,
    pub manifest_sha256: String,
    pub read_only: bool,
    pub authoritative: bool,
    /// Always `false`: per-repo watermarks are sampled independently without a global lock.
    pub atomic_global_snapshot: bool,
    pub observed_at_unix: u64,
    pub watermarks: Vec<RepoWatermark>,
    pub disclosures: Vec<String>,
}

/// Discover local checkouts declared by `manifest` without writing to any member repo.
pub fn discover_group_local(
    workspace_root: &Path,
    manifest: &FederationGroupManifest,
    max_commit_age_secs: Option<u64>,
    now_unix: u64,
) -> Result<GroupDiscoveryReport, DecapodError> {
    manifest.validate()?;
    let manifest_sha256 = manifest.canonical_sha256()?;
    let mut watermarks = Vec::with_capacity(manifest.members.len());
    let mut disclosures = vec![
        "atomic_global_snapshot=false: each member repo watermark was observed independently without cross-repo locking".to_string(),
    ];

    for member in &manifest.canonicalized().members {
        let resolved_rel = member
            .local_path
            .clone()
            .unwrap_or_else(|| default_local_dir_for_repo(&member.canonical_repo));
        let candidate_dir = workspace_root.join(&resolved_rel);
        if !candidate_dir.exists() {
            let reason = format!(
                "local checkout missing at relative path '{resolved_rel}' for '{}'",
                member.canonical_repo
            );
            disclosures.push(format!("unobserved: {reason}"));
            watermarks.push(RepoWatermark {
                repo_id: member.canonical_repo.clone(),
                local_path: Some(resolved_rel),
                commit_sha: None,
                hash_alg: member.hash_alg,
                branch: None,
                tag: None,
                tree_sha: None,
                dirty: None,
                decapod_managed: false,
                observation_status: RepoObservationStatus::MissingLocalCheckout,
                observed_at_unix: now_unix,
                staleness_reason: Some(reason),
            });
            continue;
        }

        let decapod_managed = candidate_dir.join(".decapod").join("config.toml").is_file();
        let commit_sha = git_read_only_stdout(&candidate_dir, &["rev-parse", "--verify", "HEAD"]);
        let Some(commit_sha) = commit_sha else {
            let reason = format!(
                "local checkout '{}' is not a readable Git worktree with HEAD",
                resolved_rel
            );
            disclosures.push(format!("unreadable: {reason}"));
            watermarks.push(RepoWatermark {
                repo_id: member.canonical_repo.clone(),
                local_path: Some(resolved_rel),
                commit_sha: None,
                hash_alg: member.hash_alg,
                branch: None,
                tag: None,
                tree_sha: None,
                dirty: None,
                decapod_managed,
                observation_status: RepoObservationStatus::Unreadable,
                observed_at_unix: now_unix,
                staleness_reason: Some(reason),
            });
            continue;
        };

        let detected_alg = GitHashAlg::detect_from_sha(&commit_sha).unwrap_or(member.hash_alg);
        let tree_sha =
            git_read_only_stdout(&candidate_dir, &["rev-parse", "--verify", "HEAD^{tree}"]);
        let branch = git_read_only_stdout(
            &candidate_dir,
            &["symbolic-ref", "--quiet", "--short", "HEAD"],
        );
        let tag = git_read_only_stdout(
            &candidate_dir,
            &["describe", "--tags", "--exact-match", "HEAD"],
        );
        let dirty = git_read_only_status_dirty(&candidate_dir);
        let commit_ts =
            git_read_only_stdout(&candidate_dir, &["show", "-s", "--format=%ct", "HEAD"])
                .and_then(|s| s.parse::<u64>().ok());

        let mut observation_status = RepoObservationStatus::Observed;
        let mut staleness_reason = None;
        if let (Some(max_age), Some(ct)) = (max_commit_age_secs, commit_ts)
            && now_unix.saturating_sub(ct) > max_age
        {
            let age = now_unix.saturating_sub(ct);
            let reason = format!(
                "HEAD commit for '{}' is {age}s old (exceeds staleness threshold {max_age}s)",
                member.canonical_repo
            );
            disclosures.push(format!("stale: {reason}"));
            observation_status = RepoObservationStatus::Stale;
            staleness_reason = Some(reason);
        }
        if detected_alg != member.hash_alg {
            disclosures.push(format!(
                "hash_alg_disclosure: '{}' declared {} but local HEAD is {}",
                member.canonical_repo,
                member.hash_alg.as_str(),
                detected_alg.as_str()
            ));
        }

        watermarks.push(RepoWatermark {
            repo_id: member.canonical_repo.clone(),
            local_path: Some(resolved_rel),
            commit_sha: Some(commit_sha),
            hash_alg: detected_alg,
            branch,
            tag,
            tree_sha,
            dirty,
            decapod_managed,
            observation_status,
            observed_at_unix: now_unix,
            staleness_reason,
        });
    }

    Ok(GroupDiscoveryReport {
        schema: FEDERATION_GROUP_DISCOVERY_SCHEMA.to_string(),
        group_id: manifest.group_id.clone(),
        manifest_sha256,
        read_only: true,
        authoritative: false,
        atomic_global_snapshot: false,
        observed_at_unix: now_unix,
        watermarks,
        disclosures,
    })
}

/// Generate a starter `decapod.federation.group.v1` manifest by scanning immediate
/// local subdirectories under `workspace_root` (read-only, zero-egress).
pub fn init_group_manifest_from_local_dirs(
    workspace_root: &Path,
    group_id: &str,
) -> Result<FederationGroupManifest, DecapodError> {
    validate_identifier("group_id", group_id)?;
    let mut members = Vec::new();
    let entries = fs::read_dir(workspace_root).map_err(DecapodError::IoError)?;
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let Some(dir_name) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if dir_name.starts_with('.') {
            continue;
        }
        let is_git = dir.join(".git").exists();
        let is_decapod = dir.join(".decapod").join("config.toml").is_file();
        if !is_git && !is_decapod {
            continue;
        }
        let canonical_repo = git_read_only_stdout(&dir, &["remote", "get-url", "origin"])
            .and_then(|url| crate::core::repo_identity::parse_github_repository(&url))
            .unwrap_or_else(|| format!("local/{dir_name}"));
        let default_branch =
            git_read_only_stdout(&dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
                .unwrap_or_else(|| "main".to_string());
        let hash_alg = git_read_only_stdout(&dir, &["rev-parse", "--verify", "HEAD"])
            .and_then(|sha| GitHashAlg::detect_from_sha(&sha))
            .unwrap_or(GitHashAlg::Sha1);
        members.push(GroupMemberRepo {
            canonical_repo,
            role: "service".to_string(),
            default_branch,
            local_path: Some(dir_name.to_string()),
            hash_alg,
        });
    }

    if members.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "GROUP_INIT_NO_REPOS: no local Git or Decapod repositories found under {}",
            workspace_root.display()
        )));
    }

    let manifest = FederationGroupManifest {
        schema: FEDERATION_GROUP_SCHEMA_VERSION.to_string(),
        group_id: group_id.to_string(),
        description: Some(format!(
            "Local-first federated repository group discovered under {}",
            workspace_root.display()
        )),
        atomic_global_snapshot: false,
        members,
        edges: Vec::new(),
        release_trains: Vec::new(),
    };
    manifest.validate()?;
    Ok(manifest)
}

/// Edge-level convergence state in `observe.group.convergence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeConvergenceState {
    Converged,
    Drifted,
    Unobserved,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeConvergenceEvaluation {
    pub edge_id: String,
    pub kind: CrossRepoEdgeKind,
    pub from_repo: String,
    pub to_repo: String,
    pub contract_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_pin: Option<String>,
    pub state: EdgeConvergenceState,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseStageReadiness {
    StageInputsConverged,
    BlockedByPriorStage,
    BlockedByDrift,
    UnobservedOrStale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseTrainStageEvaluation {
    pub stage_index: u32,
    pub name: String,
    pub repos: Vec<String>,
    pub readiness: ReleaseStageReadiness,
    /// Hard non-spoofing disclosure: stage readiness is an observational rollup only.
    pub grants_repo_validate_bypass: bool,
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseTrainEvaluation {
    pub train_id: String,
    pub stages: Vec<ReleaseTrainStageEvaluation>,
}

/// Read-only `observe.group.convergence` projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupConvergenceProjection {
    pub schema: String,
    pub group_id: String,
    pub manifest_sha256: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub atomic_global_snapshot: bool,
    pub watermarks: Vec<RepoWatermark>,
    pub edge_evaluations: Vec<EdgeConvergenceEvaluation>,
    pub release_trains: Vec<ReleaseTrainEvaluation>,
    pub disclosures: Vec<String>,
}

/// Evaluate cross-repo contract/version drift and release-train stage readiness (read-only).
pub fn observe_group_convergence(
    manifest: &FederationGroupManifest,
    discovery: &GroupDiscoveryReport,
    observed_edge_pins: &BTreeMap<String, String>,
) -> Result<GroupConvergenceProjection, DecapodError> {
    manifest.validate()?;
    if discovery.atomic_global_snapshot {
        return Err(DecapodError::ValidationError(
            "ATOMIC_GLOBAL_SNAPSHOT_FORBIDDEN: discovery input cannot assert atomic_global_snapshot=true"
                .to_string(),
        ));
    }
    let wm_map: BTreeMap<&str, &RepoWatermark> = discovery
        .watermarks
        .iter()
        .map(|w| (w.repo_id.as_str(), w))
        .collect();
    let mut disclosures = discovery.disclosures.clone();
    let mut edge_evaluations = Vec::with_capacity(manifest.edges.len());
    let mut drifted_repos: BTreeSet<String> = BTreeSet::new();

    for edge in &manifest.canonicalized().edges {
        let from_wm = wm_map.get(edge.from_repo.as_str()).copied();
        let to_wm = wm_map.get(edge.to_repo.as_str()).copied();
        let observed_pin = observed_edge_pins.get(&edge.edge_id).cloned();

        let (state, reason) = match (from_wm, to_wm) {
            (None, _) | (_, None) => (
                EdgeConvergenceState::Unobserved,
                "one or both endpoint repositories were not present in discovery watermarks"
                    .to_string(),
            ),
            (Some(fw), Some(tw))
                if !fw.observation_status.is_fresh_observed()
                    || !tw.observation_status.is_fresh_observed() =>
            {
                if matches!(fw.observation_status, RepoObservationStatus::Stale)
                    || matches!(tw.observation_status, RepoObservationStatus::Stale)
                {
                    (
                        EdgeConvergenceState::Stale,
                        format!(
                            "endpoint watermark stale (from={:?}, to={:?})",
                            fw.observation_status, tw.observation_status
                        ),
                    )
                } else {
                    (
                        EdgeConvergenceState::Unobserved,
                        format!(
                            "endpoint watermark unobserved (from={:?}, to={:?})",
                            fw.observation_status, tw.observation_status
                        ),
                    )
                }
            }
            (Some(_), Some(_)) => match (&edge.pinned_version_or_digest, &observed_pin) {
                (Some(expected), Some(actual)) if expected == actual => (
                    EdgeConvergenceState::Converged,
                    format!("observed pin '{actual}' matches declared pin"),
                ),
                (Some(expected), Some(actual)) => {
                    drifted_repos.insert(edge.to_repo.clone());
                    (
                        EdgeConvergenceState::Drifted,
                        format!("expected pin '{expected}' but observed '{actual}'"),
                    )
                }
                (Some(expected), None) => (
                    EdgeConvergenceState::Unobserved,
                    format!("declared pin '{expected}' has no observed pin evidence"),
                ),
                (None, _) => (
                    EdgeConvergenceState::Converged,
                    "both endpoint repositories observed fresh with no version pin mismatch"
                        .to_string(),
                ),
            },
        };

        if state != EdgeConvergenceState::Converged {
            disclosures.push(format!(
                "edge '{}' ({} -> {}): {:?} — {}",
                edge.edge_id, edge.from_repo, edge.to_repo, state, reason
            ));
        }

        edge_evaluations.push(EdgeConvergenceEvaluation {
            edge_id: edge.edge_id.clone(),
            kind: edge.kind,
            from_repo: edge.from_repo.clone(),
            to_repo: edge.to_repo.clone(),
            contract_ref: edge.contract_ref.clone(),
            expected_pin: edge.pinned_version_or_digest.clone(),
            observed_pin,
            state,
            reason,
        });
    }

    let mut release_trains = Vec::with_capacity(manifest.release_trains.len());
    for train in &manifest.canonicalized().release_trains {
        let mut stage_evals = Vec::with_capacity(train.stages.len());
        let mut prior_all_converged = true;

        for stage in &train.stages {
            let mut blockers = Vec::new();
            let mut has_unobserved_or_stale = false;
            let mut has_drift = false;

            for repo in &stage.repos {
                match wm_map.get(repo.as_str()).copied() {
                    None => {
                        has_unobserved_or_stale = true;
                        blockers.push(format!("repo '{repo}' unobserved in local discovery"));
                    }
                    Some(wm) if !wm.observation_status.is_fresh_observed() => {
                        has_unobserved_or_stale = true;
                        blockers.push(format!(
                            "repo '{repo}' has non-fresh watermark ({:?})",
                            wm.observation_status
                        ));
                    }
                    Some(wm) if wm.dirty == Some(true) => {
                        has_drift = true;
                        blockers.push(format!("repo '{repo}' has uncommitted local modifications"));
                    }
                    Some(_) => {}
                }
                if drifted_repos.contains(repo) {
                    has_drift = true;
                    blockers.push(format!("repo '{repo}' has drifted incoming contract pin"));
                }
            }

            let readiness = if stage.requires_prior_stage_green && !prior_all_converged {
                blockers.push("prior release-train stage is not converged".to_string());
                ReleaseStageReadiness::BlockedByPriorStage
            } else if has_drift {
                ReleaseStageReadiness::BlockedByDrift
            } else if has_unobserved_or_stale {
                ReleaseStageReadiness::UnobservedOrStale
            } else {
                ReleaseStageReadiness::StageInputsConverged
            };

            if readiness != ReleaseStageReadiness::StageInputsConverged {
                prior_all_converged = false;
            }

            stage_evals.push(ReleaseTrainStageEvaluation {
                stage_index: stage.stage_index,
                name: stage.name.clone(),
                repos: stage.repos.clone(),
                readiness,
                grants_repo_validate_bypass: false,
                blockers,
            });
        }

        release_trains.push(ReleaseTrainEvaluation {
            train_id: train.train_id.clone(),
            stages: stage_evals,
        });
    }

    Ok(GroupConvergenceProjection {
        schema: FEDERATION_GROUP_CONVERGENCE_SCHEMA.to_string(),
        group_id: manifest.group_id.clone(),
        manifest_sha256: manifest.canonical_sha256()?,
        read_only: true,
        authoritative: false,
        atomic_global_snapshot: false,
        watermarks: discovery.watermarks.clone(),
        edge_evaluations,
        release_trains,
        disclosures,
    })
}

/// Single impacted downstream repository in `observe.group.blast_radius`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlastRadiusNode {
    pub repo_id: String,
    pub hop: usize,
    pub via_edge_ids: Vec<String>,
    pub watermark: Option<RepoWatermark>,
}

/// Bounded read-only `observe.group.blast_radius` projection (<= 4 hops).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupBlastRadiusProjection {
    pub schema: String,
    pub group_id: String,
    pub source_repo: String,
    pub max_hops: usize,
    pub truncated_beyond_hop_bound: bool,
    pub read_only: bool,
    pub authoritative: bool,
    pub atomic_global_snapshot: bool,
    pub source_watermark: Option<RepoWatermark>,
    pub impacted: Vec<BlastRadiusNode>,
    pub disclosures: Vec<String>,
}

/// Evaluate transitive downstream blast radius from `source_repo` up to `max_hops` (hard-bounded <= 4).
pub fn observe_group_blast_radius(
    manifest: &FederationGroupManifest,
    discovery: &GroupDiscoveryReport,
    source_repo: &str,
    max_hops: usize,
) -> Result<GroupBlastRadiusProjection, DecapodError> {
    manifest.validate()?;
    validate_hop_bound(max_hops)?;
    if !manifest
        .members
        .iter()
        .any(|m| m.canonical_repo == source_repo)
    {
        return Err(DecapodError::NotFound(format!(
            "source_repo '{source_repo}' is not a member of federation group '{}'",
            manifest.group_id
        )));
    }
    let wm_map: BTreeMap<&str, &RepoWatermark> = discovery
        .watermarks
        .iter()
        .map(|w| (w.repo_id.as_str(), w))
        .collect();
    let mut adj: BTreeMap<&str, Vec<&CrossRepoEdge>> = BTreeMap::new();
    for edge in &manifest.edges {
        adj.entry(edge.from_repo.as_str()).or_default().push(edge);
    }
    for edges in adj.values_mut() {
        edges.sort_by(|a, b| a.edge_id.cmp(&b.edge_id));
    }

    let mut visited: BTreeSet<String> = BTreeSet::new();
    visited.insert(source_repo.to_string());
    let mut queue: VecDeque<(String, usize, Vec<String>)> = VecDeque::new();
    queue.push_back((source_repo.to_string(), 0, Vec::new()));

    let mut impacted = Vec::new();
    let mut truncated_beyond_hop_bound = false;
    let mut disclosures = discovery.disclosures.clone();

    while let Some((curr, depth, path)) = queue.pop_front() {
        let Some(outgoing) = adj.get(curr.as_str()) else {
            continue;
        };
        for edge in outgoing {
            if visited.contains(&edge.to_repo) {
                continue;
            }
            let next_depth = depth + 1;
            if next_depth > max_hops {
                truncated_beyond_hop_bound = true;
                continue;
            }
            visited.insert(edge.to_repo.clone());
            let mut next_path = path.clone();
            next_path.push(edge.edge_id.clone());
            let wm = wm_map.get(edge.to_repo.as_str()).copied().cloned();
            if wm
                .as_ref()
                .is_none_or(|w| !w.observation_status.is_fresh_observed())
            {
                disclosures.push(format!(
                    "impacted repo '{}' at hop {next_depth} is unobserved or stale",
                    edge.to_repo
                ));
            }
            impacted.push(BlastRadiusNode {
                repo_id: edge.to_repo.clone(),
                hop: next_depth,
                via_edge_ids: next_path.clone(),
                watermark: wm,
            });
            queue.push_back((edge.to_repo.clone(), next_depth, next_path));
        }
    }

    if truncated_beyond_hop_bound {
        disclosures.push(format!(
            "blast radius truncated at bounded hop ceiling ({max_hops}); deeper transitive dependents exist"
        ));
    }

    impacted.sort_by(|a, b| a.hop.cmp(&b.hop).then_with(|| a.repo_id.cmp(&b.repo_id)));

    Ok(GroupBlastRadiusProjection {
        schema: FEDERATION_GROUP_BLAST_RADIUS_SCHEMA.to_string(),
        group_id: manifest.group_id.clone(),
        source_repo: source_repo.to_string(),
        max_hops,
        truncated_beyond_hop_bound,
        read_only: true,
        authoritative: false,
        atomic_global_snapshot: false,
        source_watermark: wm_map.get(source_repo).copied().cloned(),
        impacted,
        disclosures,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineageNeighbor {
    pub repo_id: String,
    pub hop: usize,
    pub via_edge_ids: Vec<String>,
    pub watermark: Option<RepoWatermark>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrainMembershipRef {
    pub train_id: String,
    pub stage_index: u32,
    pub stage_name: String,
}

/// Bounded read-only `observe.group.lineage` projection (<= 4 hops upstream/downstream).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupLineageProjection {
    pub schema: String,
    pub group_id: String,
    pub target_repo: String,
    pub max_hops: usize,
    pub upstream_truncated: bool,
    pub downstream_truncated: bool,
    pub read_only: bool,
    pub authoritative: bool,
    pub atomic_global_snapshot: bool,
    pub target_watermark: Option<RepoWatermark>,
    pub upstream: Vec<LineageNeighbor>,
    pub downstream: Vec<LineageNeighbor>,
    pub release_train_positions: Vec<TrainMembershipRef>,
    pub disclosures: Vec<String>,
}

/// Evaluate bounded upstream/downstream lineage and release-train placement for `target_repo`.
pub fn observe_group_lineage(
    manifest: &FederationGroupManifest,
    discovery: &GroupDiscoveryReport,
    target_repo: &str,
    max_hops: usize,
) -> Result<GroupLineageProjection, DecapodError> {
    manifest.validate()?;
    validate_hop_bound(max_hops)?;
    if !manifest
        .members
        .iter()
        .any(|m| m.canonical_repo == target_repo)
    {
        return Err(DecapodError::NotFound(format!(
            "target_repo '{target_repo}' is not a member of federation group '{}'",
            manifest.group_id
        )));
    }
    let wm_map: BTreeMap<&str, &RepoWatermark> = discovery
        .watermarks
        .iter()
        .map(|w| (w.repo_id.as_str(), w))
        .collect();

    let mut forward: BTreeMap<&str, Vec<&CrossRepoEdge>> = BTreeMap::new();
    let mut reverse: BTreeMap<&str, Vec<&CrossRepoEdge>> = BTreeMap::new();
    for edge in &manifest.edges {
        forward
            .entry(edge.from_repo.as_str())
            .or_default()
            .push(edge);
        reverse.entry(edge.to_repo.as_str()).or_default().push(edge);
    }
    for v in forward.values_mut().chain(reverse.values_mut()) {
        v.sort_by(|a, b| a.edge_id.cmp(&b.edge_id));
    }

    let (upstream, upstream_truncated) =
        bfs_lineage(target_repo, max_hops, &reverse, &wm_map, true);
    let (downstream, downstream_truncated) =
        bfs_lineage(target_repo, max_hops, &forward, &wm_map, false);

    let mut release_train_positions = Vec::new();
    for train in &manifest.canonicalized().release_trains {
        for stage in &train.stages {
            if stage.repos.iter().any(|r| r == target_repo) {
                release_train_positions.push(TrainMembershipRef {
                    train_id: train.train_id.clone(),
                    stage_index: stage.stage_index,
                    stage_name: stage.name.clone(),
                });
            }
        }
    }

    let mut disclosures = discovery.disclosures.clone();
    if upstream_truncated {
        disclosures.push(format!(
            "upstream lineage truncated at bounded hop ceiling ({max_hops})"
        ));
    }
    if downstream_truncated {
        disclosures.push(format!(
            "downstream lineage truncated at bounded hop ceiling ({max_hops})"
        ));
    }

    Ok(GroupLineageProjection {
        schema: FEDERATION_GROUP_LINEAGE_SCHEMA.to_string(),
        group_id: manifest.group_id.clone(),
        target_repo: target_repo.to_string(),
        max_hops,
        upstream_truncated,
        downstream_truncated,
        read_only: true,
        authoritative: false,
        atomic_global_snapshot: false,
        target_watermark: wm_map.get(target_repo).copied().cloned(),
        upstream,
        downstream,
        release_train_positions,
        disclosures,
    })
}

fn bfs_lineage(
    start: &str,
    max_hops: usize,
    adj: &BTreeMap<&str, Vec<&CrossRepoEdge>>,
    wm_map: &BTreeMap<&str, &RepoWatermark>,
    is_upstream: bool,
) -> (Vec<LineageNeighbor>, bool) {
    let mut visited: BTreeSet<String> = BTreeSet::new();
    visited.insert(start.to_string());
    let mut queue: VecDeque<(String, usize, Vec<String>)> = VecDeque::new();
    queue.push_back((start.to_string(), 0, Vec::new()));
    let mut out = Vec::new();
    let mut truncated = false;

    while let Some((curr, depth, path)) = queue.pop_front() {
        let Some(edges) = adj.get(curr.as_str()) else {
            continue;
        };
        for edge in edges {
            let next_repo = if is_upstream {
                &edge.from_repo
            } else {
                &edge.to_repo
            };
            if visited.contains(next_repo) {
                continue;
            }
            let next_depth = depth + 1;
            if next_depth > max_hops {
                truncated = true;
                continue;
            }
            visited.insert(next_repo.clone());
            let mut next_path = path.clone();
            next_path.push(edge.edge_id.clone());
            out.push(LineageNeighbor {
                repo_id: next_repo.clone(),
                hop: next_depth,
                via_edge_ids: next_path.clone(),
                watermark: wm_map.get(next_repo.as_str()).copied().cloned(),
            });
            queue.push_back((next_repo.clone(), next_depth, next_path));
        }
    }
    out.sort_by(|a, b| a.hop.cmp(&b.hop).then_with(|| a.repo_id.cmp(&b.repo_id)));
    (out, truncated)
}

/// Allowed cross-repo provenance artifact kinds in canonical `xrepo:` references.
pub const VALID_XREPO_REF_KINDS: &[&str] = &[
    "receipt", "decision", "todo", "claim", "commit", "artifact", "release", "contract",
];

/// Parsed canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` provenance reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XRepoProvenanceRef {
    pub canonical_repo_id: String,
    pub kind: String,
    pub artifact_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl XRepoProvenanceRef {
    pub fn to_canonical_string(&self) -> String {
        match &self.sha256 {
            Some(digest) => format!(
                "xrepo:{}:{}:{}@{}",
                self.canonical_repo_id, self.kind, self.artifact_id, digest
            ),
            None => format!(
                "xrepo:{}:{}:{}",
                self.canonical_repo_id, self.kind, self.artifact_id
            ),
        }
    }
}

/// Strictly parse and validate `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]`.
pub fn parse_xrepo_ref(raw: &str) -> Result<XRepoProvenanceRef, DecapodError> {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix("xrepo:").ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "INVALID_XREPO_REF: '{trimmed}' must start with 'xrepo:'"
        ))
    })?;
    let (without_digest, sha256) = match body.split_once('@') {
        Some((lhs, rhs)) => {
            let hex_part = rhs.strip_prefix("sha256:").unwrap_or(rhs);
            validate_sha256_hex("xrepo.sha256", hex_part)?;
            (lhs, Some(hex_part.to_string()))
        }
        None => (body, None),
    };
    let mut parts = without_digest.splitn(3, ':');
    let repo_id = parts.next().unwrap_or("");
    let kind = parts.next().unwrap_or("");
    let artifact_id = parts.next().unwrap_or("");

    validate_canonical_repo_id(repo_id)?;
    if !VALID_XREPO_REF_KINDS.contains(&kind) {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_XREPO_REF_KIND: kind '{kind}' must be one of: {}",
            VALID_XREPO_REF_KINDS.join(", ")
        )));
    }
    if artifact_id.is_empty()
        || artifact_id.len() > 160
        || artifact_id.contains("..")
        || artifact_id.chars().any(|c| c.is_whitespace() || c == '@')
    {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_XREPO_REF_ID: invalid artifact id '{artifact_id}'"
        )));
    }

    Ok(XRepoProvenanceRef {
        canonical_repo_id: repo_id.to_string(),
        kind: kind.to_string(),
        artifact_id: artifact_id.to_string(),
        sha256,
    })
}

/// Cross-repository verified receipt reference used strictly as a downstream input precondition.
///
/// Hard non-spoofing invariant: `grants_downstream_readiness` MUST always be `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossRepoReceiptRef {
    #[serde(default = "default_receipt_ref_schema")]
    pub schema: String,
    pub provenance_ref: String,
    pub upstream_repo_id: String,
    pub upstream_commit_sha: String,
    #[serde(default)]
    pub upstream_hash_alg: GitHashAlg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_tag: Option<String>,
    pub receipt_sha256: String,
    pub downstream_repo_id: String,
    /// Hard non-spoofing invariant: MUST be `false`. Setting `true` fails closed immediately.
    #[serde(default)]
    pub grants_downstream_readiness: bool,
}

fn default_receipt_ref_schema() -> String {
    CROSS_REPO_RECEIPT_REF_SCHEMA.to_string()
}

/// Result of verifying a `CrossRepoReceiptRef`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossRepoReceiptVerification {
    pub verified_as_input_precondition: bool,
    pub parsed_ref: XRepoProvenanceRef,
    pub upstream_repo_id: String,
    pub upstream_commit_sha: String,
    pub upstream_hash_alg: GitHashAlg,
    pub downstream_repo_id: String,
    pub receipt_sha256: String,
    /// Always `false` — upstream receipts never authorize downstream readiness.
    pub grants_downstream_readiness: bool,
    /// Always `false` — upstream receipts never weaken downstream `decapod validate`.
    pub weakens_downstream_validate: bool,
    /// Always `false` — upstream receipts never widen or weaken `CompositionalAuthority`.
    pub weakens_compositional_authority: bool,
    pub payload_digest_checked: bool,
}

/// Verify a `CrossRepoReceiptRef` while enforcing hard non-spoofing boundaries.
pub fn verify_cross_repo_receipt_ref(
    receipt_ref: &CrossRepoReceiptRef,
    upstream_receipt_bytes: Option<&[u8]>,
) -> Result<CrossRepoReceiptVerification, DecapodError> {
    if receipt_ref.schema != CROSS_REPO_RECEIPT_REF_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "XREPO_RECEIPT_SCHEMA_MISMATCH: expected '{CROSS_REPO_RECEIPT_REF_SCHEMA}', got '{}'",
            receipt_ref.schema
        )));
    }
    if receipt_ref.grants_downstream_readiness {
        return Err(DecapodError::ValidationError(
            "XREPO_AUTHORITY_SPOOFING_REJECTED: CrossRepoReceiptRef MUST have grants_downstream_readiness=false; upstream receipts act strictly as input preconditions and never satisfy downstream decapod validate or CompositionalAuthority".to_string(),
        ));
    }
    validate_canonical_repo_id(&receipt_ref.upstream_repo_id)?;
    validate_canonical_repo_id(&receipt_ref.downstream_repo_id)?;
    if receipt_ref.upstream_repo_id == receipt_ref.downstream_repo_id {
        return Err(DecapodError::ValidationError(
            "XREPO_SELF_RECEIPT_REJECTED: upstream_repo_id and downstream_repo_id must be distinct repositories".to_string(),
        ));
    }
    receipt_ref
        .upstream_hash_alg
        .validate_sha(&receipt_ref.upstream_commit_sha)?;
    validate_sha256_hex("receipt_sha256", &receipt_ref.receipt_sha256)?;

    let parsed_ref = parse_xrepo_ref(&receipt_ref.provenance_ref)?;
    if parsed_ref.canonical_repo_id != receipt_ref.upstream_repo_id {
        return Err(DecapodError::ValidationError(format!(
            "XREPO_REPO_BINDING_MISMATCH: provenance_ref targets '{}' but upstream_repo_id is '{}'",
            parsed_ref.canonical_repo_id, receipt_ref.upstream_repo_id
        )));
    }
    if let Some(ref_digest) = &parsed_ref.sha256
        && ref_digest != &receipt_ref.receipt_sha256
    {
        return Err(DecapodError::ValidationError(format!(
            "XREPO_DIGEST_BINDING_MISMATCH: provenance_ref digest '{ref_digest}' does not match receipt_sha256 '{}'",
            receipt_ref.receipt_sha256
        )));
    }

    let payload_digest_checked = if let Some(bytes) = upstream_receipt_bytes {
        let computed = sha256_hex(bytes);
        if computed != receipt_ref.receipt_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "XREPO_PAYLOAD_DIGEST_MISMATCH: upstream receipt bytes hash to '{computed}', expected '{}'",
                receipt_ref.receipt_sha256
            )));
        }
        true
    } else {
        false
    };

    Ok(CrossRepoReceiptVerification {
        verified_as_input_precondition: true,
        parsed_ref,
        upstream_repo_id: receipt_ref.upstream_repo_id.clone(),
        upstream_commit_sha: receipt_ref.upstream_commit_sha.clone(),
        upstream_hash_alg: receipt_ref.upstream_hash_alg,
        downstream_repo_id: receipt_ref.downstream_repo_id.clone(),
        receipt_sha256: receipt_ref.receipt_sha256.clone(),
        grants_downstream_readiness: false,
        weakens_downstream_validate: false,
        weakens_compositional_authority: false,
        payload_digest_checked,
    })
}

// --- CLI Surface (`decapod group ...`) ---

#[derive(Args, Debug)]
pub struct GroupCli {
    #[clap(subcommand)]
    pub command: GroupCommand,
}

#[derive(Subcommand, Debug)]
pub enum GroupCommand {
    /// Scan immediate local sibling checkouts (read-only) and emit a decapod.federation.group.v1 manifest.
    Init {
        #[clap(long = "group-id")]
        group_id: String,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long)]
        output: Option<PathBuf>,
        #[clap(long, default_value = "toml", value_parser = ["toml", "json"])]
        format: String,
    },
    /// Local-first, zero-egress read-only discovery capturing independent per-repo watermarks.
    Discover {
        #[clap(long)]
        manifest: Option<PathBuf>,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long = "max-age-secs")]
        max_age_secs: Option<u64>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Show group discovery status and manifest digest (read-only).
    Status {
        #[clap(long)]
        manifest: Option<PathBuf>,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Bounded read-only cross-repo convergence & release-train stage evaluation.
    Convergence {
        #[clap(long)]
        manifest: Option<PathBuf>,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Bounded read-only cross-repo transitive blast radius (<= 4 hops).
    BlastRadius {
        #[clap(long)]
        repo: String,
        #[clap(long = "max-hops", default_value_t = MAX_FEDERATION_HOPS)]
        max_hops: usize,
        #[clap(long)]
        manifest: Option<PathBuf>,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Bounded read-only upstream/downstream dependency lineage (<= 4 hops).
    Lineage {
        #[clap(long)]
        repo: String,
        #[clap(long = "max-hops", default_value_t = MAX_FEDERATION_HOPS)]
        max_hops: usize,
        #[clap(long)]
        manifest: Option<PathBuf>,
        #[clap(long = "workspace-root")]
        workspace_root: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Verify a CrossRepoReceiptRef JSON file enforcing non-spoofing invariants.
    VerifyReceipt {
        #[clap(long)]
        receipt: PathBuf,
        #[clap(long = "upstream-payload")]
        upstream_payload: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

pub fn run_group_cli(cli: GroupCli, cwd: &Path) -> Result<(), DecapodError> {
    let now_unix = now_unix_secs();
    match cli.command {
        GroupCommand::Init {
            group_id,
            workspace_root,
            output,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest = init_group_manifest_from_local_dirs(root, &group_id)?;
            let rendered = if format == "json" {
                serde_json::to_string_pretty(&manifest).map_err(|e| {
                    DecapodError::ValidationError(format!("JSON serialization failed: {e}"))
                })?
            } else {
                toml::to_string_pretty(&manifest).map_err(|e| {
                    DecapodError::ValidationError(format!("TOML serialization failed: {e}"))
                })?
            };
            if let Some(out_path) = output {
                fs::write(&out_path, &rendered).map_err(DecapodError::IoError)?;
            }
            println!("{rendered}");
            Ok(())
        }
        GroupCommand::Discover {
            manifest,
            workspace_root,
            max_age_secs,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest_path =
                FederationGroupManifest::resolve_manifest_path(root, manifest.as_deref())?;
            let parsed = FederationGroupManifest::load_from_path(&manifest_path)?;
            let report = discover_group_local(root, &parsed, max_age_secs, now_unix)?;
            print_group_output(&report, &format)
        }
        GroupCommand::Status {
            manifest,
            workspace_root,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest_path =
                FederationGroupManifest::resolve_manifest_path(root, manifest.as_deref())?;
            let parsed = FederationGroupManifest::load_from_path(&manifest_path)?;
            let report = discover_group_local(root, &parsed, None, now_unix)?;
            print_group_output(&report, &format)
        }
        GroupCommand::Convergence {
            manifest,
            workspace_root,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest_path =
                FederationGroupManifest::resolve_manifest_path(root, manifest.as_deref())?;
            let parsed = FederationGroupManifest::load_from_path(&manifest_path)?;
            let discovery = discover_group_local(root, &parsed, None, now_unix)?;
            let projection = observe_group_convergence(&parsed, &discovery, &BTreeMap::new())?;
            print_group_output(&projection, &format)
        }
        GroupCommand::BlastRadius {
            repo,
            max_hops,
            manifest,
            workspace_root,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest_path =
                FederationGroupManifest::resolve_manifest_path(root, manifest.as_deref())?;
            let parsed = FederationGroupManifest::load_from_path(&manifest_path)?;
            let discovery = discover_group_local(root, &parsed, None, now_unix)?;
            let projection = observe_group_blast_radius(&parsed, &discovery, &repo, max_hops)?;
            print_group_output(&projection, &format)
        }
        GroupCommand::Lineage {
            repo,
            max_hops,
            manifest,
            workspace_root,
            format,
        } => {
            let root = workspace_root.as_deref().unwrap_or(cwd);
            let manifest_path =
                FederationGroupManifest::resolve_manifest_path(root, manifest.as_deref())?;
            let parsed = FederationGroupManifest::load_from_path(&manifest_path)?;
            let discovery = discover_group_local(root, &parsed, None, now_unix)?;
            let projection = observe_group_lineage(&parsed, &discovery, &repo, max_hops)?;
            print_group_output(&projection, &format)
        }
        GroupCommand::VerifyReceipt {
            receipt,
            upstream_payload,
            format,
        } => {
            let raw = fs::read_to_string(&receipt).map_err(DecapodError::IoError)?;
            let parsed: CrossRepoReceiptRef = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!("invalid CrossRepoReceiptRef JSON: {e}"))
            })?;
            let payload_bytes = match upstream_payload {
                Some(path) => Some(fs::read(path).map_err(DecapodError::IoError)?),
                None => None,
            };
            let verified = verify_cross_repo_receipt_ref(&parsed, payload_bytes.as_deref())?;
            print_group_output(&verified, &format)
        }
    }
}

fn print_group_output<T: Serialize>(value: &T, _format: &str) -> Result<(), DecapodError> {
    let rendered = serde_json::to_string_pretty(value)
        .map_err(|e| DecapodError::ValidationError(format!("serialization failed: {e}")))?;
    println!("{rendered}");
    Ok(())
}

// --- Internal Helpers ---

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn validate_hop_bound(max_hops: usize) -> Result<(), DecapodError> {
    if max_hops == 0 || max_hops > MAX_FEDERATION_HOPS {
        return Err(DecapodError::ValidationError(format!(
            "FEDERATION_HOP_LIMIT_EXCEEDED: max_hops must be within 1..={MAX_FEDERATION_HOPS}, got {max_hops}"
        )));
    }
    Ok(())
}

fn validate_identifier(field: &str, value: &str) -> Result<(), DecapodError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_IDENTIFIER: {field}='{trimmed}' must be 1..=128 ASCII [a-zA-Z0-9._-]"
        )));
    }
    Ok(())
}

pub fn validate_canonical_repo_id(repo_id: &str) -> Result<(), DecapodError> {
    let trimmed = repo_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
    {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_CANONICAL_REPO_ID: '{trimmed}' must be a safe canonical repo identifier"
        )));
    }
    Ok(())
}

fn validate_safe_relative_path(raw: &str) -> Result<(), DecapodError> {
    let path = Path::new(raw);
    if raw.trim().is_empty() || path.is_absolute() {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_LOCAL_PATH: '{raw}' must be a non-empty relative path"
        )));
    }
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(DecapodError::ValidationError(format!(
                "INVALID_LOCAL_PATH: '{raw}' must not traverse parent directories"
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_sha256_hex(field: &str, value: &str) -> Result<(), DecapodError> {
    let trimmed = value.trim();
    if trimmed.len() != 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || trimmed.bytes().all(|b| b == b'0')
    {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_SHA256: {field} must be 64 nonzero lowercase hex chars, got '{trimmed}'"
        )));
    }
    Ok(())
}

fn decode_hex_fixed<const N: usize>(raw: &str, field: &str) -> Result<[u8; N], DecapodError> {
    let trimmed = raw.trim();
    if trimmed.len() != N * 2 {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_HEX: {field} must be {} hex chars, got {}",
            N * 2,
            trimmed.len()
        )));
    }
    let mut out = [0u8; N];
    for (idx, chunk) in trimmed.as_bytes().chunks_exact(2).enumerate() {
        let hi = hex_nibble(chunk[0]).ok_or_else(|| {
            DecapodError::ValidationError(format!("INVALID_HEX: invalid byte in {field}"))
        })?;
        let lo = hex_nibble(chunk[1]).ok_or_else(|| {
            DecapodError::ValidationError(format!("INVALID_HEX: invalid byte in {field}"))
        })?;
        out[idx] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn default_local_dir_for_repo(canonical_repo: &str) -> String {
    canonical_repo
        .rsplit('/')
        .next()
        .unwrap_or(canonical_repo)
        .to_string()
}

fn git_read_only_stdout(repo_dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo_dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn git_read_only_status_dirty(repo_dir: &Path) -> Option<bool> {
    let output = Command::new("git")
        .current_dir(repo_dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain",
            "--untracked-files=normal",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(!output.stdout.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn sample_manifest_toml() -> &'static str {
        r#"
schema = "decapod.federation.group.v1"
group_id = "platform-stack"
description = "Core library, storage crate, and service federation"
atomic_global_snapshot = false

[[members]]
canonical_repo = "acme/core-lib"
role = "core_library"
default_branch = "main"
local_path = "core-lib"

[[members]]
canonical_repo = "acme/storage"
role = "storage_crate"
default_branch = "main"
local_path = "storage"

[[members]]
canonical_repo = "acme/api-service"
role = "service"
default_branch = "main"
local_path = "api-service"

[[edges]]
edge_id = "e-core-storage"
kind = "contract"
from_repo = "acme/core-lib"
to_repo = "acme/storage"
contract_ref = "schema:wire.v1"
pinned_version_or_digest = "v1.2.0"

[[edges]]
edge_id = "e-storage-api"
kind = "artifact"
from_repo = "acme/storage"
to_repo = "acme/api-service"
contract_ref = "crate:acme-storage"
pinned_version_or_digest = "v2.0.0"

[[release_trains]]
train_id = "weekly-train"

[[release_trains.stages]]
stage_index = 1
name = "foundation"
repos = ["acme/core-lib"]

[[release_trains.stages]]
stage_index = 2
name = "runtime"
repos = ["acme/storage", "acme/api-service"]
"#
    }

    #[test]
    fn parses_toml_and_json_deterministically_with_identical_digest() {
        let from_toml = FederationGroupManifest::parse_str(sample_manifest_toml()).expect("toml");
        let as_json = serde_json::to_string_pretty(&from_toml).expect("json serialize");
        let from_json = FederationGroupManifest::parse_str(&as_json).expect("json parse");
        assert_eq!(
            from_toml.canonical_sha256().expect("hash1"),
            from_json.canonical_sha256().expect("hash2")
        );
        assert!(!from_toml.atomic_global_snapshot);
    }

    #[test]
    fn rejects_atomic_global_snapshot_true() {
        let bad = sample_manifest_toml().replace(
            "atomic_global_snapshot = false",
            "atomic_global_snapshot = true",
        );
        let err = FederationGroupManifest::parse_str(&bad).unwrap_err();
        assert!(err.to_string().contains("ATOMIC_GLOBAL_SNAPSHOT_FORBIDDEN"));
    }

    #[test]
    fn rejects_grants_downstream_readiness_spoofing() {
        let receipt = CrossRepoReceiptRef {
            schema: CROSS_REPO_RECEIPT_REF_SCHEMA.to_string(),
            provenance_ref: "xrepo:acme/core-lib:receipt:rcpt-01@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            upstream_repo_id: "acme/core-lib".to_string(),
            upstream_commit_sha: "1111111111111111111111111111111111111111".to_string(),
            upstream_hash_alg: GitHashAlg::Sha1,
            upstream_branch: Some("main".to_string()),
            upstream_tag: None,
            receipt_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            downstream_repo_id: "acme/api-service".to_string(),
            grants_downstream_readiness: true,
        };
        let err = verify_cross_repo_receipt_ref(&receipt, None).unwrap_err();
        assert!(
            err.to_string()
                .contains("XREPO_AUTHORITY_SPOOFING_REJECTED")
        );
    }

    #[test]
    fn verifies_signed_group_bundle_offline() {
        let manifest =
            FederationGroupManifest::parse_str(sample_manifest_toml()).expect("manifest");
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("pkcs8");
        let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("kp");
        let pub_hex: String = keypair
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let (payload, digest) = SignedFederationGroupBundle::canonical_signing_payload(
            &manifest,
            1_700_000_000,
            "key-1",
        )
        .expect("payload");
        let sig = keypair.sign(&payload);
        let sig_hex: String = sig.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let bundle = SignedFederationGroupBundle {
            schema: FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA.to_string(),
            manifest,
            issued_at_unix: 1_700_000_000,
            signer_key_id: "key-1".to_string(),
            bundle_sha256: digest.clone(),
            signature_hex: sig_hex,
        };
        let verified = bundle
            .verify_offline(&pub_hex, Some(&digest))
            .expect("verify");
        assert!(verified.verified);
    }

    #[test]
    fn parses_xrepo_provenance_refs_strictly() {
        let parsed = parse_xrepo_ref(
            "xrepo:DecapodLabs/decapod:decision:dec_01@bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        )
        .expect("valid xrepo");
        assert_eq!(parsed.canonical_repo_id, "DecapodLabs/decapod");
        assert_eq!(parsed.kind, "decision");
        assert_eq!(parsed.artifact_id, "dec_01");
        assert!(parse_xrepo_ref("xrepo:../escape:decision:d1").is_err());
        assert!(parse_xrepo_ref("xrepo:org/repo:bogus_kind:d1").is_err());
    }
}
