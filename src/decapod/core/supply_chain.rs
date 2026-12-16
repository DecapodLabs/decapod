//! Repo-local SBOM, SLSA/in-toto/Sigstore provenance, runtime-digest binding,
//! and `[supply_chain]` validation policy gates (`DecapodLabs/decapod#2451`).
//!
//! Hard invariants:
//! - **Non-collapsing 7-state provenance taxonomy**:
//!   `unverified_source_only | lockfile_sbom_only | build_witnessed | slsa_cosign_verified | runtime_digest_matched | runtime_drift_detected | runtime_unobserved`.
//!   Missing, stale, or unverified provenance NEVER upgrades to verified.
//! - **Zero-egress static inventory**: SBOM generation reads only local repository
//!   lockfiles and manifests (`Cargo.lock`, `go.sum`, `package-lock.json`,
//!   `Dockerfile`, `.decapod/managed/Dockerfile.decapod`) without contacting
//!   external registries or mutating repository state.
//! - **Bounded observation units**: `observe.supply_chain` produces bounded
//!   `ObservationUnitRequest` payloads (`<= 256 KiB`) anchored to exact
//!   `(repo_id, commit_sha, hash_alg, tree_sha, branch, tag)`.

use crate::core::error::DecapodError;
use crate::core::federation_group::{GitHashAlg, validate_canonical_repo_id, validate_sha256_hex};
use clap::{Args, Subcommand};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub const SUPPLY_CHAIN_SBOM_SCHEMA: &str = "supply_chain.sbom.v1";
pub const SUPPLY_CHAIN_PROVENANCE_SCHEMA: &str = "supply_chain.provenance.v1";
pub const SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA: &str = "supply_chain.runtime_digest.v1";
pub const SUPPLY_CHAIN_RUNTIME_BINDING_ALIAS_SCHEMA: &str = "supply_chain.runtime_binding.v1";
pub const SUPPLY_CHAIN_OBSERVATION_UNIT_SCHEMA: &str = "decapod.observation-unit.supply-chain.v1";

pub const MAX_OBSERVATION_UNIT_BYTES: usize = 262_144;
pub const MAX_LOCKFILE_READ_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SBOM_COMPONENTS: usize = 4096;

/// Non-collapsing 7-state supply-chain provenance taxonomy.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SupplyChainProvenanceState {
    #[default]
    UnverifiedSourceOnly,
    LockfileSbomOnly,
    BuildWitnessed,
    SlsaCosignVerified,
    RuntimeDigestMatched,
    RuntimeDriftDetected,
    RuntimeUnobserved,
}

impl SupplyChainProvenanceState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnverifiedSourceOnly => "unverified_source_only",
            Self::LockfileSbomOnly => "lockfile_sbom_only",
            Self::BuildWitnessed => "build_witnessed",
            Self::SlsaCosignVerified => "slsa_cosign_verified",
            Self::RuntimeDigestMatched => "runtime_digest_matched",
            Self::RuntimeDriftDetected => "runtime_drift_detected",
            Self::RuntimeUnobserved => "runtime_unobserved",
        }
    }

    /// Monotonic trust tier for positive progression.
    /// `RuntimeDriftDetected` and `RuntimeUnobserved` return `None` because drift
    /// or absent runtime observation NEVER satisfies a positive runtime or higher tier.
    pub const fn positive_tier_rank(self) -> Option<u8> {
        match self {
            Self::UnverifiedSourceOnly => Some(0),
            Self::LockfileSbomOnly => Some(1),
            Self::BuildWitnessed => Some(2),
            Self::SlsaCosignVerified => Some(3),
            Self::RuntimeDigestMatched => Some(4),
            Self::RuntimeDriftDetected | Self::RuntimeUnobserved => None,
        }
    }

    /// Returns `true` iff `self` satisfies `required` without collapsing negative/unobserved states.
    pub fn satisfies_required_tier(self, required: Self) -> bool {
        if matches!(self, Self::RuntimeDriftDetected) {
            return false;
        }
        if matches!(self, Self::RuntimeUnobserved) {
            return matches!(required, Self::RuntimeUnobserved);
        }
        match (self.positive_tier_rank(), required.positive_tier_rank()) {
            (Some(actual), Some(req)) => actual >= req,
            _ => false,
        }
    }
}

/// Ordered vulnerability severity for `[supply_chain]` policy gates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CveSeverity {
    None,
    Low,
    Medium,
    High,
    Critical,
}

impl CveSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Exact repository commit/tree/ref anchor for all `supply_chain.*.v1` artifacts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainRepoAnchor {
    pub repo_id: String,
    pub commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub tree_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

impl SupplyChainRepoAnchor {
    pub fn validate(&self) -> Result<(), DecapodError> {
        validate_canonical_repo_id(&self.repo_id)?;
        self.hash_alg.validate_sha(&self.commit_sha)?;
        self.hash_alg.validate_sha(&self.tree_sha)?;
        Ok(())
    }

    /// Resolve the current read-only Git anchor for a local repository checkout.
    pub fn discover_local(
        repo_root: &Path,
        explicit_repo_id: Option<&str>,
    ) -> Result<Self, DecapodError> {
        let commit_sha =
            git_read_only(repo_root, &["rev-parse", "--verify", "HEAD"]).ok_or_else(|| {
                DecapodError::ValidationError(format!(
                    "SUPPLY_CHAIN_GIT_UNAVAILABLE: could not read HEAD commit in {}",
                    repo_root.display()
                ))
            })?;
        let hash_alg = GitHashAlg::detect_from_sha(&commit_sha).unwrap_or(GitHashAlg::Sha1);
        let tree_sha = git_read_only(repo_root, &["rev-parse", "--verify", "HEAD^{tree}"])
            .ok_or_else(|| {
                DecapodError::ValidationError(format!(
                    "SUPPLY_CHAIN_GIT_UNAVAILABLE: could not read HEAD^{{tree}} in {}",
                    repo_root.display()
                ))
            })?;
        let branch = git_read_only(repo_root, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
        let tag = git_read_only(repo_root, &["describe", "--tags", "--exact-match", "HEAD"]);
        let repo_id = explicit_repo_id
            .map(ToString::to_string)
            .or_else(|| {
                git_read_only(repo_root, &["remote", "get-url", "origin"])
                    .and_then(|u| crate::core::repo_identity::parse_github_repository(&u))
            })
            .unwrap_or_else(|| {
                let name = repo_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("repo");
                format!("local/{name}")
            });
        let anchor = Self {
            repo_id,
            commit_sha,
            hash_alg,
            tree_sha,
            branch,
            tag,
        };
        anchor.validate()?;
        Ok(anchor)
    }
}

/// Deterministic dependency component entry inside `supply_chain.sbom.v1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SbomComponent {
    pub purl: String,
    pub ecosystem: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub source_file: String,
    pub pinned: bool,
}

/// Vulnerability / VEX advisory record attached to an SBOM.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VexStatement {
    pub cve_id: String,
    pub purl: String,
    pub severity: CveSeverity,
    /// `affected`, `not_affected`, `fixed`, or `under_investigation`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justification: Option<String>,
    /// Only signed VEX `not_affected` / `fixed` statements can waive a CVE severity policy gate.
    #[serde(default)]
    pub signed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_sha256: Option<String>,
}

