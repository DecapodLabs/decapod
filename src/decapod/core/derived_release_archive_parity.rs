//! Derived release candidate four-platform archive parity and non-skipped packaging verifier (#1399).
//!
//! Verifies that a predictive derived release candidate built from frozen work-branch material:
//! 1. Matches plan ZIP SHA-256 digests and four-platform target parity across PR and tag plans.
//! 2. Executes all four configured native platform archive builds (refusing skipped PR jobs),
//!    verifies each archive's SHA-256 against its checksum sidecar, checks the source archive,
//!    and checks executable version probes when supplied.
//! 3. Pins the exact production planning toolchain (`release-plz` / `cargo-dist`), verifies
//!    semver compatibility and zero unexpected dependency drift, and enforces an isolated
//!    zero-publish dry-run boundary (no real tag, release, upload, cache publication, or deploy).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Versioned schema identifier for derived release archive parity verdicts.
pub const DERIVED_RELEASE_ARCHIVE_PARITY_SCHEMA_VERSION: &str =
    "decapod.derived_release_archive_parity.v1";

/// Canonical four native platform targets required for derived release packaging proof (#1399).
pub const REQUIRED_DERIVED_PLATFORM_TARGETS: [&str; 4] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

/// Origin of a cargo-dist release plan manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DerivedPlanKind {
    PullRequestPlan,
    TagPlan,
}

/// Captured manifest metadata for a derived release plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedReleaseManifestSnapshot {
    pub plan_kind: DerivedPlanKind,
    pub planned_version: String,
    pub source_commit_sha: String,
    pub plan_zip_sha256: String,
    pub api_plan_zip_sha256: String,
    pub declared_targets: Vec<String>,
    pub source_archive_present: bool,
    pub release_plz_version: String,
    pub cargo_dist_version: String,
    pub toolchain_pin_matches_production: bool,
    pub semver_check_passed: bool,
    pub unexpected_dependency_drift: bool,
}

/// Built archive and checksum verification record for a single target triple.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedArchiveArtifact {
    pub target_triple: String,
    pub archive_filename: String,
    pub archive_sha256: String,
    pub checksum_sidecar_filename: String,
    pub checksum_sidecar_sha256: String,
    pub job_executed: bool,
    pub binary_version_probe: Option<String>,
}

/// Observed external side effects during derived release validation (all must be false).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedReleaseSideEffectLedger {
    pub real_tag_created: bool,
    pub github_release_published: bool,
    pub crate_or_package_uploaded: bool,
    pub cache_mutated: bool,
    pub deploy_executed: bool,
}

impl DerivedReleaseSideEffectLedger {
    pub fn is_zero_side_effect(&self) -> bool {
        !self.real_tag_created
            && !self.github_release_published
            && !self.crate_or_package_uploaded
            && !self.cache_mutated
            && !self.deploy_executed
    }
}

/// Complete derived release candidate input evaluated before work-branch readiness (#1399).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedReleaseCandidateSubject {
    pub source_head_sha: String,
    pub accepted_base_sha: String,
    pub derived_tree_sha: String,
    pub expected_version: String,
    pub pr_plan: DerivedReleaseManifestSnapshot,
    pub tag_plan: Option<DerivedReleaseManifestSnapshot>,
    pub built_archives: Vec<DerivedArchiveArtifact>,
    pub side_effects: DerivedReleaseSideEffectLedger,
    pub isolated_worktree_only: bool,
}

/// Typed machine-auditable reasons explaining why derived release readiness failed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DerivedReleaseParityReason {
    SourceOrDerivedIdentityMissing,
    PlanZipDigestMismatch,
    PlanTargetParityMismatch,
    MissingPlatformArchive,
    SkippedArchiveBuildJob,
    ArchiveChecksumMismatch,
    BinaryVersionProbeMismatch,
    SourceArchiveMissing,
    ToolchainPinDivergence,
    SemverCheckFailed,
    UnexpectedDependencyDrift,
    NonIsolatedExecution,
    ForbiddenPublishSideEffect,
}

