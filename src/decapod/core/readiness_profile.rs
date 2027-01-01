//! Finite project profile compilation and the frozen-publication lifecycle.
//!
//! This is not another execution engine. It compiles the shared source catalog
//! and production release catalog into readiness_evidence::ExpectedPlan, then
//! verifies authentic runner/provider observations at the exact final boundary.
//! Source discovery, provider authentication, fresh target queries and actual
//! Git/filesystem capture belong to the caller. None may come from a receipt.
//!
//! The declaration's reviewed source digest is an explicitly reconciled policy
//! value, never auto-refreshed from discovered files. Unknown/changed CI source
//! blocks until its inventory and adapter are reviewed. Project configuration
//! itself is bound separately, avoiding a self-referential declaration digest.

use super::derived_release_profile::ReleaseProfile;
use super::readiness_evidence::{
    self as evidence, ApplicabilityFacts, CheckKey, CheckKind, Dependency, ExpectedCheck,
    ExpectedPlan, MaterialIdentity, Provider, Requirement, SuiteEvidence, Verdict,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[allow(dead_code)]
#[path = "../../../assets/tools/source_ci_profile.rs"]
pub(crate) mod source;

pub const REQUIRED_PROFILE: &str = "decapod.pr-readiness.v1";

const RELEASE_WORKFLOW_PATH: &str = ".github/workflows/release.yml";
pub(crate) const RELEASE_IMAGES_WORKFLOW_PATH: &str = ".github/workflows/release-images.yml";
pub(crate) const EMIT_RELEASE_CASCADE_WORKFLOW_PATH: &str =
    ".github/workflows/emit-release-cascade.yml";
pub(crate) const CASCADE_UPGRADE_WORKFLOW_PATH: &str = ".github/workflows/cascade-upgrade.yml";
// Reviewed standalone cross-repo release cascade emitter v2 (release published + manual
// dispatch, zero pull_request triggers; per-target GitHub App token minting for pincher,
// darkmatter, and homebrew-tap so one missing installation never blocks other targets).
const EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST: &str =
    "sha256:402ef1040204d41933a84e4a0e85dde6bf9a74514b9086685ede3ab49727b14d";
// Reviewed automated downstream dependency cascade receiver v2 (repository_dispatch +
// schedule + workflow_dispatch, zero pull_request triggers; memoria-core canonical driver
// with exact dactyl-db pin resolution, Bazelisk v1.26.0 lock sync, pinned decapod specs
// refresh + reviewed_sources_digest + governance checkpoint, and GitHub GraphQL
// createCommitOnBranch verified signatures using fix(deps): titles).
const CASCADE_UPGRADE_WORKFLOW_DIGEST: &str =
    "sha256:4c1d9b62fbc7cebea1b6aaebb9bd27e5edc5d4001049a318e7311db171c8dc38";
const SPLIT_RELEASE_WORKFLOW_DIGEST: &str =
    "sha256:084586333f1bc3b49b0151ac124ab6a74004dcce9ab92813f7115431238d311f";
// Reviewed successor `.github/workflows/release.yml` for issue #2159:
// pins GNU Linux release artifact builds to `ubuntu-22.04` (glibc 2.35 <= Debian 12
// GLIBC_2.36 floor), verifies observed ELF `GLIBC_*` symbols against `GLIBC_2.36`
// via `readelf -Ws`, and executes the extracted archive inside `debian:bookworm-slim`
// before artifact upload.
const GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST: &str =
    "sha256:af89876056c5c528668d21d5db0f60cabd270aeb0a60c928f2ea3200e2eed5e0";
// Reviewed Wave-2 successor `.github/workflows/release.yml` for issue #2159:
// uses `"$bin" --help >/dev/null` and `"$bin" capabilities --format json` inside
// `debian:bookworm-slim` (matching Decapod's actual CLI flags).
const GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V2: &str =
    "sha256:58fc4e99c1f617ae5905740f2625ed31219d2f6be438f109249b32f14373b1e0";
// Reviewed V3 successor `.github/workflows/release.yml` for issue #2159:
// registers `docker/setup-qemu-action@v3` (`platforms: arm64`) on `ubuntu-22.04`
// before running the `linux/arm64` `debian:bookworm-slim` smoke test.
const GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3: &str =
    "sha256:d3de67e9e9c9d75f4a3e4d87cda5b8d94ce92fad793ade7c08347f969838727e";
// Reviewed successor `.github/workflows/release.yml` for docs-site automation:
// extends the native-owner `announce` job (under `environment: release`) to mint a
// `DecapodLabs/decapodlabs.github.io`-scoped GitHub App token and dispatch
// `event_type=docs-updated` (`client_payload[product]=decapod`, `client_payload[tag]`)
// after `host` publishes a GitHub Release.
pub(crate) const DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST: &str =
    "sha256:a07fb206e0addf823069f4b7c4cf339962e1ef635cb0bb4c0bd08dfc6de1fe3b";
// Reviewed successor `.github/workflows/release.yml` for issue #2849:
// executes `assets/tools/verify_release_cli_parity.sh` against each extracted
// `build-local-artifacts` target archive (inside `debian:bookworm-slim` for GNU
// Linux targets and natively on macOS) before `Post-build` / `Upload artifacts`,
// enforcing `--version`, `capabilities --format json`, and full `src/decapod/cli.rs`
// top-level subcommand parity before release upload.
pub(crate) const RELEASE_CLI_PARITY_WORKFLOW_DIGEST: &str =
    "sha256:4a573ff0e848cd659d5a7136e7efb3d2f869a5eeaf9c7d49e987e9b2de1e85cc";
// Reviewed successor `.github/workflows/release.yml` for issue #2879 (Step-1 controller admission):
// built strictly atop `RELEASE_CLI_PARITY_WORKFLOW_DIGEST` (`tests/fixtures/release-draft-gated-2879.yml`);
// verifies non-empty staged target archives + checksums + `dist-manifest.json`, uploads or creates
// `--draft` first, verifies uploaded asset count > 0, and ONLY THEN publishes with `--draft=false`.
// Step 2 will atomically activate this fixture alongside `.github/release.toml` `git_release_draft = true`.
pub(crate) const DRAFT_GATED_RELEASE_WORKFLOW_DIGEST: &str =
    "sha256:4fc3154ca0e1a49f21b4ccc9b2d63002ae5f0763903acb1ffeca8313d9d386da";
const RELEASE_IMAGES_WORKFLOW_DIGEST: &str =
    "sha256:0b8d2cc7ace0c6e9edf8e65337eeab66b0335af517242c6e156c8762fbf06dd7";
// Reviewed successor `.github/workflows/release-images.yml` for issue #2258:
// builds `linux/amd64` natively on `ubuntu-latest` and `linux/arm64` natively on
// `ubuntu-24.04-arm`, pushes each platform image by digest without QEMU, assembles
// the existing `-debian` (glibc) and `-alpine` (musl) OCI indexes via
// `docker buildx imagetools create`, and verifies anonymous GHCR pull + dual-arch
// manifest exposure.
const NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST: &str =
    "sha256:b131a41bc7fe9a7a7526001686f3e6567175d08b48e8f02c30819c008cb5fc4d";

pub fn catalog_source_paths() -> &'static [&'static str] {
    &[
        ".github/workflows/ci.yml",
        ".github/workflows/constitution-sync.yml",
        ".github/workflows/decapod-validate.yml",
        ".github/workflows/docs.yml",
        ".github/workflows/docs_sync.yml",
        ".github/workflows/release.yml",
        ".github/workflows/docs_autosync.yml",
        ".github/workflows/nix-flake.yml",
        ".github/workflows/security-audit.yml",
        "assets/tools/source_ci_profile.rs",
        "assets/tools/source_ci_custody.rs",
        "assets/tools/integration_custody.rs",
        "assets/tools/integration_shards.rs",
        "assets/tools/ci_event_context.rs",
        "assets/tools/source_ci_toolchain.rs",
        "assets/tools/source_ci_workflow_owned.rs",
        "src/decapod/core/release_metadata.rs",
    ]
}