/// Canonical `supply_chain.sbom.v1` local-first SBOM inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainSbomV1 {
    pub schema: String,
    pub anchor: SupplyChainRepoAnchor,
    pub format_standards: Vec<String>,
    pub zero_egress_static_scan: bool,
    pub scanned_files: Vec<String>,
    pub components: Vec<SbomComponent>,
    #[serde(default)]
    pub unpinned_base_images: Vec<String>,
    #[serde(default)]
    pub vex_statements: Vec<VexStatement>,
    pub provenance_state: SupplyChainProvenanceState,
    pub generated_at_unix: u64,
    pub sbom_sha256: String,
}

impl SupplyChainSbomV1 {
    pub fn compute_digest(&self) -> Result<String, DecapodError> {
        let mut sorted_components = self.components.clone();
        sorted_components.sort();
        sorted_components.dedup();
        let mut sorted_files = self.scanned_files.clone();
        sorted_files.sort();
        sorted_files.dedup();
        let mut sorted_unpinned = self.unpinned_base_images.clone();
        sorted_unpinned.sort();
        sorted_unpinned.dedup();
        let mut sorted_vex = self.vex_statements.clone();
        sorted_vex.sort();
        sorted_vex.dedup();
        let canonical = serde_json::json!({
            "schema": self.schema,
            "anchor": self.anchor,
            "format_standards": self.format_standards,
            "scanned_files": sorted_files,
            "components": sorted_components,
            "unpinned_base_images": sorted_unpinned,
            "vex_statements": sorted_vex,
            "provenance_state": self.provenance_state,
        });
        let bytes = serde_json::to_vec(&canonical).map_err(|e| {
            DecapodError::ValidationError(format!("SBOM canonicalization failed: {e}"))
        })?;
        Ok(sha256_hex(&bytes))
    }
}

/// Generate a deterministic, zero-egress `supply_chain.sbom.v1` from static repo lockfiles and Dockerfiles.
pub fn generate_local_sbom(
    repo_root: &Path,
    anchor: SupplyChainRepoAnchor,
    vex_statements: Vec<VexStatement>,
    now_unix: u64,
) -> Result<SupplyChainSbomV1, DecapodError> {
    anchor.validate()?;
    let mut components = Vec::new();
    let mut scanned_files = Vec::new();
    let mut unpinned_base_images = Vec::new();

    // 1. Cargo.lock
    let cargo_lock = repo_root.join("Cargo.lock");
    if cargo_lock.is_file() {
        let content = read_bounded_text(&cargo_lock)?;
        scanned_files.push("Cargo.lock".to_string());
        components.extend(parse_cargo_lock(&content));
    }

    // 2. go.sum
    let go_sum = repo_root.join("go.sum");
    if go_sum.is_file() {
        let content = read_bounded_text(&go_sum)?;
        scanned_files.push("go.sum".to_string());
        components.extend(parse_go_sum(&content));
    }

    // 3. package-lock.json
    let pkg_lock = repo_root.join("package-lock.json");
    if pkg_lock.is_file() {
        let content = read_bounded_text(&pkg_lock)?;
        scanned_files.push("package-lock.json".to_string());
        components.extend(parse_package_lock_json(&content)?);
    }

    // 4. Dockerfiles (root + Decapod-managed pin)
    for rel in ["Dockerfile", ".decapod/managed/Dockerfile.decapod"] {
        let path = repo_root.join(rel);
        if path.is_file() {
            let content = read_bounded_text(&path)?;
            scanned_files.push(rel.to_string());
            let (imgs, unpinned) = parse_dockerfile_pins(&content, rel);
            components.extend(imgs);
            unpinned_base_images.extend(unpinned);
        }
    }

    scanned_files.sort();
    scanned_files.dedup();
    components.sort();
    components.dedup();
    if components.len() > MAX_SBOM_COMPONENTS {
        components.truncate(MAX_SBOM_COMPONENTS);
    }
    unpinned_base_images.sort();
    unpinned_base_images.dedup();

    let mut sorted_vex = vex_statements;
    sorted_vex.sort();
    sorted_vex.dedup();

    let provenance_state = if components.is_empty() {
        SupplyChainProvenanceState::UnverifiedSourceOnly
    } else {
        SupplyChainProvenanceState::LockfileSbomOnly
    };

    let mut sbom = SupplyChainSbomV1 {
        schema: SUPPLY_CHAIN_SBOM_SCHEMA.to_string(),
        anchor,
        format_standards: vec![
            "PURL".to_string(),
            "SPDX-2.3-compatible".to_string(),
            "CycloneDX-1.5-compatible".to_string(),
            "OpenVEX-v0.2-compatible".to_string(),
        ],
        zero_egress_static_scan: true,
        scanned_files,
        components,
        unpinned_base_images,
        vex_statements: sorted_vex,
        provenance_state,
        generated_at_unix: now_unix,
        sbom_sha256: String::new(),
    };
    sbom.sbom_sha256 = sbom.compute_digest()?;
    Ok(sbom)
}

/// Optional Sigstore / Cosign / Rekor & offline Ed25519 envelope verification metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SigstoreVerificationMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekor_log_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekor_log_index: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrated_time_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ed25519_public_key_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ed25519_signature_hex: Option<String>,
}

/// Reference linking build provenance to a Decapod `KernelExecutionWitness`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelWitnessBinding {
    pub witness_id: String,
    pub witness_sha256: String,
    pub confinement_mode: String,
}

/// Canonical `supply_chain.provenance.v1` SLSA/in-toto/Sigstore + witness envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainProvenanceV1 {
    pub schema: String,
    pub anchor: SupplyChainRepoAnchor,
    pub subject_name: String,
    /// Must be `sha256:<64-hex>`.
    pub subject_digest: String,
    pub in_toto_predicate_type: String,
    pub slsa_build_level: u8,
    pub builder_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sbom_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_execution_witness: Option<KernelWitnessBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sigstore: Option<SigstoreVerificationMetadata>,
    pub issued_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<u64>,
}