/// Terminal verdict produced by [`evaluate_derived_release_archive_parity`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedReleaseParityVerdict {
    pub schema_version: String,
    pub ready: bool,
    pub verified_targets: Vec<String>,
    pub missing_targets: Vec<String>,
    pub reasons: Vec<DerivedReleaseParityReason>,
    pub zero_publish_side_effects_verified: bool,
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_git_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Evaluates derived release candidate parity, four-platform archive build proof, checksum
/// sidecars, toolchain pinning, and zero-publish dry-run isolation (#1399).
pub fn evaluate_derived_release_archive_parity(
    subject: &DerivedReleaseCandidateSubject,
) -> DerivedReleaseParityVerdict {
    let mut reasons = BTreeSet::new();

    if !is_git_oid(&subject.source_head_sha)
        || !is_git_oid(&subject.accepted_base_sha)
        || !is_git_oid(&subject.derived_tree_sha)
        || subject.expected_version.trim().is_empty()
    {
        reasons.insert(DerivedReleaseParityReason::SourceOrDerivedIdentityMissing);
    }

    if !subject.isolated_worktree_only {
        reasons.insert(DerivedReleaseParityReason::NonIsolatedExecution);
    }

    let zero_publish_side_effects_verified = subject.side_effects.is_zero_side_effect();
    if !zero_publish_side_effects_verified {
        reasons.insert(DerivedReleaseParityReason::ForbiddenPublishSideEffect);
    }

    validate_plan(subject, &subject.pr_plan, &mut reasons);
    if let Some(tag_plan) = &subject.tag_plan {
        validate_plan(subject, tag_plan, &mut reasons);
        let pr_targets: BTreeSet<&str> = subject
            .pr_plan
            .declared_targets
            .iter()
            .map(String::as_str)
            .collect();
        let tag_targets: BTreeSet<&str> = tag_plan
            .declared_targets
            .iter()
            .map(String::as_str)
            .collect();
        if pr_targets != tag_targets || subject.pr_plan.planned_version != tag_plan.planned_version
        {
            reasons.insert(DerivedReleaseParityReason::PlanTargetParityMismatch);
        }
    }

    let required_set: BTreeSet<&str> = REQUIRED_DERIVED_PLATFORM_TARGETS.iter().copied().collect();
    let pr_declared: BTreeSet<&str> = subject
        .pr_plan
        .declared_targets
        .iter()
        .map(String::as_str)
        .collect();
    if !required_set.is_subset(&pr_declared) {
        reasons.insert(DerivedReleaseParityReason::PlanTargetParityMismatch);
    }

    let mut archive_by_target: BTreeMap<&str, &DerivedArchiveArtifact> = BTreeMap::new();
    for artifact in &subject.built_archives {
        archive_by_target.insert(artifact.target_triple.as_str(), artifact);
    }

    let mut verified_targets = Vec::new();
    let mut missing_targets = Vec::new();

    for target in REQUIRED_DERIVED_PLATFORM_TARGETS {
        match archive_by_target.get(target) {
            None => {
                missing_targets.push(target.to_string());
                reasons.insert(DerivedReleaseParityReason::MissingPlatformArchive);
            }
            Some(artifact) => {
                let mut target_ok = true;
                if !artifact.job_executed {
                    reasons.insert(DerivedReleaseParityReason::SkippedArchiveBuildJob);
                    target_ok = false;
                }
                if artifact.archive_filename.trim().is_empty()
                    || artifact.checksum_sidecar_filename.trim().is_empty()
                    || !is_sha256_hex(&artifact.archive_sha256)
                    || !is_sha256_hex(&artifact.checksum_sidecar_sha256)
                    || artifact.archive_sha256 != artifact.checksum_sidecar_sha256
                {
                    reasons.insert(DerivedReleaseParityReason::ArchiveChecksumMismatch);
                    target_ok = false;
                }
                if let Some(probe) = &artifact.binary_version_probe
                    && probe.trim() != subject.expected_version.trim()
                {
                    reasons.insert(DerivedReleaseParityReason::BinaryVersionProbeMismatch);
                    target_ok = false;
                }

                if target_ok {
                    verified_targets.push(target.to_string());
                } else {
                    missing_targets.push(target.to_string());
                }
            }
        }
    }

    let ready = reasons.is_empty()
        && verified_targets.len() == REQUIRED_DERIVED_PLATFORM_TARGETS.len()
        && missing_targets.is_empty();

    DerivedReleaseParityVerdict {
        schema_version: DERIVED_RELEASE_ARCHIVE_PARITY_SCHEMA_VERSION.to_string(),
        ready,
        verified_targets,
        missing_targets,
        reasons: reasons.into_iter().collect(),
        zero_publish_side_effects_verified,
    }
}

fn validate_plan(
    subject: &DerivedReleaseCandidateSubject,
    plan: &DerivedReleaseManifestSnapshot,
    reasons: &mut BTreeSet<DerivedReleaseParityReason>,
) {
    if !is_sha256_hex(&plan.plan_zip_sha256)
        || !is_sha256_hex(&plan.api_plan_zip_sha256)
        || plan.plan_zip_sha256 != plan.api_plan_zip_sha256
    {
        reasons.insert(DerivedReleaseParityReason::PlanZipDigestMismatch);
    }
    if plan.source_commit_sha != subject.source_head_sha
        || plan.planned_version.trim() != subject.expected_version.trim()
    {
        reasons.insert(DerivedReleaseParityReason::SourceOrDerivedIdentityMissing);
    }
    if !plan.source_archive_present {
        reasons.insert(DerivedReleaseParityReason::SourceArchiveMissing);
    }
    if !plan.toolchain_pin_matches_production
        || plan.release_plz_version.trim().is_empty()
        || plan.cargo_dist_version.trim().is_empty()
    {
        reasons.insert(DerivedReleaseParityReason::ToolchainPinDivergence);
    }
    if !plan.semver_check_passed {
        reasons.insert(DerivedReleaseParityReason::SemverCheckFailed);
    }
    if plan.unexpected_dependency_drift {
        reasons.insert(DerivedReleaseParityReason::UnexpectedDependencyDrift);
    }
}