/// Exact reviewed workflow definitions for this finite adapter. These constants
/// are updated only with a review of jobs, triggers, matrices, actions and source
/// predicates. A project declaration cannot override this compiled contract.
/// Integration must reconcile these after final workflow edits settle.
pub fn reviewed_workflow_digests() -> &'static [(&'static str, &'static str)] {
    &[
        (
            ".github/workflows/ci.yml",
            "sha256:8629c055f0aa3e8152367ec42ba2df3260dae0ce770ca9eb9903a5bc00763f65",
        ),
        (
            ".github/workflows/constitution-sync.yml",
            "sha256:e28cc76a8034d9945bbb14556ad668fdf3b2b047bdfb5c925cdefe2ee12b5d50",
        ),
        (
            ".github/workflows/decapod-validate.yml",
            "sha256:bef2a7526eb250a9baf6831bf17896000c53395ed533d3d8e3c43ca9fff21a00",
        ),
        (
            ".github/workflows/docs.yml",
            "sha256:8f3b4dac84e0181499335ae5960b7e98c7a26be2afd9e7260a3591e08a1dc6a3",
        ),
        (
            ".github/workflows/docs_autosync.yml",
            "sha256:22b8536d04e9a2c48978f156832ebc8cb1f69f2d5ecbdd6ddeb5eec43e380056",
        ),
        (
            ".github/workflows/docs_sync.yml",
            "sha256:152e9686c844bcf5c09a37c82b2b0a4baf645dd7f8594c0690dc20908407c2e9",
        ),
        (
            ".github/workflows/nix-flake.yml",
            "sha256:9c873a15df5cab5860e9ff6e68191db5654b11785253bb551e1e1c10c3e8ab5b",
        ),
        (
            ".github/workflows/release.yml",
            "sha256:6cb40c461a58e84aa507fad13fe328d91ecb49dfca36ce4759809691f11c9310",
        ),
        (
            ".github/workflows/security-audit.yml",
            "sha256:125928d5fe733bc080ac9a395a0c36275265a518bbeb8b9cb65d19b44a35fee0",
        ),
    ]
}

/// Reviewed next-hop transition digests admitted alongside `reviewed_workflow_digests()`
/// so a controller cut before a workflow rollout can still validate that single
/// reviewed transition without breaking concurrent PRs or lowering policy checks.
// Attempt-scoped custody artifacts (#2071) and bounded retries for pinned dependency downloads (#2064).
pub(crate) const ATTEMPT_SCOPED_WORKFLOW_DIGEST: &str =
    "sha256:2ea16ad0e9855497271c9ab589e72d785d2586986140d2c022faf268b77ae403";
// Wave-2 successor `.github/workflows/ci.yml` on current sharded master adding
// `--retry-all-errors` (#2064) and `-attempt-${{ github.run_attempt }}` across all
// 17 integration artifact references (#2071).
pub(crate) const ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2: &str =
    "sha256:22151b16eefd16772ef87708f1073cbbe722737ed3997ba45b8ce2ed3d7f7817";
// Reviewed next-hop `.github/workflows/ci.yml` for issue #2487:
// raises `musl-publication` `timeout-minutes` from 20 to 40 after v0.194.0
// compile-time growth while leaving every check, matrix, trigger, and
// custody upload step identical.
pub(crate) const MUSL_TIMEOUT_WORKFLOW_DIGEST: &str =
    "sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6";

// #2642 changes only the outer Docker lifecycle job timeout from 15 to 25 minutes.
pub(crate) const DOCKER_TIMEOUT_WORKFLOW_DIGEST: &str =
    "sha256:556fd659f9e3da7f18b83b82f2f38889545e72d937fcea28f647104be58548b1";

// #2916 stages one PR-only verdict on top of the unchanged #2642 source graph.
// See tests/fixtures/ci-pr-verdict-2916.yml. Activation follows controller release.
pub(crate) const PR_VERDICT_WORKFLOW_DIGEST: &str =
    "sha256:47adbf57a0f64fdaad966e66a9fd54bd67f233bb626c330851f85ba4084de365";

pub fn reviewed_next_hop_workflow_digests() -> &'static [(&'static str, &'static str)] {
    &[
        (
            ".github/workflows/ci.yml",
            "sha256:ba728f59ffa86f548c9d3946753994def1b220c411c38f7395ff2a83376fb115",
        ),
        (
            ".github/workflows/constitution-sync.yml",
            "sha256:cb7d387a6300b2193b6320c69c45a78e81947f8876e52faedfda0598f178f2d3",
        ),
        (
            ".github/workflows/ci.yml",
            source::SEPARATE_CONSUMER_WORKFLOW_DIGEST,
        ),
        // Attempt-scoped custody artifacts (#2071) and bounded retries for pinned dependency downloads (#2064).
        (".github/workflows/ci.yml", ATTEMPT_SCOPED_WORKFLOW_DIGEST),
        (
            ".github/workflows/ci.yml",
            ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2,
        ),
        // Increase musl-publication timeout-minutes from 20 to 40 (#2487).
        (".github/workflows/ci.yml", MUSL_TIMEOUT_WORKFLOW_DIGEST),
        (".github/workflows/ci.yml", DOCKER_TIMEOUT_WORKFLOW_DIGEST),
        (".github/workflows/ci.yml", PR_VERDICT_WORKFLOW_DIGEST),
        (
            ".github/workflows/docs.yml",
            "sha256:03c0add60a54485649b387151e9ec8a50c032fa5dcad05fb32d83a5d7a8677e2",
        ),
        // Scheduled documentation recovery projects drift from accepted master
        // and reports an exact matching PR or a patch for governed recovery.
        (
            ".github/workflows/docs_autosync.yml",
            "sha256:3350cbce1715f654898d0d49488a27dae5f1de3bc0d6e8dbf8b1f94bdddc67c3",
        ),
        // Prior docs_sync.yml digest before moving mandatory docs-build out of retired docs.yml (#2653, #2654).
        (
            ".github/workflows/docs_sync.yml",
            "sha256:c3953bd209b16656640984051555c61941a210fb7d9549419e79c6cd1a7f05fe",
        ),
        (
            ".github/workflows/release.yml",
            "sha256:849bb57ca0550650e7cd0300f7e7bcc52b8691363efb1c107ce12763242ff439",
        ),
        (RELEASE_WORKFLOW_PATH, SPLIT_RELEASE_WORKFLOW_DIGEST),
        (RELEASE_WORKFLOW_PATH, GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST),
        (
            RELEASE_WORKFLOW_PATH,
            GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V2,
        ),
        (
            RELEASE_WORKFLOW_PATH,
            GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3,
        ),
        (RELEASE_WORKFLOW_PATH, DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST),
        (RELEASE_WORKFLOW_PATH, RELEASE_CLI_PARITY_WORKFLOW_DIGEST),
        (RELEASE_WORKFLOW_PATH, DRAFT_GATED_RELEASE_WORKFLOW_DIGEST),
    ]
}