impl SupplyChainProvenanceV1 {
    /// Deterministic canonical signing payload bound to subject digest, repo anchor, SLSA metadata, and witness.
    pub fn canonical_signing_bytes(&self) -> Result<Vec<u8>, DecapodError> {
        let payload = serde_json::json!({
            "schema": self.schema,
            "anchor": self.anchor,
            "subject_name": self.subject_name,
            "subject_digest": self.subject_digest,
            "in_toto_predicate_type": self.in_toto_predicate_type,
            "slsa_build_level": self.slsa_build_level,
            "builder_id": self.builder_id,
            "sbom_sha256": self.sbom_sha256,
            "kernel_execution_witness": self.kernel_execution_witness,
            "issued_at_unix": self.issued_at_unix,
            "expires_at_unix": self.expires_at_unix,
        });
        serde_json::to_vec(&payload).map_err(|e| {
            DecapodError::ValidationError(format!("provenance canonicalization failed: {e}"))
        })
    }
}

/// Honest verification outcome for `supply_chain.provenance.v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceVerificationReport {
    pub verified: bool,
    pub provenance_state: SupplyChainProvenanceState,
    pub subject_digest: String,
    pub commit_sha: String,
    pub cryptographic_signature_verified: bool,
    pub kernel_witness_present: bool,
    pub findings: Vec<String>,
}