pub fn is_reviewed_workflow_digest(path: &str, expected: &str, actual: Option<&str>) -> bool {
    actual == Some(expected)
        || reviewed_next_hop_workflow_digests()
            .iter()
            .any(|(next_path, next_digest)| *next_path == path && actual == Some(*next_digest))
}

/// Exact helper bytes compiled into the reviewed finite execution adapter.
/// Tests reuse the same manifest; provider output never defines this authority.
pub fn definition_files() -> Vec<(&'static str, &'static [u8])> {
    let mut files = vec![
        (
            "assets/tools/source_ci_profile.rs",
            include_bytes!("../../../assets/tools/source_ci_profile.rs").as_slice(),
        ),
        (
            "assets/tools/integration_shards.rs",
            include_bytes!("../../../assets/tools/integration_shards.rs").as_slice(),
        ),
        (
            "assets/tools/source_ci_custody.rs",
            include_bytes!("../../../assets/tools/source_ci_custody.rs").as_slice(),
        ),
        (
            "assets/tools/integration_custody.rs",
            include_bytes!("../../../assets/tools/integration_custody.rs").as_slice(),
        ),
        (
            "assets/tools/ci_event_context.rs",
            include_bytes!("../../../assets/tools/ci_event_context.rs").as_slice(),
        ),
        (
            "assets/tools/source_ci_toolchain.rs",
            include_bytes!("../../../assets/tools/source_ci_toolchain.rs").as_slice(),
        ),
        (
            "assets/tools/source_ci_workflow_owned.rs",
            include_bytes!("../../../assets/tools/source_ci_workflow_owned.rs").as_slice(),
        ),
    ];
    files.extend(source::workflow_owned::SOURCES.iter().copied());
    files
}

/// Independently reviewed carrier bytes. These execute before/after measured
/// checks and therefore remain controller authority, even when H changes its
/// source helpers. Unknown sibling actions/scripts are not implicitly admitted.
pub fn carrier_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        (
            ".github/actions/ci-context/action.yml",
            include_bytes!("../../../.github/actions/ci-context/action.yml").as_slice(),
        ),
        (
            ".github/actions/docs-drift/action.yml",
            include_bytes!("../../../.github/actions/docs-drift/action.yml").as_slice(),
        ),
        (
            ".github/actions/install-lld/action.yml",
            include_bytes!("../../../.github/actions/install-lld/action.yml").as_slice(),
        ),
        (
            ".github/actions/setup-release-proof/action.yml",
            include_bytes!("../../../.github/actions/setup-release-proof/action.yml").as_slice(),
        ),
        (
            ".github/actions/source-ci-profile/action.yml",
            include_bytes!("../../../.github/actions/source-ci-profile/action.yml").as_slice(),
        ),
        (
            ".github/actions/validation-checkout/action.yml",
            include_bytes!("../../../.github/actions/validation-checkout/action.yml").as_slice(),
        ),
        (
            ".github/scripts/install-release-dist.sh",
            include_bytes!("../../../.github/scripts/install-release-dist.sh").as_slice(),
        ),
        (
            ".github/scripts/preflight-release.py",
            include_bytes!("../../../.github/scripts/preflight-release.py").as_slice(),
        ),
        (
            ".github/scripts/release-build.sh",
            include_bytes!("../../../.github/scripts/release-build.sh").as_slice(),
        ),
        (
            ".github/scripts/release-plan.sh",
            include_bytes!("../../../.github/scripts/release-plan.sh").as_slice(),
        ),
        (
            ".github/scripts/release-tool-versions.py",
            include_bytes!("../../../.github/scripts/release-tool-versions.py").as_slice(),
        ),
        (
            "assets/tools/ci_event_context.rs",
            include_bytes!("../../../assets/tools/ci_event_context.rs").as_slice(),
        ),
    ]
}

/// Captured only from the accepted target's immutable Git objects. This type is
/// deliberately not Deserialize: a candidate or receipt cannot select authority.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AcceptedExecutor {
    revision: String,
    tree: String,
    profile_digest: String,
    files: SourceInventory,
}
impl AcceptedExecutor {
    pub fn from_captured(
        revision: String,
        tree: String,
        files: SourceInventory,
    ) -> Result<Self, PlanningFailure> {
        let oid = |v: &str| {
            v.len() == 40
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if !oid(&revision) || !oid(&tree) {
            return Err(PlanningFailure::InvalidPlan(
                "invalid accepted executor identity".into(),
            ));
        }
        let expected: BTreeMap<_, _> = definition_files()
            .into_iter()
            .map(|(path, bytes)| (path.to_string(), bytes_digest(bytes)))
            .collect();
        if files.files != expected {
            return Err(PlanningFailure::ControllerContractUnsupported(
                "accepted executor closure".into(),
            ));
        }
        Ok(Self {
            revision,
            tree,
            files,
            profile_digest: source::custody::profile_digest()
                .map_err(|e| PlanningFailure::InvalidPlan(e.to_string()))?,
        })
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn tree(&self) -> &str {
        &self.tree
    }
    pub fn profile_digest(&self) -> &str {
        &self.profile_digest
    }
}

fn bytes_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProfileDeclaration {
    pub id: String,
    /// Explicitly reviewed complete CI workflow/action/helper definition inventory.
    /// Do not include config.toml, which contains this declaration itself.
    pub reviewed_sources_digest: String,
}

/// Independently discover ALL source CI definitions (all providers, including
/// non-PR workflows), local actions, and their policy/selection helpers. Missing,
/// newly added or changed source files differ from the reviewed declaration.
/// This type is deliberately not Deserialize: no receipt supplies source coverage.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SourceInventory {
    pub files: BTreeMap<String, String>,
}
impl SourceInventory {
    pub(crate) fn consumer_proof(&self) -> source::ConsumerProof {
        let digest = self
            .files
            .get(".github/workflows/ci.yml")
            .map(String::as_str);
        if matches!(
            digest,
            Some(
                ATTEMPT_SCOPED_WORKFLOW_DIGEST
                    | ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2
                    | MUSL_TIMEOUT_WORKFLOW_DIGEST
                    | DOCKER_TIMEOUT_WORKFLOW_DIGEST
                    | PR_VERDICT_WORKFLOW_DIGEST
            )
        ) {
            source::ConsumerProof::Separate
        } else {
            source::ConsumerProof::for_workflow(digest)
        }
    }