/// Deterministically verify a `supply_chain.provenance.v1` envelope against an expected repo anchor
/// and optional trusted Ed25519 public key.
///
/// Hard invariant: missing, expired, mismatched, or unsigned provenance NEVER reports
/// `SlsaCosignVerified` or `verified: true`.
pub fn verify_provenance(
    provenance: &SupplyChainProvenanceV1,
    expected_anchor: &SupplyChainRepoAnchor,
    trusted_public_key_hex: Option<&str>,
    now_unix: u64,
) -> Result<ProvenanceVerificationReport, DecapodError> {
    expected_anchor.validate()?;
    let mut findings = Vec::new();

    if provenance.schema != SUPPLY_CHAIN_PROVENANCE_SCHEMA {
        findings.push(format!(
            "PROVENANCE_SCHEMA_MISMATCH: expected '{SUPPLY_CHAIN_PROVENANCE_SCHEMA}', got '{}'",
            provenance.schema
        ));
    }
    if let Err(err) = provenance.anchor.validate() {
        findings.push(format!("PROVENANCE_ANCHOR_INVALID: {err}"));
    }
    if provenance.anchor.repo_id != expected_anchor.repo_id
        || provenance.anchor.commit_sha != expected_anchor.commit_sha
        || provenance.anchor.tree_sha != expected_anchor.tree_sha
    {
        findings.push(format!(
            "PROVENANCE_ANCHOR_DRIFT: envelope anchored to ({}, {}, {}) but expected ({}, {}, {})",
            provenance.anchor.repo_id,
            provenance.anchor.commit_sha,
            provenance.anchor.tree_sha,
            expected_anchor.repo_id,
            expected_anchor.commit_sha,
            expected_anchor.tree_sha
        ));
    }
    if let Err(err) = validate_prefixed_sha256("subject_digest", &provenance.subject_digest) {
        findings.push(err.to_string());
    }
    if provenance.in_toto_predicate_type.trim().is_empty() {
        findings
            .push("PROVENANCE_MISSING_PREDICATE_TYPE: in_toto_predicate_type is empty".to_string());
    }
    if provenance.builder_id.trim().is_empty() {
        findings.push("PROVENANCE_MISSING_BUILDER_ID: builder_id is empty".to_string());
    }
    if let Some(exp) = provenance.expires_at_unix
        && now_unix >= exp
    {
        findings.push(format!(
            "PROVENANCE_EXPIRED: provenance expired at {exp} (now={now_unix})"
        ));
    }

    let kernel_witness_present = match &provenance.kernel_execution_witness {
        Some(w) => {
            if w.witness_id.trim().is_empty() {
                findings.push("KERNEL_WITNESS_INVALID: witness_id is empty".to_string());
                false
            } else if let Err(err) = validate_sha256_hex("witness_sha256", &w.witness_sha256) {
                findings.push(format!("KERNEL_WITNESS_INVALID: {err}"));
                false
            } else {
                true
            }
        }
        None => false,
    };

    let mut crypto_sig_verified = false;
    if let Some(sigstore) = &provenance.sigstore {
        let candidate_pub = trusted_public_key_hex.or(sigstore.ed25519_public_key_hex.as_deref());
        match (candidate_pub, sigstore.ed25519_signature_hex.as_deref()) {
            (Some(pub_hex), Some(sig_hex)) => {
                if let (Some(trusted), Some(embedded)) = (
                    trusted_public_key_hex,
                    sigstore.ed25519_public_key_hex.as_deref(),
                ) && trusted != embedded
                {
                    findings.push(
                        "PROVENANCE_KEY_PIN_MISMATCH: envelope public key does not match trusted key"
                            .to_string(),
                    );
                } else {
                    match (
                        decode_hex_32(pub_hex),
                        decode_hex_64(sig_hex),
                        provenance.canonical_signing_bytes(),
                    ) {
                        (Ok(pk), Ok(sig), Ok(payload)) => {
                            let verifier = UnparsedPublicKey::new(&ED25519, &pk);
                            if verifier.verify(&payload, &sig).is_ok() {
                                crypto_sig_verified = true;
                            } else {
                                findings.push(
                                    "PROVENANCE_SIGNATURE_INVALID: Ed25519 signature verification failed"
                                        .to_string(),
                                );
                            }
                        }
                        _ => {
                            findings.push(
                                "PROVENANCE_SIGNATURE_MALFORMED: invalid hex key or signature"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            _ => {
                findings.push(
                    "PROVENANCE_SIGNATURE_MISSING: sigstore metadata present without verifiable cryptographic signature"
                        .to_string(),
                );
            }
        }
    } else {
        findings.push(
            "PROVENANCE_UNVERIFIED: no Sigstore/Cosign cryptographic signature bundle attached"
                .to_string(),
        );
    }

    let has_structural_or_anchor_error = findings.iter().any(|f| {
        f.starts_with("PROVENANCE_SCHEMA_MISMATCH")
            || f.starts_with("PROVENANCE_ANCHOR_")
            || f.starts_with("INVALID_DIGEST")
            || f.starts_with("PROVENANCE_EXPIRED")
            || f.starts_with("PROVENANCE_SIGNATURE_INVALID")
            || f.starts_with("PROVENANCE_KEY_PIN_MISMATCH")
            || f.starts_with("PROVENANCE_MISSING_")
    });

    let provenance_state = if !has_structural_or_anchor_error && crypto_sig_verified {
        SupplyChainProvenanceState::SlsaCosignVerified
    } else if !has_structural_or_anchor_error && kernel_witness_present {
        SupplyChainProvenanceState::BuildWitnessed
    } else if provenance.sbom_sha256.is_some() && !has_structural_or_anchor_error {
        SupplyChainProvenanceState::LockfileSbomOnly
    } else {
        SupplyChainProvenanceState::UnverifiedSourceOnly
    };

    let verified = matches!(
        provenance_state,
        SupplyChainProvenanceState::SlsaCosignVerified
    ) && findings.is_empty();

    Ok(ProvenanceVerificationReport {
        verified,
        provenance_state,
        subject_digest: provenance.subject_digest.clone(),
        commit_sha: provenance.anchor.commit_sha.clone(),
        cryptographic_signature_verified: crypto_sig_verified,
        kernel_witness_present,
        findings,
    })
}

/// Canonical `supply_chain.runtime_digest.v1` (compatible with `supply_chain.runtime_binding.v1`)
/// matching expected accepted release artifact digest against observed runtime workload digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainRuntimeDigestV1 {
    pub schema: String,
    pub anchor: SupplyChainRepoAnchor,
    pub workload_id: String,
    pub environment: String,
    /// Expected immutable artifact digest (`sha256:<64-hex>`).
    pub expected_release_digest: String,
    /// Observed running workload digest (`sha256:<64-hex>`), or `None` if unobserved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_runtime_digest: Option<String>,
    /// Verified upstream provenance tier before runtime comparison.
    pub upstream_provenance_state: SupplyChainProvenanceState,
    pub observed_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeDigestVerificationReport {
    pub schema: String,
    pub workload_id: String,
    pub environment: String,
    pub matched: bool,
    pub provenance_state: SupplyChainProvenanceState,
    pub expected_release_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_runtime_digest: Option<String>,
    pub findings: Vec<String>,
}

/// Verify expected vs observed runtime workload digest with strict non-collapsing 7-state outcome.
pub fn verify_runtime_digest(
    binding: &SupplyChainRuntimeDigestV1,
    expected_anchor: &SupplyChainRepoAnchor,
) -> Result<RuntimeDigestVerificationReport, DecapodError> {
    expected_anchor.validate()?;
    if binding.schema != SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA
        && binding.schema != SUPPLY_CHAIN_RUNTIME_BINDING_ALIAS_SCHEMA
    {
        return Err(DecapodError::ValidationError(format!(
            "RUNTIME_DIGEST_SCHEMA_MISMATCH: expected '{SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA}' (or '{SUPPLY_CHAIN_RUNTIME_BINDING_ALIAS_SCHEMA}'), got '{}'",
            binding.schema
        )));
    }
    binding.anchor.validate()?;
    validate_prefixed_sha256("expected_release_digest", &binding.expected_release_digest)?;

    let mut findings = Vec::new();
    if binding.anchor.repo_id != expected_anchor.repo_id
        || binding.anchor.commit_sha != expected_anchor.commit_sha
        || binding.anchor.tree_sha != expected_anchor.tree_sha
    {
        findings.push(format!(
            "RUNTIME_BINDING_ANCHOR_DRIFT: runtime binding targets ({}, {}) != expected ({}, {})",
            binding.anchor.repo_id,
            binding.anchor.commit_sha,
            expected_anchor.repo_id,
            expected_anchor.commit_sha
        ));
    }

    let (provenance_state, matched) = match &binding.observed_runtime_digest {
        None => {
            findings.push(
                "RUNTIME_UNOBSERVED: no observed runtime workload digest was provided".to_string(),
            );
            (SupplyChainProvenanceState::RuntimeUnobserved, false)
        }
        Some(observed) => {
            if let Err(err) = validate_prefixed_sha256("observed_runtime_digest", observed) {
                findings.push(err.to_string());
                (SupplyChainProvenanceState::RuntimeDriftDetected, false)
            } else if observed != &binding.expected_release_digest {
                findings.push(format!(
                    "RUNTIME_DIGEST_DRIFT: observed '{observed}' != expected '{}'",
                    binding.expected_release_digest
                ));
                (SupplyChainProvenanceState::RuntimeDriftDetected, false)
            } else if !findings.is_empty() {
                (SupplyChainProvenanceState::RuntimeDriftDetected, false)
            } else if matches!(
                binding.upstream_provenance_state,
                SupplyChainProvenanceState::UnverifiedSourceOnly
                    | SupplyChainProvenanceState::LockfileSbomOnly
                    | SupplyChainProvenanceState::RuntimeDriftDetected
                    | SupplyChainProvenanceState::RuntimeUnobserved
            ) {
                findings.push(format!(
                    "UPSTREAM_PROVENANCE_INSUFFICIENT: digest matches string but upstream provenance '{}' is not witnessed/verified; refusing false RuntimeDigestMatched upgrade",
                    binding.upstream_provenance_state.as_str()
                ));
                (binding.upstream_provenance_state, false)
            } else {
                (SupplyChainProvenanceState::RuntimeDigestMatched, true)
            }
        }
    };

    Ok(RuntimeDigestVerificationReport {
        schema: SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA.to_string(),
        workload_id: binding.workload_id.clone(),
        environment: binding.environment.clone(),
        matched,
        provenance_state,
        expected_release_digest: binding.expected_release_digest.clone(),
        observed_runtime_digest: binding.observed_runtime_digest.clone(),
        findings,
    })
}

/// Bounded `ObservationUnitRequest` emitted by `observe.supply_chain` (`<= 256 KiB`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainObservationUnit {
    pub schema: String,
    pub unit_kind: String,
    pub anchor: SupplyChainRepoAnchor,
    pub provenance_state: SupplyChainProvenanceState,
    pub payload_sha256: String,
    pub payload_bytes: usize,
    pub payload: serde_json::Value,
    pub read_only: bool,
    pub authoritative: bool,
}

pub fn build_supply_chain_observation_unit<T: Serialize>(
    unit_kind: &str,
    anchor: SupplyChainRepoAnchor,
    provenance_state: SupplyChainProvenanceState,
    payload: &T,
) -> Result<SupplyChainObservationUnit, DecapodError> {
    anchor.validate()?;
    let value = serde_json::to_value(payload).map_err(|e| {
        DecapodError::ValidationError(format!("observation unit serialization failed: {e}"))
    })?;
    let bytes = serde_json::to_vec(&value).map_err(|e| {
        DecapodError::ValidationError(format!("observation unit encoding failed: {e}"))
    })?;
    if bytes.len() > MAX_OBSERVATION_UNIT_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_UNIT_TOO_LARGE: payload {} bytes exceeds bounded ceiling {MAX_OBSERVATION_UNIT_BYTES}",
            bytes.len()
        )));
    }
    Ok(SupplyChainObservationUnit {
        schema: SUPPLY_CHAIN_OBSERVATION_UNIT_SCHEMA.to_string(),
        unit_kind: unit_kind.to_string(),
        anchor,
        provenance_state,
        payload_sha256: sha256_hex(&bytes),
        payload_bytes: bytes.len(),
        payload: value,
        read_only: true,
        authoritative: false,
    })
}

/// Repo-local `.decapod/config.toml` `[supply_chain]` policy gates enforced in `decapod validate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainPolicyConfig {
    /// Opt-in policy gate activation in `decapod validate`.
    #[serde(default)]
    pub enabled: bool,
    /// SPDX license identifiers denied across SBOM components (e.g. `["GPL-3.0-only", "AGPL-3.0-only"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_licenses: Vec<String>,
    /// Maximum unmitigated CVE severity allowed without a signed VEX exception.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cve_severity: Option<CveSeverity>,
    /// Require immutable `@sha256:` image digests in Dockerfiles.
    #[serde(default)]
    pub require_pinned_dockerfile_digests: bool,
    /// Required provenance tier per release branch/tag prefix or glob (e.g. `"release/*"` or `"v*"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub required_provenance_tiers: BTreeMap<String, SupplyChainProvenanceState>,
    /// Optional repo-relative path to a `supply_chain.provenance.v1` JSON file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_file: Option<String>,
    /// Optional repo-relative path to a `supply_chain.runtime_digest.v1` JSON file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_binding_file: Option<String>,
    /// Optional trusted 32-byte Ed25519 public key (64 hex chars) for offline provenance verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_public_key_hex: Option<String>,
}

impl SupplyChainPolicyConfig {
    pub fn is_default(&self) -> bool {
        !self.enabled
            && self.denied_licenses.is_empty()
            && self.max_cve_severity.is_none()
            && !self.require_pinned_dockerfile_digests
            && self.required_provenance_tiers.is_empty()
            && self.provenance_file.is_none()
            && self.runtime_binding_file.is_none()
            && self.trusted_public_key_hex.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainPolicyEvaluation {
    pub passed: bool,
    pub effective_provenance_state: SupplyChainProvenanceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_provenance_tier: Option<SupplyChainProvenanceState>,
    pub violations: Vec<String>,
}

/// Deterministically evaluate `[supply_chain]` policy gates against SBOM, provenance, and runtime-digest evidence.
pub fn evaluate_supply_chain_policy(
    policy: &SupplyChainPolicyConfig,
    sbom: &SupplyChainSbomV1,
    provenance_report: Option<&ProvenanceVerificationReport>,
    runtime_report: Option<&RuntimeDigestVerificationReport>,
) -> SupplyChainPolicyEvaluation {
    let mut violations = Vec::new();

    // 1. Effective non-collapsing provenance state
    let effective_state = if let Some(rt) = runtime_report {
        rt.provenance_state
    } else if let Some(prov) = provenance_report {
        prov.provenance_state
    } else {
        sbom.provenance_state
    };

    // 2. Denied licenses
    if !policy.denied_licenses.is_empty() {
        let denied: BTreeSet<String> = policy
            .denied_licenses
            .iter()
            .map(|l| l.trim().to_ascii_lowercase())
            .collect();
        for comp in &sbom.components {
            if let Some(lic) = &comp.license
                && denied.contains(&lic.trim().to_ascii_lowercase())
            {
                violations.push(format!(
                    "SUPPLY_CHAIN_DENIED_LICENSE: component '{}' declares denied license '{lic}'",
                    comp.purl
                ));
            }
        }
    }

    // 3. Max CVE severity without signed VEX exception
    if let Some(max_allowed) = policy.max_cve_severity {
        for vex in &sbom.vex_statements {
            if vex.severity > max_allowed {
                let waived_by_signed_vex = vex.signed
                    && matches!(vex.status.as_str(), "not_affected" | "fixed")
                    && vex
                        .signature_sha256
                        .as_deref()
                        .is_some_and(|s| validate_sha256_hex("signature_sha256", s).is_ok());
                if !waived_by_signed_vex {
                    violations.push(format!(
                        "SUPPLY_CHAIN_CVE_POLICY_VIOLATION: {} ({}) on '{}' exceeds max_cve_severity '{}' without a signed VEX exception",
                        vex.cve_id,
                        vex.severity.as_str(),
                        vex.purl,
                        max_allowed.as_str()
                    ));
                }
            }
        }
    }

    // 4. Unpinned Dockerfile base images
    if policy.require_pinned_dockerfile_digests && !sbom.unpinned_base_images.is_empty() {
        for img in &sbom.unpinned_base_images {
            violations.push(format!(
                "SUPPLY_CHAIN_UNPINNED_BASE_IMAGE: mutable base image '{img}' lacks @sha256: digest pin"
            ));
        }
    }

    // 5. Required provenance tier per release branch/tag pattern
    let required_tier = resolve_required_tier(
        &policy.required_provenance_tiers,
        sbom.anchor.branch.as_deref(),
        sbom.anchor.tag.as_deref(),
    );
    if let Some(required) = required_tier
        && !effective_state.satisfies_required_tier(required)
    {
        violations.push(format!(
            "SUPPLY_CHAIN_PROVENANCE_TIER_UNMET: observed '{}' does not satisfy required tier '{}' for ref (branch={:?}, tag={:?})",
            effective_state.as_str(),
            required.as_str(),
            sbom.anchor.branch,
            sbom.anchor.tag
        ));
    }

    if let Some(prov) = provenance_report {
        for f in &prov.findings {
            if f.starts_with("PROVENANCE_SIGNATURE_INVALID")
                || f.starts_with("PROVENANCE_ANCHOR_DRIFT")
                || f.starts_with("PROVENANCE_EXPIRED")
                || f.starts_with("PROVENANCE_KEY_PIN_MISMATCH")
            {
                violations.push(f.clone());
            }
        }
    }
    if let Some(rt) = runtime_report
        && matches!(
            rt.provenance_state,
            SupplyChainProvenanceState::RuntimeDriftDetected
        )
    {
        violations.push(format!(
            "SUPPLY_CHAIN_RUNTIME_DRIFT: workload '{}' in '{}' drifted from expected release digest '{}'",
            rt.workload_id, rt.environment, rt.expected_release_digest
        ));
    }

    SupplyChainPolicyEvaluation {
        passed: violations.is_empty(),
        effective_provenance_state: effective_state,
        required_provenance_tier: required_tier,
        violations,
    }
}

/// Evaluate `[supply_chain]` gates from a repository checkout (used by `decapod validate` and CLI).
pub fn evaluate_repo_supply_chain_gates(
    repo_root: &Path,
    policy: &SupplyChainPolicyConfig,
    now_unix: u64,
) -> Result<SupplyChainPolicyEvaluation, DecapodError> {
    if !policy.enabled {
        return Ok(SupplyChainPolicyEvaluation {
            passed: true,
            effective_provenance_state: SupplyChainProvenanceState::UnverifiedSourceOnly,
            required_provenance_tier: None,
            violations: Vec::new(),
        });
    }
    let anchor = SupplyChainRepoAnchor::discover_local(repo_root, None)?;
    let sbom = generate_local_sbom(repo_root, anchor.clone(), Vec::new(), now_unix)?;
    let prov_report = if let Some(rel) = &policy.provenance_file {
        let path = repo_root.join(rel);
        if path.is_file() {
            let raw = read_bounded_text(&path)?;
            let prov: SupplyChainProvenanceV1 = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!("invalid provenance file '{}': {e}", rel))
            })?;
            Some(verify_provenance(
                &prov,
                &anchor,
                policy.trusted_public_key_hex.as_deref(),
                now_unix,
            )?)
        } else {
            None
        }
    } else {
        None
    };

    let rt_report = if let Some(rel) = &policy.runtime_binding_file {
        let path = repo_root.join(rel);
        if path.is_file() {
            let raw = read_bounded_text(&path)?;
            let binding: SupplyChainRuntimeDigestV1 = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "invalid runtime binding file '{}': {e}",
                    rel
                ))
            })?;
            Some(verify_runtime_digest(&binding, &anchor)?)
        } else {
            None
        }
    } else {
        None
    };

    Ok(evaluate_supply_chain_policy(
        policy,
        &sbom,
        prov_report.as_ref(),
        rt_report.as_ref(),
    ))
}