    // The tag-only image workflow is supported only with the matching archive definition.
    pub(crate) fn validate_release_workflow_pair(&self) -> Result<(), PlanningFailure> {
        let split_release = matches!(
            self.files.get(RELEASE_WORKFLOW_PATH).map(String::as_str),
            Some(
                SPLIT_RELEASE_WORKFLOW_DIGEST
                    | GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST
                    | GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V2
                    | GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3
                    | DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST
                    | RELEASE_CLI_PARITY_WORKFLOW_DIGEST
                    | DRAFT_GATED_RELEASE_WORKFLOW_DIGEST
            )
        );
        let release_images = self
            .files
            .get(RELEASE_IMAGES_WORKFLOW_PATH)
            .map(String::as_str);
        match (split_release, release_images) {
            (false, None)
            | (
                true,
                Some(RELEASE_IMAGES_WORKFLOW_DIGEST | NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST),
            ) => Ok(()),
            (true, None) => Err(PlanningFailure::MissingSource(
                RELEASE_IMAGES_WORKFLOW_PATH.into(),
            )),
            _ => Err(PlanningFailure::ControllerContractUnsupported(
                RELEASE_IMAGES_WORKFLOW_PATH.into(),
            )),
        }
    }

    // Standalone non-PR cascade workflows are admitted only at their exact reviewed digests.
    pub(crate) fn validate_cascade_workflows(&self) -> Result<(), PlanningFailure> {
        for (path, expected) in [
            (
                EMIT_RELEASE_CASCADE_WORKFLOW_PATH,
                EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST,
            ),
            (
                CASCADE_UPGRADE_WORKFLOW_PATH,
                CASCADE_UPGRADE_WORKFLOW_DIGEST,
            ),
        ] {
            if let Some(actual) = self.files.get(path).map(String::as_str)
                && actual != expected
            {
                return Err(PlanningFailure::ControllerContractUnsupported(path.into()));
            }
        }
        Ok(())
    }