// --- Static Zero-Egress Parsers ---

fn parse_cargo_lock(content: &str) -> Vec<SbomComponent> {
    let mut out = Vec::new();
    let Ok(val) = toml::from_str::<toml::Value>(content) else {
        return out;
    };
    let Some(pkgs) = val.get("package").and_then(|v| v.as_array()) else {
        return out;
    };
    for pkg in pkgs {
        let Some(name) = pkg.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(version) = pkg.get("version").and_then(|v| v.as_str()) else {
            continue;
        };
        let checksum = pkg
            .get("checksum")
            .and_then(|v| v.as_str())
            .map(|c| format!("sha256:{c}"));
        let pinned = checksum.is_some();
        out.push(SbomComponent {
            purl: format!("pkg:cargo/{name}@{version}"),
            ecosystem: "cargo".to_string(),
            name: name.to_string(),
            version: version.to_string(),
            digest: checksum,
            license: None,
            source_file: "Cargo.lock".to_string(),
            pinned,
        });
    }
    out
}

fn parse_go_sum(content: &str) -> Vec<SbomComponent> {
    let mut seen: BTreeMap<(String, String), Option<String>> = BTreeMap::new();
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let module = parts[0].to_string();
        let version = parts[1].trim_end_matches("/go.mod").to_string();
        let digest = parts[2].to_string();
        seen.entry((module, version)).or_insert(Some(digest));
    }
    seen.into_iter()
        .map(|((name, version), digest)| SbomComponent {
            purl: format!("pkg:golang/{name}@{version}"),
            ecosystem: "golang".to_string(),
            name,
            version,
            pinned: digest.is_some(),
            digest,
            license: None,
            source_file: "go.sum".to_string(),
        })
        .collect()
}

fn parse_package_lock_json(content: &str) -> Result<Vec<SbomComponent>, DecapodError> {
    let parsed: serde_json::Value = serde_json::from_str(content)
        .map_err(|e| DecapodError::ValidationError(format!("invalid package-lock.json: {e}")))?;
    let mut out = Vec::new();
    if let Some(packages) = parsed.get("packages").and_then(|v| v.as_object()) {
        for (pkg_path, meta) in packages {
            if pkg_path.is_empty() {
                continue;
            }
            let name = meta
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| pkg_path.rsplit("node_modules/").next().unwrap_or(pkg_path));
            let Some(version) = meta.get("version").and_then(|v| v.as_str()) else {
                continue;
            };
            let integrity = meta
                .get("integrity")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let license = meta
                .get("license")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            out.push(SbomComponent {
                purl: format!("pkg:npm/{name}@{version}"),
                ecosystem: "npm".to_string(),
                name: name.to_string(),
                version: version.to_string(),
                pinned: integrity.is_some(),
                digest: integrity,
                license,
                source_file: "package-lock.json".to_string(),
            });
        }
    }
    Ok(out)
}

fn parse_dockerfile_pins(content: &str, source_file: &str) -> (Vec<SbomComponent>, Vec<String>) {
    let mut components = Vec::new();
    let mut unpinned = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(instr) = tokens.next() else {
            continue;
        };
        if !instr.eq_ignore_ascii_case("FROM") {
            continue;
        }
        // Skip optional --platform=... flag
        let mut image_tok = tokens.next();
        while let Some(tok) = image_tok {
            if tok.starts_with("--") {
                image_tok = tokens.next();
            } else {
                break;
            }
        }
        let Some(image_ref) = image_tok else {
            continue;
        };
        if image_ref.eq_ignore_ascii_case("scratch") {
            continue;
        }
        if let Some((img_part, digest_part)) = image_ref.split_once("@sha256:") {
            let digest_hex = digest_part.trim().to_ascii_lowercase();
            let valid_pin = validate_sha256_hex("dockerfile.digest", &digest_hex).is_ok();
            let (name, tag) = split_image_tag(img_part);
            if valid_pin {
                components.push(SbomComponent {
                    purl: format!("pkg:oci/{name}@sha256:{digest_hex}"),
                    ecosystem: "oci".to_string(),
                    name: name.to_string(),
                    version: tag.unwrap_or("digest").to_string(),
                    digest: Some(format!("sha256:{digest_hex}")),
                    license: None,
                    source_file: source_file.to_string(),
                    pinned: true,
                });
            } else {
                unpinned.push(format!("{source_file}:{image_ref}"));
            }
        } else {
            let (name, tag) = split_image_tag(image_ref);
            unpinned.push(format!("{source_file}:{image_ref}"));
            components.push(SbomComponent {
                purl: format!("pkg:oci/{name}@{}", tag.unwrap_or("latest")),
                ecosystem: "oci".to_string(),
                name: name.to_string(),
                version: tag.unwrap_or("latest").to_string(),
                digest: None,
                license: None,
                source_file: source_file.to_string(),
                pinned: false,
            });
        }
    }
    (components, unpinned)
}

fn split_image_tag(image: &str) -> (&str, Option<&str>) {
    match image.rsplit_once(':') {
        Some((lhs, rhs)) if !rhs.contains('/') => (lhs, Some(rhs)),
        _ => (image, None),
    }
}

fn resolve_required_tier(
    rules: &BTreeMap<String, SupplyChainProvenanceState>,
    branch: Option<&str>,
    tag: Option<&str>,
) -> Option<SupplyChainProvenanceState> {
    let mut strictest: Option<SupplyChainProvenanceState> = None;
    for (pattern, tier) in rules {
        let matched = branch.is_some_and(|b| pattern_matches(pattern, b))
            || tag.is_some_and(|t| pattern_matches(pattern, t));
        if matched {
            strictest = match strictest {
                None => Some(*tier),
                Some(prev) => {
                    if tier.positive_tier_rank().unwrap_or(0)
                        >= prev.positive_tier_rank().unwrap_or(0)
                    {
                        Some(*tier)
                    } else {
                        Some(prev)
                    }
                }
            };
        }
    }
    strictest
}

fn pattern_matches(pattern: &str, value: &str) -> bool {
    let p = pattern.trim();
    if p == "*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix('*') {
        value.starts_with(prefix)
    } else {
        value == p
    }
}

// --- CLI Surface (`decapod supply-chain ...`) ---

#[derive(Args, Debug)]
pub struct SupplyChainCli {
    #[clap(subcommand)]
    pub command: SupplyChainCommand,
}

#[derive(Subcommand, Debug)]
pub enum SupplyChainCommand {
    /// Generate a zero-egress deterministic supply_chain.sbom.v1 from static repo lockfiles and Dockerfiles.
    Sbom {
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long = "repo-id")]
        repo_id: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Verify a supply_chain.provenance.v1 JSON envelope against the local repo anchor.
    Verify {
        #[clap(long)]
        provenance: PathBuf,
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long = "public-key-hex")]
        public_key_hex: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Emit an unsigned or witness-linked supply_chain.provenance.v1 attestation draft for a build artifact.
    Attest {
        #[clap(long = "subject-name")]
        subject_name: String,
        #[clap(long = "subject-digest")]
        subject_digest: String,
        #[clap(long = "builder-id", default_value = "decapod.local-builder.v1")]
        builder_id: String,
        #[clap(long = "slsa-level", default_value_t = 1)]
        slsa_level: u8,
        #[clap(long = "witness-id")]
        witness_id: Option<String>,
        #[clap(long = "witness-sha256")]
        witness_sha256: Option<String>,
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Bind and verify an observed runtime workload digest against an accepted release digest.
    BindRuntime {
        #[clap(long = "workload-id")]
        workload_id: String,
        #[clap(long)]
        environment: String,
        #[clap(long = "expected-digest")]
        expected_digest: String,
        #[clap(long = "observed-digest")]
        observed_digest: Option<String>,
        #[clap(long = "upstream-state", default_value = "unverified_source_only")]
        upstream_state: String,
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Evaluate repo-local [supply_chain] policy gates from .decapod/config.toml.
    PolicyCheck {
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

pub fn run_supply_chain_cli(cli: SupplyChainCli, cwd: &Path) -> Result<(), DecapodError> {
    let now = now_unix_secs();
    match cli.command {
        SupplyChainCommand::Sbom {
            dir,
            repo_id,
            format: _,
        } => {
            let root = dir.as_deref().unwrap_or(cwd);
            let anchor = SupplyChainRepoAnchor::discover_local(root, repo_id.as_deref())?;
            let sbom = generate_local_sbom(root, anchor.clone(), Vec::new(), now)?;
            let unit = build_supply_chain_observation_unit(
                SUPPLY_CHAIN_SBOM_SCHEMA,
                anchor,
                sbom.provenance_state,
                &sbom,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&unit).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        SupplyChainCommand::Verify {
            provenance,
            dir,
            public_key_hex,
            format: _,
        } => {
            let root = dir.as_deref().unwrap_or(cwd);
            let anchor = SupplyChainRepoAnchor::discover_local(root, None)?;
            let raw = read_bounded_text(&provenance)?;
            let parsed: SupplyChainProvenanceV1 = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!("invalid provenance JSON: {e}"))
            })?;
            let report = verify_provenance(&parsed, &anchor, public_key_hex.as_deref(), now)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        SupplyChainCommand::Attest {
            subject_name,
            subject_digest,
            builder_id,
            slsa_level,
            witness_id,
            witness_sha256,
            dir,
            format: _,
        } => {
            let root = dir.as_deref().unwrap_or(cwd);
            validate_prefixed_sha256("subject_digest", &subject_digest)?;
            let anchor = SupplyChainRepoAnchor::discover_local(root, None)?;
            let sbom = generate_local_sbom(root, anchor.clone(), Vec::new(), now)?;
            let kernel_execution_witness = match (witness_id, witness_sha256) {
                (Some(wid), Some(wsha)) => {
                    validate_sha256_hex("witness_sha256", &wsha)?;
                    Some(KernelWitnessBinding {
                        witness_id: wid,
                        witness_sha256: wsha,
                        confinement_mode: "host_or_oci_witnessed".to_string(),
                    })
                }
                _ => None,
            };
            let provenance = SupplyChainProvenanceV1 {
                schema: SUPPLY_CHAIN_PROVENANCE_SCHEMA.to_string(),
                anchor,
                subject_name,
                subject_digest,
                in_toto_predicate_type: "https://slsa.dev/provenance/v1".to_string(),
                slsa_build_level: slsa_level.min(4),
                builder_id,
                sbom_sha256: Some(sbom.sbom_sha256),
                kernel_execution_witness,
                sigstore: None,
                issued_at_unix: now,
                expires_at_unix: None,
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&provenance).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        SupplyChainCommand::BindRuntime {
            workload_id,
            environment,
            expected_digest,
            observed_digest,
            upstream_state,
            dir,
            format: _,
        } => {
            let root = dir.as_deref().unwrap_or(cwd);
            let anchor = SupplyChainRepoAnchor::discover_local(root, None)?;
            let parsed_state: SupplyChainProvenanceState =
                serde_json::from_str(&format!("\"{upstream_state}\"")).map_err(|e| {
                    DecapodError::ValidationError(format!("invalid upstream-state: {e}"))
                })?;
            let binding = SupplyChainRuntimeDigestV1 {
                schema: SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA.to_string(),
                anchor: anchor.clone(),
                workload_id,
                environment,
                expected_release_digest: expected_digest,
                observed_runtime_digest: observed_digest,
                upstream_provenance_state: parsed_state,
                observed_at_unix: now,
            };
            let report = verify_runtime_digest(&binding, &anchor)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        SupplyChainCommand::PolicyCheck { dir, format: _ } => {
            let root = dir.as_deref().unwrap_or(cwd);
            let cfg = crate::cli::DecapodProjectConfig::load(root)?;
            let eval = evaluate_repo_supply_chain_gates(root, &cfg.supply_chain, now)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&eval).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            if !eval.passed {
                return Err(DecapodError::ValidationError(format!(
                    "SUPPLY_CHAIN_POLICY_FAILED: {}",
                    eval.violations.join("; ")
                )));
            }
            Ok(())
        }
    }
}

// --- Internal Helpers ---

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn read_bounded_text(path: &Path) -> Result<String, DecapodError> {
    let meta = fs::metadata(path).map_err(DecapodError::IoError)?;
    if meta.len() as usize > MAX_LOCKFILE_READ_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "SUPPLY_CHAIN_FILE_TOO_LARGE: '{}' exceeds {} bytes",
            path.display(),
            MAX_LOCKFILE_READ_BYTES
        )));
    }
    fs::read_to_string(path).map_err(DecapodError::IoError)
}