    pub fn digest(&self) -> Result<String, PlanningFailure> {
        hash(self)
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum InvocationRole {
    SourceCheck,
    /// Explicit govern project-check, never the outer full-readiness validator.
    ProjectPrerequisites,
    DerivedRelease,
    CandidateBuild,
    FullValidator,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Obligation {
    pub key: CheckKey,
    pub kind: CheckKind,
    pub role: InvocationRole,
    pub definition_digest: String,
}

/// A real exclusion independently evaluated by the shared source planner from
/// current base-to-head changed paths. It is not a provider's skipped result.
/// Rebuilding the catalog at the final boundary re-proves every exclusion.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProvenExclusion {
    pub key: CheckKey,
    pub rule: String,
}

/// Governed execution intent, never an execution receipt. This finite source
/// profile cannot turn a real build/test into a simulation by caller choice.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageDispositionKind {
    Real,
    Mocked,
    NonApplicable,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StageDisposition {
    pub stage: String,
    pub key: Option<CheckKey>,
    pub disposition: StageDispositionKind,
    pub policy: String,
    pub reason: String,
    pub evidence_scope: String,
}
fn source_stage_dispositions(
    obligations: &[Obligation],
    exclusions: &[ProvenExclusion],
) -> Vec<StageDisposition> {
    let mut result: Vec<_> = obligations.iter().map(|row| StageDisposition {
        stage: row.key.profile.clone(), key: Some(row.key.clone()),
        disposition: StageDispositionKind::Real, policy: "decapod.source-pr-scope.v1".into(),
        reason: "Applicable actual PR source check or candidate build; real execution remains mandatory".into(),
        evidence_scope: "authenticated_execution_required".into(),
    }).chain(exclusions.iter().map(|row| StageDisposition {
        stage: row.key.profile.clone(), key: Some(row.key.clone()),
        disposition: StageDispositionKind::NonApplicable, policy: row.rule.clone(),
        reason: "Independently recomputed source applicability predicate is false".into(),
        evidence_scope: "source_predicate_exclusion_only".into(),
    })).collect();
    result.push(StageDisposition {
        stage: "github-pull-request-ci".into(), key: None,
        disposition: StageDispositionKind::NonApplicable,
        policy: "decapod.buildkite-only-preflight.v1".into(),
        reason: "Ordinary GitHub pull-request CI remains independent; preflight requires the complete Buildkite source contract instead".into(),
        evidence_scope: "no_github_actions_execution_or_assurance_claim".into(),
    });
    result.push(StageDisposition {
        stage: "derived-release-packaging".into(), key: None,
        disposition: StageDispositionKind::NonApplicable, policy: "decapod.source-pr-scope.v1".into(),
        reason: "Predictive release-only packaging is outside the actual source PR suite; issue #1399 remains unresolved".into(),
        evidence_scope: "no_release_packaging_assurance".into(),
    });
    for stage in ["publish", "deploy"] {
        result.push(StageDisposition {
            stage: stage.into(), key: None, disposition: StageDispositionKind::Mocked,
            policy: "decapod.source-pr-no-publication-side-effects.v1".into(),
            reason: "Validation may simulate publication/deployment intent; it does not perform these side effects".into(),
            evidence_scope: "simulation_only_no_execution_or_assurance_claim".into(),
        });
    }
    result
}

#[derive(Debug, Clone, Serialize)]
pub struct RequiredCatalog {
    profile_id: String,
    obligations: Vec<Obligation>,
    exclusions: Vec<ProvenExclusion>,
    stage_dispositions: Vec<StageDisposition>,
    facts: ApplicabilityFacts,
    source_inventory_digest: String,
}

impl RequiredCatalog {
    pub(crate) fn repository_local(
        obligations: Vec<Obligation>,
        stage_dispositions: Vec<StageDisposition>,
        facts: ApplicabilityFacts,
        source_inventory_digest: String,
    ) -> Self {
        Self {
            profile_id: super::repository_profile::REQUIRED_PROFILE.into(),
            obligations,
            exclusions: Vec::new(),
            stage_dispositions,
            facts,
            source_inventory_digest,
        }
    }
    pub fn obligations(&self) -> &[Obligation] {
        &self.obligations
    }
    pub fn exclusions(&self) -> &[ProvenExclusion] {
        &self.exclusions
    }
    pub fn stage_dispositions(&self) -> &[StageDisposition] {
        &self.stage_dispositions
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ExecutionBinding {
    pub role: InvocationRole,
    /// The adapter was reviewed against this exact independent source obligation.
    pub definition_digest: String,
    pub invocation_digest: String,
    pub toolchain_digest: String,
    pub executor: Provider,
    pub dependencies: Vec<Dependency>,
}

/// Selected before dispatch, independently of provider results. False means
/// native equivalent execution for EVERY applicable obligation, never no proof.
/// True mode executes the complete source contract on Buildkite. Ordinary
/// GitHub pull-request CI remains independent and is not preflight evidence.
#[derive(Debug, Clone, Serialize)]
pub struct ExecutionPolicy {
    pub buildkite_preflights: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub github_actions_preflights: bool,
    pub executors: BTreeMap<CheckKey, Provider>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningFailure {
    MissingProfile,
    UnknownProfile(String),
    SourceContractChanged,
    ControllerContractUnsupported(String),
    MissingSource(String),
    UnsupportedSource(String),
    InvalidFacts,
    InvalidReleaseProfile,
    EmptyCatalog,
    DuplicateObligation(CheckKey),
    MissingBinding(CheckKey),
    ExtraBinding(CheckKey),
    InvalidBinding(CheckKey),
    InvalidPlan(String),
    Serialization,
}

impl std::fmt::Display for PlanningFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingProfile => write!(
                f,
                "MISSING_PROOF_PROFILE: agent must configure the project build/test/CI contract and declare proof.required_profile in .decapod/config.toml after reviewing complete coverage; checkpoint and rerun decapod validate to execute configured build prerequisites and proof"
            ),
            Self::UnknownProfile(id) => write!(
                f,
                "UNKNOWN_PROOF_PROFILE: {id}; implement and review its complete source/release adapter"
            ),
            Self::SourceContractChanged => write!(
                f,
                "PROOF_PROFILE_RECONCILIATION_REQUIRED: source inventory differs from the reviewed declaration or the source adapter requires reconciliation; review complete inventory and adapters before explicitly updating the declaration"
            ),
            Self::ControllerContractUnsupported(path) => write!(
                f,
                "CONTROLLER_CONTRACT_UNSUPPORTED: controller does not support this reviewed source contract at {path}; the declaration matches the discovered inventory, but compiled workflow/helper bytes differ. Rerunning the same controller, repinning configuration or running a manual build cannot resolve this blocker. Use an independently supported controller for this exact contract; preserve the blocker if none is available"
            ),
            Self::MissingBinding(key) => write!(
                f,
                "MISSING_REQUIRED_PROOF_ADAPTER: {key:?}; agent must implement or configure the reviewed equivalent execution within the governed scope, then rerun decapod validate; do not skip the obligation or substitute a manual-build claim"
            ),
            Self::MissingSource(path) => write!(
                f,
                "MISSING_PROOF_SOURCE: {path}; agent must restore or reconcile the required build/test/CI source contract, then checkpoint and rerun decapod validate; never add placeholder successful checks"
            ),
            Self::UnsupportedSource(path) => write!(
                f,
                "UNSUPPORTED_SOURCE_CONTRACT: {path}; the selected profile cannot prove this source inventory"
            ),
            Self::InvalidPlan(detail) => write!(f, "PROOF_PROFILE_INVALID: {detail}"),
            other => write!(f, "PROOF_PROFILE_INVALID: {other:?}"),
        }
    }
}
impl std::error::Error for PlanningFailure {}

fn hash(value: &impl Serialize) -> Result<String, PlanningFailure> {
    evidence::digest(value).map_err(|_| PlanningFailure::Serialization)
}
impl ExecutionPolicy {
    pub(crate) fn uses_remote_preflight(&self) -> bool {
        self.buildkite_preflights || self.github_actions_preflights
    }
}

pub(crate) fn valid_digest(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|d| {
        d.len() == 64
            && d.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}
fn matrix(job: &str, value: Option<&str>) -> Result<BTreeMap<String, String>, PlanningFailure> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    let axis = match job {
        "musl-publication" | "test" => "target",
        "state-commit-golden-vectors" => "os",
        "test-integration" | "test-core" | "test-cli" => "shard",
        _ => return Err(PlanningFailure::SourceContractChanged),
    };
    let mut axes: BTreeMap<String, String> = [(axis.into(), value.into())].into();
    if job == "musl-publication" {
        // Preserve the source include matrix, not an independent cross product.
        let execution = match value {
            "x86_64-unknown-linux-musl" => "native",
            "aarch64-unknown-linux-musl" => "QEMU user-mode",
            _ => return Err(PlanningFailure::SourceContractChanged),
        };
        axes.insert("execution".into(), execution.into());
    }
    Ok(axes)
}

fn key(workflow: &str, job: &str, matrix: BTreeMap<String, String>, detail: &str) -> CheckKey {
    CheckKey {
        provider: Provider::Buildkite,
        workflow: format!(".github/workflows/{workflow}"),
        job: job.into(),
        matrix,
        // Distinguish substantive subchecks without changing actual job/matrix IDs.
        profile: format!("{REQUIRED_PROFILE}/{detail}"),
    }
}

/// Compatibility wrapper. Release configuration cannot add packaging obligations
/// to the default core source-PR readiness scope.
pub fn required_catalog(
    declaration: Option<&ProfileDeclaration>,
    discovered: &SourceInventory,
    facts: &ApplicabilityFacts,
    _release: &ReleaseProfile,
) -> Result<RequiredCatalog, PlanningFailure> {
    required_source_catalog(declaration, discovered, facts)
}

/// Complete actual source suite and candidate build, remotely proven by Buildkite.
/// Release-only packaging is an explicit non-applicable disposition, not proof.
pub fn required_source_catalog(
    declaration: Option<&ProfileDeclaration>,
    discovered: &SourceInventory,
    facts: &ApplicabilityFacts,
) -> Result<RequiredCatalog, PlanningFailure> {
    required_source_catalog_with_executor(declaration, discovered, facts, None)
}

/// The same finite graph, with R authority separated from candidate H inputs.
/// The authenticated provider importer executes the independently pinned carrier;
/// it is a trusted compiler boundary, not a cryptographic compiler attestation.
pub fn required_source_catalog_with_executor(
    declaration: Option<&ProfileDeclaration>,
    discovered: &SourceInventory,
    facts: &ApplicabilityFacts,
    executor: Option<&AcceptedExecutor>,
) -> Result<RequiredCatalog, PlanningFailure> {
    required_source_catalog_for_provider(
        declaration,
        discovered,
        facts,
        executor,
        Provider::Buildkite,
    )
}

pub(crate) fn required_source_catalog_for_provider(
    declaration: Option<&ProfileDeclaration>,
    discovered: &SourceInventory,
    facts: &ApplicabilityFacts,
    executor: Option<&AcceptedExecutor>,
    provider: Provider,
) -> Result<RequiredCatalog, PlanningFailure> {
    if !matches!(provider, Provider::Buildkite | Provider::GithubActions) {
        return Err(PlanningFailure::InvalidPlan(
            "unsupported source CI carrier".into(),
        ));
    }
    let declaration = declaration.ok_or(PlanningFailure::MissingProfile)?;
    if declaration.id != REQUIRED_PROFILE {
        return Err(PlanningFailure::UnknownProfile(declaration.id.clone()));
    }
    if facts.event != "pull_request"
        || facts.target_branch.trim().is_empty()
        || facts
            .changed_paths
            .iter()
            .any(|p| source::parse_paths(p.as_bytes()).is_err())
    {
        return Err(PlanningFailure::InvalidFacts);
    }
    // The caller's discovery includes unknown/new providers, so equality detects
    // additions as well as altered/deleted workflows. Never regenerate this pin.
    if discovered.files.is_empty()
        || discovered.files.keys().any(|p| p == ".decapod/config.toml")
        || discovered
            .files
            .values()
            .any(|digest| !valid_digest(digest))
        || discovered.digest()? != declaration.reviewed_sources_digest
    {
        return Err(PlanningFailure::SourceContractChanged);
    }
    for path in catalog_source_paths() {
        if !discovered.files.contains_key(*path) {
            return Err(PlanningFailure::MissingSource((*path).into()));
        }
    }
    discovered.validate_release_workflow_pair()?;
    discovered.validate_cascade_workflows()?;
    // This finite profile has no interpreter for a new source workflow or native
    // Buildkite pipeline. A changed review pin cannot add semantics by itself.
    for path in discovered.files.keys() {
        if (path.starts_with(".github/workflows/")
            && !catalog_source_paths().contains(&path.as_str())
            && path != RELEASE_IMAGES_WORKFLOW_PATH
            && path != EMIT_RELEASE_CASCADE_WORKFLOW_PATH
            && path != CASCADE_UPGRADE_WORKFLOW_PATH)
            || path.starts_with(".buildkite/")
            || path.starts_with(".circleci/")
            || path.starts_with(".gitlab/")
            || path.starts_with(".woodpecker/")
            || path.starts_with(".azure-pipelines/")
            || [
                ".buildkite.yml",
                ".buildkite.yaml",
                ".travis.yml",
                "bitbucket-pipelines.yml",
                "appveyor.yml",
                ".gitlab-ci.yml",
                ".gitlab-ci.yaml",
                "azure-pipelines.yml",
                "azure-pipelines.yaml",
                "Jenkinsfile",
                ".drone.yml",
                ".drone.yaml",
                ".woodpecker.yml",
                ".woodpecker.yaml",
            ]
            .contains(&path.as_str())
        {
            return Err(PlanningFailure::UnsupportedSource(path.clone()));
        }
    }
    for (path, expected) in reviewed_workflow_digests() {
        if !is_reviewed_workflow_digest(
            path,
            expected,
            discovered.files.get(*path).map(String::as_str),
        ) {
            return Err(PlanningFailure::ControllerContractUnsupported(
                (*path).into(),
            ));
        }
    }
    let carrier = carrier_files();
    for (path, compiled) in &carrier {
        let actual = discovered.files.get(*path).map(String::as_str);
        // Release the controller before activating the reviewed Rustup retry.
        let reviewed_shared_rustup = provider == Provider::GithubActions
            && *path == ".github/actions/source-ci-profile/action.yml"
            && actual
                == Some("sha256:8f42f7cdafc4c31ee56215273e1cdd82db5cf9bc711994553873d6b498ebfa87");
        // Release the controller before activating the reviewed stock macOS Bash 3.2
        // carrier rejection-path fix (#2314, reviewed revision d78561dde) or its Wave-2
        // composition with the active Rustup retry action (#2241 + #2314).
        let reviewed_bash32_carrier = provider == Provider::GithubActions
            && *path == ".github/actions/source-ci-profile/action.yml"
            && matches!(
                actual,
                Some(
                    "sha256:d74a1f059af3e76cd69ab98b1aa45e00edec45162811df63c663797d2ab57c5b"
                        | "sha256:122c35534209c7fcd1383823bbfe09e700e00926f6d9d5516ab6ad26d8897da8"
                )
            );
        if actual != Some(bytes_digest(compiled).as_str())
            && !reviewed_shared_rustup
            && !reviewed_bash32_carrier
        {
            return Err(PlanningFailure::ControllerContractUnsupported(
                (*path).into(),
            ));
        }
    }
    for path in discovered.files.keys() {
        if (path.starts_with(".github/actions/") || path.starts_with(".github/scripts/"))
            && !carrier.iter().any(|(known, _)| *known == path)
        {
            return Err(PlanningFailure::UnsupportedSource(path.clone()));
        }
    }
    let authority = executor.map(|r| &r.files).unwrap_or(discovered);
    for (path, compiled) in definition_files() {
        if authority.files.get(path) != Some(&bytes_digest(compiled)) {
            return Err(PlanningFailure::ControllerContractUnsupported(path.into()));
        }
    }
    // H remains fully captured and independently reviewed. R is additionally
    // bound into every obligation and the final recomputed policy identity.
    let source_digest = if let Some(executor) = executor {
        hash(&(discovered.digest()?, executor))?
    } else {
        discovered.digest()?
    };
    let paths: Vec<_> = facts.changed_paths.iter().cloned().collect();
    let mut obligations = Vec::new();
    let mut exclusions = Vec::new();
    for job in source::inventory_with_consumer_proof(&paths, false, discovered.consumer_proof()) {
        let mut members = job.checks.clone();
        if members.is_empty() {
            members.push("workflow-owned");
        }
        for id in members {
            let key = key(job.workflow, job.job, matrix(job.job, job.matrix)?, id);
            let (applicable, definition) = if id == "workflow-owned" {
                (
                    job.applicable,
                    serde_json::json!({"workflow_owned": true, "job": job.job}),
                )
            } else {
                let check =
                    source::find_check(id).map_err(|_| PlanningFailure::InvalidPlan(id.into()))?;
                let commands = source::commands(check, &paths)
                    .map_err(|_| PlanningFailure::InvalidPlan(id.into()))?;
                (
                    job.applicable && source::selected(check, &paths, false),
                    serde_json::json!({
                        "id": id, "platform": check.platform.name(), "capabilities": check.capabilities,
                        "commands": commands.iter().map(source::invocation_json).collect::<Vec<_>>(),
                    }),
                )
            };
            // Preserve every applicable logical check and matrix instance once.
            // The accepted preflight carrier places the same graph on one provider.
            let mut provider_key = key;
            provider_key.provider = provider;
            if !applicable {
                exclusions.push(ProvenExclusion {
                    key: provider_key,
                    rule: format!("{}:{id}:selected=false", source::SCHEMA),
                });
                continue;
            }
            let role = if matches!(id, "workflow-owned" | "health" | "standalone-validation")
                && matches!(job.job, "health" | "validate")
            {
                InvocationRole::ProjectPrerequisites
            } else {
                InvocationRole::SourceCheck
            };
            obligations.push(Obligation {
                definition_digest: hash(&(&source_digest, &provider_key, &definition, &role))?,
                key: provider_key,
                kind: CheckKind::SourceCi,
                role,
            });
        }
    }
    let mut key = key(
        "ci.yml",
        "candidate-build",
        BTreeMap::new(),
        "fresh-candidate-build",
    );
    key.provider = provider;
    obligations.push(Obligation {
        definition_digest: hash(&(&source_digest, &key, "actual artifact required"))?,
        key,
        kind: CheckKind::CandidateBuild,
        role: InvocationRole::CandidateBuild,
    });
    obligations.sort_by(|a, b| a.key.cmp(&b.key));
    exclusions.sort_by(|a, b| a.key.cmp(&b.key));
    let mut seen = BTreeSet::new();
    for key in obligations
        .iter()
        .map(|o| &o.key)
        .chain(exclusions.iter().map(|e| &e.key))
    {
        if !seen.insert(key) {
            return Err(PlanningFailure::DuplicateObligation(key.clone()));
        }
    }
    let stage_dispositions = source_stage_dispositions(&obligations, &exclusions);
    let source_inventory_digest = hash(&(
        &source_digest,
        &obligations,
        &exclusions,
        &stage_dispositions,
        facts,
        "decapod.source-pr-scope.v1",
    ))?;
    Ok(RequiredCatalog {
        profile_id: REQUIRED_PROFILE.into(),
        obligations,
        exclusions,
        stage_dispositions,
        facts: facts.clone(),
        source_inventory_digest,
    })
}

#[derive(Debug, Clone)]
pub struct CompiledProfile {
    plan: ExpectedPlan,
    facts: ApplicabilityFacts,
    exclusions: Vec<ProvenExclusion>,
    configuration_digest: String,
    compiled_identity: MaterialIdentity,
    governance_policy_digest: String,
    provider_prerequisites_required: bool,
}
impl CompiledProfile {
    pub fn plan(&self) -> &ExpectedPlan {
        &self.plan
    }
    pub fn facts(&self) -> &ApplicabilityFacts {
        &self.facts
    }
    pub fn exclusions(&self) -> &[ProvenExclusion] {
        &self.exclusions
    }
}

/// Bind reviewed native Invocation::digest/toolchain_digest or authenticated
/// provider execution definitions. Bindings never choose expected coverage.
pub fn compile_plan(
    catalog: RequiredCatalog,
    policy: &ExecutionPolicy,
    bindings: &BTreeMap<CheckKey, ExecutionBinding>,
    current: &MaterialIdentity,
    governance_policy_digest: &str,
) -> Result<CompiledProfile, PlanningFailure> {
    let configuration_digest = current.configuration_digest.as_str();
    if policy.buildkite_preflights && policy.github_actions_preflights {
        return Err(PlanningFailure::InvalidPlan(
            "conflicting remote preflight providers".into(),
        ));
    }
    if catalog.obligations.is_empty() {
        return Err(PlanningFailure::EmptyCatalog);
    }
    if !valid_digest(configuration_digest) || !valid_digest(governance_policy_digest) {
        return Err(PlanningFailure::InvalidPlan(
            "missing configuration/governance policy identity".into(),
        ));
    }
    let expected: BTreeSet<_> = catalog.obligations.iter().map(|o| o.key.clone()).collect();
    for key in bindings.keys().chain(policy.executors.keys()) {
        if !expected.contains(key) {
            return Err(PlanningFailure::ExtraBinding(key.clone()));
        }
    }
    let mut checks = Vec::new();
    for obligation in &catalog.obligations {
        let binding = bindings
            .get(&obligation.key)
            .ok_or_else(|| PlanningFailure::MissingBinding(obligation.key.clone()))?;
        let executor = policy
            .executors
            .get(&obligation.key)
            .ok_or_else(|| PlanningFailure::MissingBinding(obligation.key.clone()))?;
        if binding.role == InvocationRole::FullValidator
            || binding.role != obligation.role
            || binding.definition_digest != obligation.definition_digest
            || binding.executor != *executor
            || (!policy.uses_remote_preflight() && *executor != Provider::Native)
            || (policy.github_actions_preflights
                && (*executor != Provider::GithubActions
                    || obligation.key.provider != Provider::GithubActions))
            || (policy.buildkite_preflights
                && matches!(
                    obligation.kind,
                    CheckKind::SourceCi | CheckKind::CandidateBuild
                )
                && *executor != obligation.key.provider)
            || !valid_digest(&binding.invocation_digest)
            || !valid_digest(&binding.toolchain_digest)
        {
            return Err(PlanningFailure::InvalidBinding(obligation.key.clone()));
        }
        checks.push(ExpectedCheck {
            key: obligation.key.clone(),
            kind: obligation.kind,
            definition_digest: obligation.definition_digest.clone(),
            invocation_digest: binding.invocation_digest.clone(),
            toolchain_digest: binding.toolchain_digest.clone(),
            executor: *executor,
            dependencies: binding.dependencies.clone(),
            requirement: Requirement::Execute,
        });
    }
    let required_provider = if policy.github_actions_preflights {
        Provider::GithubActions
    } else {
        Provider::Buildkite
    };
    let provider_prerequisites_required = policy.uses_remote_preflight()
        && catalog.obligations.iter().any(|row| {
            row.role == InvocationRole::ProjectPrerequisites
                && row.kind == CheckKind::SourceCi
                && row.key.provider == required_provider
        });
    let executors: Vec<_> = policy.executors.iter().collect();
    let plan = ExpectedPlan {
        schema_version: evidence::SCHEMA_VERSION.into(),
        policy_digest: hash(&(
            &catalog.profile_id,
            configuration_digest,
            governance_policy_digest,
            policy.uses_remote_preflight(),
            executors,
        ))?,
        source_inventory_digest: catalog.source_inventory_digest,
        buildkite_enabled: policy.buildkite_preflights,
        checks,
    };
    // Use the existing verifier as the plan validator, removing only the expected
    // missing-result diagnostics. Never manufacture successful proof results.
    let identity = current.clone();
    let empty = SuiteEvidence {
        schema_version: evidence::SCHEMA_VERSION.into(),
        expected_plan_digest: plan.digest().map_err(|_| PlanningFailure::Serialization)?,
        before: identity.clone(),
        after: identity.clone(),
        facts: catalog.facts.clone(),
        results: Vec::new(),
    };
    let invalid: Vec<_> = evidence::verify(&plan, &identity, &catalog.facts, &empty)
        .failures
        .into_iter()
        .filter(|f| !matches!(f, evidence::Failure::Missing(_)))
        .collect();
    if !invalid.is_empty() {
        return Err(PlanningFailure::InvalidPlan(format!("{invalid:?}")));
    }
    Ok(CompiledProfile {
        plan,
        facts: catalog.facts,
        exclusions: catalog.exclusions,
        configuration_digest: configuration_digest.into(),
        compiled_identity: current.clone(),
        governance_policy_digest: governance_policy_digest.into(),
        provider_prerequisites_required,
    })
}

/// Internal prerequisite result or provider obligation. Never full readiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectPrerequisites {
    Passed,
    Failed,
    /// No local suite ran. The full Buildkite source plan must include and
    /// authenticate its actual project-check rows before readiness can pass.
    ProviderRequired,
}
impl ProjectPrerequisites {
    pub fn readiness_verdict(self) -> Verdict {
        Verdict::NotReady
    }
}

#[derive(Debug, Clone)]
pub struct PublicationState {
    pub identity: MaterialIdentity,
    pub governance_policy_digest: String,
    pub governance_worktree_digest: String,
    pub governance_index_digest: String,
    pub governance_commit_digest: String,
    /// Fresh Git status inventory, excluding only ordinary ignored runtime data.
    pub uncommitted_paths: BTreeSet<String>,
}

/// Fresh authenticated target query supplied by the provider adapter, not read
/// from the evidence. Query again at finish/publication, with this invocation ID.
#[derive(Debug, Clone)]
pub struct TargetObservation {
    pub invocation_id: String,
    pub repository: String,
    pub branch: String,
    pub revision: String,
}

#[derive(Debug, Clone)]
pub struct FrozenReadiness {
    invocation_id: String,
    identity: MaterialIdentity,
    governance_digest: String,
    plan_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleFailure {
    PrerequisitesFailed,
    DirtyPublication,
    StaleBase,
    StalePolicy,
    StaleCandidate,
    PendingEvidence,
    ProviderFailure(String),
    Evidence(Vec<evidence::Failure>),
    InvalidInvocation,
}

fn stable_state(
    profile: &CompiledProfile,
    state: &PublicationState,
) -> Result<(), LifecycleFailure> {
    if !state.uncommitted_paths.is_empty()
        || !valid_digest(&state.governance_commit_digest)
        || state.governance_worktree_digest != state.governance_commit_digest
        || state.governance_index_digest != state.governance_commit_digest
    {
        return Err(LifecycleFailure::DirtyPublication);
    }
    if state.identity != profile.compiled_identity {
        return Err(LifecycleFailure::StaleCandidate);
    }
    if state.identity.configuration_digest != profile.configuration_digest
        || state.governance_policy_digest != profile.governance_policy_digest
    {
        return Err(LifecycleFailure::StalePolicy);
    }
    Ok(())
}
fn target_matches(id: &str, identity: &MaterialIdentity, target: &TargetObservation) -> bool {
    target.invocation_id == id
        && target.repository == identity.repository
        && target.branch == identity.base_branch
        && target.revision == identity.accepted_base_revision
}

pub fn freeze(
    invocation_id: &str,
    prerequisites: ProjectPrerequisites,
    profile: &CompiledProfile,
    state: &PublicationState,
    target: &TargetObservation,
) -> Result<FrozenReadiness, LifecycleFailure> {
    if invocation_id.trim().is_empty() {
        return Err(LifecycleFailure::InvalidInvocation);
    }
    if prerequisites != ProjectPrerequisites::Passed
        && !(prerequisites == ProjectPrerequisites::ProviderRequired
            && profile.provider_prerequisites_required)
    {
        return Err(LifecycleFailure::PrerequisitesFailed);
    }
    stable_state(profile, state)?;
    if !target_matches(invocation_id, &state.identity, target) {
        return Err(LifecycleFailure::StaleBase);
    }
    Ok(FrozenReadiness {
        invocation_id: invocation_id.into(),
        identity: state.identity.clone(),
        governance_digest: state.governance_commit_digest.clone(),
        plan_digest: profile
            .plan
            .digest()
            .map_err(|_| LifecycleFailure::StalePolicy)?,
    })
}

/// Complete is allowed only after native.failure==None or authenticated provider
/// terminal/custody checks. Unavailable/unsupported adapters remain explicit.
pub enum ProviderOutcome<'a> {
    Pending,
    Failed(&'a str),
    Complete(&'a SuiteEvidence),
}

/// Rebuild `current_profile` independently from current files/facts, recapture
/// current state, and freshly query the target before calling. Persist the final
/// evidence in ignored runtime/external storage; this function never writes R/H.
pub fn finish(
    frozen: &FrozenReadiness,
    current_profile: &CompiledProfile,
    current: &PublicationState,
    current_target: &TargetObservation,
    outcome: ProviderOutcome<'_>,
) -> Result<Verdict, LifecycleFailure> {
    stable_state(current_profile, current)?;
    if !target_matches(&frozen.invocation_id, &current.identity, current_target) {
        return Err(LifecycleFailure::StaleBase);
    }
    if current.identity != frozen.identity
        || current.governance_commit_digest != frozen.governance_digest
    {
        return Err(LifecycleFailure::StaleCandidate);
    }
    if current_profile.plan.digest().ok().as_ref() != Some(&frozen.plan_digest) {
        return Err(LifecycleFailure::StalePolicy);
    }
    let evidence = match outcome {
        ProviderOutcome::Pending => return Err(LifecycleFailure::PendingEvidence),
        ProviderOutcome::Failed(error) => {
            return Err(LifecycleFailure::ProviderFailure(error.into()));
        }
        ProviderOutcome::Complete(evidence) => evidence,
    };
    let report = evidence::verify(
        &current_profile.plan,
        &current.identity,
        &current_profile.facts,
        evidence,
    );
    if report.verdict != Verdict::Ready {
        return Err(LifecycleFailure::Evidence(report.failures));
    }
    Ok(Verdict::Ready)
}

pub fn publication_exit_code(result: &Result<Verdict, LifecycleFailure>) -> i32 {
    if matches!(result, Ok(Verdict::Ready)) {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests;