pub(crate) fn validate_prefixed_sha256(field: &str, value: &str) -> Result<(), DecapodError> {
    let trimmed = value.trim();
    let Some(hex) = trimmed.strip_prefix("sha256:") else {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_DIGEST: {field} must start with 'sha256:', got '{trimmed}'"
        )));
    };
    validate_sha256_hex(field, hex).map_err(|_| {
        DecapodError::ValidationError(format!(
            "INVALID_DIGEST: {field} must be 'sha256:<64 nonzero lowercase hex>', got '{trimmed}'"
        ))
    })
}

fn decode_hex_32(raw: &str) -> Result<[u8; 32], DecapodError> {
    decode_hex_n::<32>(raw)
}

fn decode_hex_64(raw: &str) -> Result<[u8; 64], DecapodError> {
    decode_hex_n::<64>(raw)
}

fn decode_hex_n<const N: usize>(raw: &str) -> Result<[u8; N], DecapodError> {
    let trimmed = raw.trim();
    if trimmed.len() != N * 2 {
        return Err(DecapodError::ValidationError(
            "invalid hex length".to_string(),
        ));
    }
    let mut out = [0u8; N];
    for (idx, chunk) in trimmed.as_bytes().chunks_exact(2).enumerate() {
        let hi = match chunk[0] {
            b'0'..=b'9' => chunk[0] - b'0',
            b'a'..=b'f' => chunk[0] - b'a' + 10,
            b'A'..=b'F' => chunk[0] - b'A' + 10,
            _ => {
                return Err(DecapodError::ValidationError(
                    "invalid hex char".to_string(),
                ));
            }
        };
        let lo = match chunk[1] {
            b'0'..=b'9' => chunk[1] - b'0',
            b'a'..=b'f' => chunk[1] - b'a' + 10,
            b'A'..=b'F' => chunk[1] - b'A' + 10,
            _ => {
                return Err(DecapodError::ValidationError(
                    "invalid hex char".to_string(),
                ));
            }
        };
        out[idx] = (hi << 4) | lo;
    }
    Ok(out)
}

fn git_read_only(repo_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "gc.auto=0"])
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8(output.stdout).ok()?;
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn sample_anchor() -> SupplyChainRepoAnchor {
        SupplyChainRepoAnchor {
            repo_id: "acme/service".to_string(),
            commit_sha: "1111111111111111111111111111111111111111".to_string(),
            hash_alg: GitHashAlg::Sha1,
            tree_sha: "2222222222222222222222222222222222222222".to_string(),
            branch: Some("release/v1.0".to_string()),
            tag: Some("v1.0.0".to_string()),
        }
    }

    #[test]
    fn unsigned_provenance_never_marked_slsa_verified() {
        let anchor = sample_anchor();
        let prov = SupplyChainProvenanceV1 {
            schema: SUPPLY_CHAIN_PROVENANCE_SCHEMA.to_string(),
            anchor: anchor.clone(),
            subject_name: "acme-service-linux-amd64".to_string(),
            subject_digest: format!("sha256:{}", "a".repeat(64)),
            in_toto_predicate_type: "https://slsa.dev/provenance/v1".to_string(),
            slsa_build_level: 3,
            builder_id: "https://ci.example/builder".to_string(),
            sbom_sha256: None,
            kernel_execution_witness: None,
            sigstore: None,
            issued_at_unix: 1_700_000_000,
            expires_at_unix: None,
        };
        let report = verify_provenance(&prov, &anchor, None, 1_700_000_050).expect("verify");
        assert!(!report.verified);
        assert_eq!(
            report.provenance_state,
            SupplyChainProvenanceState::UnverifiedSourceOnly
        );
    }

    #[test]
    fn signed_provenance_verifies_to_slsa_cosign_verified() {
        let anchor = sample_anchor();
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("pkcs8");
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("kp");
        let pub_hex: String = kp
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut prov = SupplyChainProvenanceV1 {
            schema: SUPPLY_CHAIN_PROVENANCE_SCHEMA.to_string(),
            anchor: anchor.clone(),
            subject_name: "acme-service".to_string(),
            subject_digest: format!("sha256:{}", "b".repeat(64)),
            in_toto_predicate_type: "https://slsa.dev/provenance/v1".to_string(),
            slsa_build_level: 3,
            builder_id: "https://ci.example/builder".to_string(),
            sbom_sha256: Some("c".repeat(64)),
            kernel_execution_witness: None,
            sigstore: None,
            issued_at_unix: 1_700_000_000,
            expires_at_unix: Some(1_700_010_000),
        };
        let payload = prov.canonical_signing_bytes().expect("payload");
        let sig_hex: String = kp
            .sign(&payload)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        prov.sigstore = Some(SigstoreVerificationMetadata {
            rekor_log_id: Some("rekor-log-1".to_string()),
            rekor_log_index: Some(42),
            certificate_subject: Some("builder@ci.example".to_string()),
            oidc_issuer: Some("https://token.actions.githubusercontent.com".to_string()),
            integrated_time_unix: Some(1_700_000_001),
            bundle_sha256: Some(sha256_hex(&payload)),
            ed25519_public_key_hex: Some(pub_hex.clone()),
            ed25519_signature_hex: Some(sig_hex),
        });
        let report =
            verify_provenance(&prov, &anchor, Some(&pub_hex), 1_700_000_100).expect("verify");
        assert!(report.verified);
        assert_eq!(
            report.provenance_state,
            SupplyChainProvenanceState::SlsaCosignVerified
        );
    }

    #[test]
    fn runtime_digest_preserves_unobserved_and_drift_without_false_upgrade() {
        let anchor = sample_anchor();
        let expected = format!("sha256:{}", "d".repeat(64));
        let unobserved = SupplyChainRuntimeDigestV1 {
            schema: SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA.to_string(),
            anchor: anchor.clone(),
            workload_id: "svc-api".to_string(),
            environment: "prod".to_string(),
            expected_release_digest: expected.clone(),
            observed_runtime_digest: None,
            upstream_provenance_state: SupplyChainProvenanceState::SlsaCosignVerified,
            observed_at_unix: 1_700_000_100,
        };
        let r_unobs = verify_runtime_digest(&unobserved, &anchor).expect("unobs");
        assert!(!r_unobs.matched);
        assert_eq!(
            r_unobs.provenance_state,
            SupplyChainProvenanceState::RuntimeUnobserved
        );

        let drifted = SupplyChainRuntimeDigestV1 {
            observed_runtime_digest: Some(format!("sha256:{}", "e".repeat(64))),
            ..unobserved.clone()
        };
        let r_drift = verify_runtime_digest(&drifted, &anchor).expect("drift");
        assert!(!r_drift.matched);
        assert_eq!(
            r_drift.provenance_state,
            SupplyChainProvenanceState::RuntimeDriftDetected
        );
        assert!(
            !r_drift
                .provenance_state
                .satisfies_required_tier(SupplyChainProvenanceState::LockfileSbomOnly)
        );
    }
}
