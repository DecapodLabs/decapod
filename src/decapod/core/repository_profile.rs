//! Explicit, repository-authored local proof. This is not a CI/YAML interpreter
//! or evidence that a hosted workflow ran. Review binds the complete discovered
//! source inventory and the declared command/execution/coverage contract. The
//! existing frozen native lifecycle proves those commands actually ran against
//! the exact candidate and accepted target, with a byte-measured declared tool
//! closure; it cannot infer semantic equivalence or transitive completeness.
use super::proof::ProofDef;
use super::readiness_evidence::{ApplicabilityFacts, CheckKey, CheckKind, Provider};
use super::readiness_profile::{
    InvocationRole, Obligation, PlanningFailure, ProfileDeclaration, RequiredCatalog,
    SourceInventory, StageDisposition, StageDispositionKind,
};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path};

#[path = "repository_policy_approval.rs"]
pub(crate) mod transition_approval;

pub const REQUIRED_PROFILE: &str = "repo.pr-readiness.v1";
pub const POLICY_TRANSITION_SCOPE: &str = REQUIRED_PROFILE;
pub const READINESS_SCOPE: &str = "repository_local_readiness";
pub const LOCAL_GIT_READINESS_SCOPE: &str = "repository_local_git_readiness";
pub const TARGET_READINESS_SCOPE: &str = "repository_target_readiness";
pub const LOCAL_GIT_TARGET_READINESS_SCOPE: &str = "repository_local_git_target_readiness";
pub const CONTRACT_TRANSITION_SCHEMA: &str = "decapod.contract-transition.v1";
pub const MAX_CONTRACT_TRANSITIONS: usize = 64;
pub const MAX_CONTRACT_TRANSITION_OWNER_KEYS: usize = 32;

fn default_contract_transition_schema() -> String {
    CONTRACT_TRANSITION_SCHEMA.to_string()
}

/// Auditable, exact-revision-bound Layer B contract-transition declaration
/// (`decapod.contract-transition.v1`, #2818).
///
/// Permits retiring a single accepted-base verifier path from Pass 1 overlay
/// during an intentional owner-authorized breaking contract change while
/// continuing to overlay all other accepted-base verifiers in Pass 1 and
/// enforcing `replacement_verifier_path` coverage in Pass 2.
///
/// Fail-closed trust rule: a candidate branch can NEVER self-authorize retiring
/// an accepted base verifier. The transition MUST either already be declared
/// identically on the accepted base commit OR carry a valid Ed25519 signature
/// verified against an owner public key already pinned on the accepted base.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProofContractTransition {
    #[serde(default = "default_contract_transition_schema")]
    pub schema: String,
    pub accepted_base_sha: String,
    pub retired_verifier_path: String,
    pub retired_verifier_sha256: String,
    pub replacement_verifier_path: String,
    pub owner_decision_ref: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_public_key_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_hex: Option<String>,
}

/// Auditable provenance record emitted for each verified Layer B contract
/// transition applied during dual-root validation (#2818).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppliedContractTransition {
    pub schema: String,
    pub accepted_base_sha: String,
    pub declared_base_sha: String,
    pub retired_verifier_path: String,
    pub retired_verifier_sha256: String,
    pub replacement_verifier_path: String,
    pub replacement_verifier_sha256: String,
    pub owner_decision_ref: String,
    pub reason: String,
    /// `"accepted_base_declared"` or `"owner_ed25519_signed"`.
    pub authority_basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_public_key_hex: Option<String>,
    pub transition_digest: String,
}

/// Inputs supplying accepted-base owner keys and contract-transition
/// declarations from both the accepted base and candidate configs (#2818).
#[derive(Debug, Clone, Copy, Default)]
pub struct ContractTransitionInputs<'a> {
    pub accepted_owner_keys: &'a [String],
    pub accepted_transitions: &'a [ProofContractTransition],
    pub candidate_transitions: &'a [ProofContractTransition],
}

/// Deterministic canonical signing payload for a `decapod.contract-transition.v1`
/// record (#2818).
pub fn canonical_contract_transition_payload(
    transition: &ProofContractTransition,
) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&(
        CONTRACT_TRANSITION_SCHEMA,
        &transition.accepted_base_sha,
        &transition.retired_verifier_path,
        &transition.retired_verifier_sha256,
        &transition.replacement_verifier_path,
        &transition.owner_decision_ref,
        &transition.reason,
        transition.owner_public_key_hex.as_deref().unwrap_or(""),
    ))
    .map_err(|e| format!("failed to serialize canonical contract transition payload: {e}"))
}

fn is_lowercase_hex(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_git_oid_lowercase(value: &str) -> bool {
    is_lowercase_hex(value, 40) || is_lowercase_hex(value, 64)
}

fn decode_lowercase_hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    if !is_lowercase_hex(value, N * 2) {
        return None;
    }
    let mut out = [0u8; N];
    for (idx, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[idx * 2..idx * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Validate `[proof].contract_transition_owner_keys` schema syntax (#2818).
pub fn validate_contract_transition_owner_keys(owner_keys: &[String]) -> Result<(), String> {
    if owner_keys.len() > MAX_CONTRACT_TRANSITION_OWNER_KEYS {
        return Err(format!(
            "proof.contract_transition_owner_keys exceeds maximum count ({MAX_CONTRACT_TRANSITION_OWNER_KEYS})"
        ));
    }
    let mut seen = BTreeSet::new();
    for key in owner_keys {
        if !is_lowercase_hex(key, 64) {
            return Err(format!(
                "proof.contract_transition_owner_keys entry '{key}' must be a 64-character lowercase hex Ed25519 public key"
            ));
        }
        if !seen.insert(key.as_str()) {
            return Err(format!(
                "duplicate key '{key}' in proof.contract_transition_owner_keys"
            ));
        }
    }
    Ok(())
}

/// Validate static schema invariants for `[[proof.contract_transitions]]` (#2818).
pub fn validate_contract_transitions_schema(
    transitions: &[ProofContractTransition],
) -> Result<(), String> {
    if transitions.len() > MAX_CONTRACT_TRANSITIONS {
        return Err(format!(
            "proof.contract_transitions exceeds maximum count ({MAX_CONTRACT_TRANSITIONS})"
        ));
    }
    for (idx, transition) in transitions.iter().enumerate() {
        validate_single_contract_transition_schema(transition)
            .map_err(|err| format!("proof.contract_transitions[{idx}]: {err}"))?;
    }
    Ok(())
}

fn validate_single_contract_transition_schema(
    transition: &ProofContractTransition,
) -> Result<(), String> {
    if transition.schema != CONTRACT_TRANSITION_SCHEMA {
        return Err(format!(
            "schema must be '{CONTRACT_TRANSITION_SCHEMA}', got '{}'",
            transition.schema
        ));
    }
    if !is_valid_git_oid_lowercase(&transition.accepted_base_sha) {
        return Err(format!(
            "accepted_base_sha '{}' must be a 40- or 64-character lowercase hex Git commit OID",
            transition.accepted_base_sha
        ));
    }
    if !is_valid_inventory_path(&transition.retired_verifier_path)
        || transition.retired_verifier_path.starts_with(".decapod/")
    {
        return Err(format!(
            "retired_verifier_path '{}' must be a clean repo-relative non-.decapod path",
            transition.retired_verifier_path
        ));
    }
    if !is_lowercase_hex(&transition.retired_verifier_sha256, 64) {
        return Err(format!(
            "retired_verifier_sha256 '{}' must be a 64-character lowercase hex SHA-256 digest",
            transition.retired_verifier_sha256
        ));
    }
    if !is_valid_inventory_path(&transition.replacement_verifier_path)
        || transition
            .replacement_verifier_path
            .starts_with(".decapod/")
    {
        return Err(format!(
            "replacement_verifier_path '{}' must be a clean repo-relative non-.decapod path",
            transition.replacement_verifier_path
        ));
    }
    if transition.owner_decision_ref.trim().is_empty()
        || transition.owner_decision_ref.len() > 512
        || transition
            .owner_decision_ref
            .chars()
            .any(|ch| ch.is_control())
    {
        return Err(
            "owner_decision_ref must be a non-empty auditable reference (<= 512 bytes, no control characters)"
                .to_string(),
        );
    }
    if transition.reason.trim().is_empty()
        || transition.reason.len() > 1024
        || transition.reason.chars().any(|ch| ch.is_control())
    {
        return Err(
            "reason must be a non-empty justification (<= 1024 bytes, no control characters)"
                .to_string(),
        );
    }
    match (&transition.owner_public_key_hex, &transition.signature_hex) {
        (None, None) => {}
        (Some(pk), Some(sig)) => {
            if !is_lowercase_hex(pk, 64) {
                return Err(
                    "owner_public_key_hex must be a 64-character lowercase hex Ed25519 public key"
                        .to_string(),
                );
            }
            if !is_lowercase_hex(sig, 128) {
                return Err(
                    "signature_hex must be a 128-character lowercase hex Ed25519 signature"
                        .to_string(),
                );
            }
        }
        _ => {
            return Err(
                "owner_public_key_hex and signature_hex must either both be present or both be omitted"
                    .to_string(),
            );
        }
    }
    Ok(())
}

pub const CANONICAL_PLATFORM_KEYS: [&str; 4] = [
    "linux-aarch64",
    "linux-x86_64",
    "macos-aarch64",
    "macos-x86_64",
];

pub fn platform_key(platform: super::native_proof::NativePlatform) -> Option<&'static str> {
    match platform {
        super::native_proof::NativePlatform::LinuxX86_64 => Some("linux-x86_64"),
        super::native_proof::NativePlatform::LinuxAarch64 => Some("linux-aarch64"),
        super::native_proof::NativePlatform::MacosX86_64 => Some("macos-x86_64"),
        super::native_proof::NativePlatform::MacosAarch64 => Some("macos-aarch64"),
        super::native_proof::NativePlatform::WindowsX86_64 => None,
    }
}

pub fn is_valid_platform_key(key: &str) -> bool {
    CANONICAL_PLATFORM_KEYS.contains(&key)
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SourceCoverage {
    pub source: String,
    /// Mapped required local commands. May be omitted entirely on a reviewed
    /// `ci_only` row (#1531), which declares no local proof instead.
    #[serde(default)]
    pub commands: Vec<String>,
    /// Reviewed declaration that this workflow has no local proof mapping
    /// (#1531), e.g. a Nix evaluation or Dagger call. Requires a nonempty
    /// `reason` and an empty `commands` list; the row is pinned by
    /// `reviewed_commands_digest` and reported as an explicit limitation, never
    /// counted as a passed check. Defaults keep pre-#1531 digests stable.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ci_only: bool,
    /// Reviewed reason required together with `ci_only = true`; rejected
    /// without it, so a limitation is never unexplained.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn root_directory() -> String {
    ".".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlatformExecution {
    /// Installed canonical executable for this platform, never a candidate-produced executable.
    pub program: String,
    /// Reviewed transitive tool/runtime files for this platform. Completeness is
    /// authored, while every declared byte and the direct executable are measured
    /// by the runner.
    pub toolchain_files: BTreeMap<String, String>,
    /// Optional platform-scoped environment variables (e.g. platform-specific `PATH`).
    /// Merged over `RepositoryExecution::environment` for this platform.
    /// Empty preserves existing `command_contract_digest` values byte for byte.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub environment: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RepositoryExecution {
    /// Installed canonical executable, never a candidate-produced executable.
    /// Required for single-platform declarations (`platforms` empty) and must
    /// be omitted when `platforms` is non-empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub program: String,
    /// Reviewed transitive tool/runtime files. Completeness is authored, while
    /// every declared byte and the direct executable are measured by the runner.
    /// Required for single-platform declarations (`platforms` empty) and must
    /// be omitted when `platforms` is non-empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub toolchain_files: BTreeMap<String, String>,
    /// Reviewed per-platform `program` + `toolchain_files` declarations keyed
    /// by canonical platform key (`linux-x86_64`, `linux-aarch64`,
    /// `macos-x86_64`, `macos-aarch64`). Empty for single-platform declarations
    /// so legacy `command_contract_digest` values remain byte-identical.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platforms: BTreeMap<String, PlatformExecution>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    #[serde(default = "root_directory")]
    pub directory: String,
    pub timeout_seconds: u64,
}

impl RepositoryExecution {
    /// Resolve the reviewed executable path and toolchain closure for `platform`.
    /// Single-platform declarations (`platforms` empty) return their sole
    /// executable; per-platform declarations select only the exact matching
    /// canonical platform key and fail closed if missing or unsupported.
    pub fn resolve_for_platform(
        &self,
        platform: super::native_proof::NativePlatform,
    ) -> Result<(&str, &BTreeMap<String, String>), PlanningFailure> {
        if self.platforms.is_empty() {
            if self.program.is_empty() || self.toolchain_files.is_empty() {
                return Err(invalid(
                    "missing single-platform execution program or toolchain_files",
                ));
            }
            return Ok((self.program.as_str(), &self.toolchain_files));
        }
        if !self.program.is_empty() || !self.toolchain_files.is_empty() {
            return Err(invalid(
                "mixed top-level program/toolchain_files and per-platform declarations are unsupported",
            ));
        }
        let key = platform_key(platform).ok_or_else(|| {
            invalid(
                "UNSUPPORTED_PLATFORM: current host platform has no canonical per-platform execution key",
            )
        })?;
        let selected = self.platforms.get(key).ok_or_else(|| {
            invalid(format!(
                "MISSING_PLATFORM_EXECUTION: no reviewed execution entry for host platform {key}"
            ))
        })?;
        Ok((selected.program.as_str(), &selected.toolchain_files))
    }

    /// Resolve the effective reviewed environment for `platform`.
    /// Merges any platform-scoped `environment` entries over top-level
    /// `RepositoryExecution::environment` so each platform can declare its own
    /// `PATH` while inheriting shared environment variables.
    pub fn resolve_environment_for_platform(
        &self,
        platform: super::native_proof::NativePlatform,
    ) -> Result<BTreeMap<String, String>, PlanningFailure> {
        if self.platforms.is_empty() {
            return Ok(self.environment.clone());
        }
        let key = platform_key(platform).ok_or_else(|| {
            invalid(
                "UNSUPPORTED_PLATFORM: current host platform has no canonical per-platform execution key",
            )
        })?;
        let selected = self.platforms.get(key).ok_or_else(|| {
            invalid(format!(
                "MISSING_PLATFORM_EXECUTION: no reviewed execution entry for host platform {key}"
            ))
        })?;
        let mut merged = self.environment.clone();
        for (env_key, env_val) in &selected.environment {
            merged.insert(env_key.clone(), env_val.clone());
        }
        Ok(merged)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeploymentTargetContract {
    /// Required local proof command names executed for this deployment target slice.
    #[serde(default)]
    pub commands: Vec<String>,
    /// Reviewed target names that this target depends on transitively.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// Repository-relative path prefixes or globs whose modifications expand
    /// target-scoped proof to include this target and its dependencies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_inputs: Vec<String>,
    /// Optional canonical host platform keys compatible with this target's
    /// proof execution. Empty allows any supported native executor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResolvedTargetScope {
    pub target: String,
    pub resolved_targets: Vec<String>,
    pub commands: BTreeSet<String>,
    pub shared_input_targets: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RepositoryContract {
    /// Explicit local authority; must already be accepted on the canonical
    /// repository target. Absence preserves the existing GitHub transport.
    #[serde(default, skip_serializing_if = "is_false")]
    pub canonical_local_target: bool,
    pub reviewed_commands_digest: String,
    pub source_coverage: Vec<SourceCoverage>,
    pub executions: BTreeMap<String, RepositoryExecution>,
    /// Optional reviewed map of deployment targets/slices to their required
    /// command names, dependencies, shared inputs, and compatible platforms.
    /// Empty preserves pre-#1740 `command_contract_digest` values byte for byte.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub targets: BTreeMap<String, DeploymentTargetContract>,
    /// Optional reviewed path patterns explicitly classified as non-verification
    /// paths on the protected base branch (#2294). Read strictly from the accepted
    /// base contract (never self-exempted by candidate PRs) and rejected if any
    /// pattern overlaps accepted commands, executions, workflows, or `.decapod/`.
    /// Empty preserves existing `command_contract_digest` values byte for byte.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub non_verification_paths: Vec<String>,
}

/// Read-only review aid; never writes or approves the declaration. Includes the
/// execution environment/tool paths and coverage, avoiding a self-reference.
pub fn command_contract_digest(
    commands: &[ProofDef],
    contract: &RepositoryContract,
) -> Result<String, PlanningFailure> {
    let original = (
        REQUIRED_PROFILE,
        commands,
        &contract.source_coverage,
        &contract.executions,
    );
    // Preserve all pre-local-target, pre-deployment-target, and pre-non-verification-paths
    // review digests byte for byte when optional fields are absent/empty.
    match (
        contract.canonical_local_target,
        contract.targets.is_empty(),
        contract.non_verification_paths.is_empty(),
    ) {
        (false, true, true) => super::readiness_evidence::digest(&original),
        (true, true, true) => {
            super::readiness_evidence::digest(&(original, "canonical_local_git.v1"))
        }
        (false, false, true) => super::readiness_evidence::digest(&(original, &contract.targets)),
        (true, false, true) => super::readiness_evidence::digest(&(
            original,
            "canonical_local_git.v1",
            &contract.targets,
        )),
        (false, true, false) => super::readiness_evidence::digest(&(
            original,
            "non_verification_paths.v1",
            &contract.non_verification_paths,
        )),
        (true, true, false) => super::readiness_evidence::digest(&(
            original,
            "canonical_local_git.v1",
            "non_verification_paths.v1",
            &contract.non_verification_paths,
        )),
        (false, false, false) => super::readiness_evidence::digest(&(
            original,
            &contract.targets,
            "non_verification_paths.v1",
            &contract.non_verification_paths,
        )),
        (true, false, false) => super::readiness_evidence::digest(&(
            original,
            "canonical_local_git.v1",
            &contract.targets,
            "non_verification_paths.v1",
            &contract.non_verification_paths,
        )),
    }
    .map_err(|_| PlanningFailure::Serialization)
}

fn invalid(message: impl Into<String>) -> PlanningFailure {
    PlanningFailure::InvalidPlan(format!("REPOSITORY_CONTRACT_INVALID: {}", message.into()))
}

/// Execution mode determined by deterministic, non-circular, machine-adjudicated
/// repository contract transition verification (#2294, #1949).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionExecutionMode {
    /// Every accepted proof command entrypoint and its static verifier helpers
    /// are byte-for-byte identical between `accepted_base_sha` and `candidate_head_sha`.
    /// Execute the non-weakened candidate contract directly against the frozen candidate snapshot.
    BaseVerifierIntact,
    /// One or more files in the accepted command verifier closure changed between
    /// `accepted_base_sha` and `candidate_head_sha`. Execute two sealed frozen-snapshot
    /// passes: (1) accepted-base verifier bytes overlaid onto the candidate tree running
    /// `accepted_commands`, and (2) pure candidate tree running `candidate_commands`.
    DualRootRequired {
        base_verifier_paths: BTreeSet<String>,
        /// When `accepted_commands` invokes `npm`/`pnpm`/`yarn`/`bun` scripts and the
        /// named script entry in `package.json` changed, Pass 1 overlays the accepted
        /// base `package.json` `scripts` object while preserving candidate dependencies.
        overlay_package_json_scripts: bool,
        /// Verified owner-authorized `decapod.contract-transition.v1` retirements
        /// excluded from Pass 1 overlay while keeping all other accepted-base
        /// verifiers overlaid in Pass 1 and `replacement_verifier_path` covered
        /// in Pass 2 (#2818).
        applied_contract_transitions: Vec<AppliedContractTransition>,
    },
}

/// Layer A monotonic non-weakening contract adjudication (#2294, #1949).
///
/// Enforces immutable authority boundaries (`canonical_local_target`,
/// `non_verification_paths`), target monotonicity, command/execution
/// monotonicity, and source-coverage monotonicity without requiring human
/// authorization ceremonies. Additive checks, platforms, targets, and `ci_only`
/// declarations for newly discovered workflows are permitted.
#[cfg(test)]
pub(crate) fn preserve_accepted(
    commands: &[ProofDef],
    contract: Option<&RepositoryContract>,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> Result<(), PlanningFailure> {
    preserve_accepted_monotonic(
        commands,
        contract,
        accepted_commands,
        accepted_contract,
        None,
        None,
        None,
        &[],
    )
}

#[cfg(test)]
pub(crate) fn preserve_accepted_with_host_refresh(
    checkout_root: &Path,
    extra_homebrew_roots: &[&Path],
    commands: &[ProofDef],
    contract: Option<&RepositoryContract>,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> Result<(), PlanningFailure> {
    preserve_accepted_monotonic(
        commands,
        contract,
        accepted_commands,
        accepted_contract,
        None,
        None,
        Some(checkout_root),
        extra_homebrew_roots,
    )
}

/// Classify a path into its trusted system/package-manager installation family (#2633).
///
/// Only explicit, version-family-scoped system/package-manager prefixes are
/// admitted. Paths with `..`/`.` traversal components or under user/temp
/// directories return `None` and fail closed.
#[cfg(test)]
pub(crate) fn trusted_toolchain_install_family(path: &Path) -> Option<String> {
    trusted_toolchain_install_family_with_extra(path, &[])
}

fn trusted_toolchain_install_family_with_extra(
    path: &Path,
    extra_homebrew_roots: &[&Path],
) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(seg) => parts.push(seg.to_str()?),
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    for extra_root in extra_homebrew_roots {
        if let Ok(rel) = path.strip_prefix(extra_root) {
            let rel_parts: Option<Vec<&str>> = rel
                .components()
                .map(|c| match c {
                    Component::Normal(s) => s.to_str(),
                    _ => None,
                })
                .collect();
            if let Some(rel_parts) = rel_parts
                && let ["Cellar" | "opt", pkg, ..] = rel_parts.as_slice()
                && !pkg.is_empty()
            {
                return Some(format!("test-homebrew:{pkg}"));
            }
        }
    }
    match parts.as_slice() {
        ["opt", "homebrew", "Cellar" | "opt", pkg, ..] if !pkg.is_empty() => {
            Some(format!("homebrew-arm64:{pkg}"))
        }
        ["usr", "local", "Cellar" | "opt", pkg, ..] if !pkg.is_empty() => {
            Some(format!("homebrew-x86_64:{pkg}"))
        }
        ["home", "linuxbrew", ".linuxbrew", "Cellar" | "opt", pkg, ..] if !pkg.is_empty() => {
            Some(format!("linuxbrew:{pkg}"))
        }
        ["nix", "store", entry, ..] if !entry.is_empty() => Some("nix-store".to_string()),
        ["usr", "bin", ..] | ["bin", ..] => Some("system-usr-bin".to_string()),
        ["usr", "local", "bin", ..] => Some("system-usr-local-bin".to_string()),
        ["usr", "lib", ..] | ["usr", "libexec", ..] => Some("system-usr-lib".to_string()),
        ["Library", "Developer", "CommandLineTools", ..] => Some("apple-clt".to_string()),
        ["opt", "local", "bin", ..] | ["opt", "local", "lib", ..] => Some("macports".to_string()),
        _ => None,
    }
}

/// Strict #2633 host-toolchain file refresh predicate:
/// - If unchanged, trivially allowed.
/// - Otherwise, allowed ONLY when:
///   1. The accepted path no longer exists on the current host.
///   2. The executable basename is preserved identically.
///   3. The candidate path resolves via #2597 `installed_file()` to a canonical
///      regular file strictly outside the source checkout.
///   4. Accepted path, candidate path, and canonical target all belong to the
///      exact same trusted system/package-manager installation family.
fn host_toolchain_file_refresh_allowed(
    accepted_path: &str,
    candidate_path: &str,
    checkout_root: &Path,
    extra_homebrew_roots: &[&Path],
) -> bool {
    if accepted_path == candidate_path {
        return true;
    }
    let acc = Path::new(accepted_path);
    let cand = Path::new(candidate_path);
    if acc.exists() {
        return false;
    }
    let Some(acc_base) = acc
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
    else {
        return false;
    };
    let Some(cand_base) = cand
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
    else {
        return false;
    };
    if acc_base != cand_base {
        return false;
    }
    let Ok(canonical_cand) =
        super::validation_runtime::repository_host::installed_file(candidate_path, checkout_root)
    else {
        return false;
    };
    let Some(acc_family) = trusted_toolchain_install_family_with_extra(acc, extra_homebrew_roots)
    else {
        return false;
    };
    let Some(cand_family) = trusted_toolchain_install_family_with_extra(cand, extra_homebrew_roots)
    else {
        return false;
    };
    let Some(canon_family) =
        trusted_toolchain_install_family_with_extra(&canonical_cand, extra_homebrew_roots)
    else {
        return false;
    };
    acc_family == cand_family && acc_family == canon_family
}

fn host_toolchain_files_refresh_allowed(
    accepted_files: &BTreeMap<String, String>,
    candidate_files: &BTreeMap<String, String>,
    checkout_root: Option<&Path>,
    extra_homebrew_roots: &[&Path],
) -> bool {
    if accepted_files == candidate_files {
        return true;
    }
    let Some(root) = checkout_root else {
        return false;
    };
    if accepted_files.len() != candidate_files.len() {
        return false;
    }
    accepted_files.iter().all(|(key, acc_path)| {
        candidate_files.get(key).is_some_and(|cand_path| {
            host_toolchain_file_refresh_allowed(acc_path, cand_path, root, extra_homebrew_roots)
        })
    })
}

fn host_toolchain_dir_refresh_allowed(
    accepted_dir: &Path,
    candidate_dir: &Path,
    checkout_root: &Path,
    extra_homebrew_roots: &[&Path],
) -> bool {
    if accepted_dir == candidate_dir {
        return true;
    }
    if accepted_dir.exists() || !candidate_dir.is_absolute() {
        return false;
    }
    let canonical_root = checkout_root
        .canonicalize()
        .unwrap_or_else(|_| checkout_root.to_path_buf());
    if super::validation_runtime::repository_host::path_is_inside_checkout(
        candidate_dir,
        checkout_root,
        &canonical_root,
    ) {
        return false;
    }
    let Ok(canonical_dir) = std::fs::canonicalize(candidate_dir) else {
        return false;
    };
    if super::validation_runtime::repository_host::path_is_inside_checkout(
        &canonical_dir,
        checkout_root,
        &canonical_root,
    ) || !canonical_dir.is_dir()
    {
        return false;
    }
    let Some(acc_family) =
        trusted_toolchain_install_family_with_extra(accepted_dir, extra_homebrew_roots)
    else {
        return false;
    };
    let Some(cand_family) =
        trusted_toolchain_install_family_with_extra(candidate_dir, extra_homebrew_roots)
    else {
        return false;
    };
    let Some(canon_family) =
        trusted_toolchain_install_family_with_extra(&canonical_dir, extra_homebrew_roots)
    else {
        return false;
    };
    acc_family == cand_family && acc_family == canon_family
}

fn host_toolchain_environment_refresh_allowed(
    accepted_env: &BTreeMap<String, String>,
    candidate_env: &BTreeMap<String, String>,
    checkout_root: Option<&Path>,
    extra_homebrew_roots: &[&Path],
) -> bool {
    if accepted_env == candidate_env {
        return true;
    }
    let Some(root) = checkout_root else {
        return false;
    };
    if accepted_env.len() != candidate_env.len() {
        return false;
    }
    for (key, acc_val) in accepted_env {
        let Some(cand_val) = candidate_env.get(key) else {
            return false;
        };
        if key != "PATH" {
            if cand_val != acc_val {
                return false;
            }
            continue;
        }
        if cand_val == acc_val {
            continue;
        }
        let acc_dirs: Vec<_> = std::env::split_paths(acc_val).collect();
        let cand_dirs: Vec<_> = std::env::split_paths(cand_val).collect();
        if acc_dirs.len() != cand_dirs.len() {
            return false;
        }
        if !acc_dirs
            .iter()
            .zip(cand_dirs.iter())
            .all(|(acc_dir, cand_dir)| {
                host_toolchain_dir_refresh_allowed(acc_dir, cand_dir, root, extra_homebrew_roots)
            })
        {
            return false;
        }
    }
    true
}

fn is_trivial_noop_executable(raw: &str) -> bool {
    let bare = Path::new(raw.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(raw.trim())
        .to_ascii_lowercase();
    matches!(
        bare.as_str(),
        "" | "true" | ":" | "echo" | "printf" | "exit" | "noop"
    )
}

fn is_trivial_noop_inline_body(body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return true;
    }
    let mut parts = trimmed.split_whitespace();
    let Some(first) = parts.next() else {
        return true;
    };
    let rest: Vec<&str> = parts.collect();
    match first.to_ascii_lowercase().as_str() {
        "true" | ":" | "noop" => rest.is_empty(),
        "exit" => rest.is_empty() || rest == ["0"],
        "echo" | "printf" => true,
        _ => false,
    }
}

fn is_trivial_noop_command(command: &ProofDef, exec: &RepositoryExecution) -> bool {
    if is_trivial_noop_executable(&command.command)
        || (exec.platforms.is_empty() && is_trivial_noop_executable(&exec.program))
        || exec
            .platforms
            .values()
            .any(|p| is_trivial_noop_executable(&p.program))
    {
        return true;
    }
    command.args.windows(2).any(|pair| {
        matches!(pair[0].trim(), "-c" | "-lc" | "-ec" | "-e")
            && is_trivial_noop_inline_body(&pair[1])
    })
}

#[allow(clippy::too_many_arguments)]
fn preserve_accepted_monotonic(
    commands: &[ProofDef],
    contract: Option<&RepositoryContract>,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
    candidate_workflows: Option<&BTreeSet<String>>,
    missing_legacy_commands: Option<&BTreeSet<String>>,
    checkout_root: Option<&Path>,
    extra_homebrew_roots: &[&Path],
) -> Result<(), PlanningFailure> {
    let rejected =
        |detail: String| invalid(format!("ACCEPTED_REPOSITORY_CONTRACT_CHANGED: {detail}"));
    let accepted = accepted_contract
        .ok_or_else(|| rejected("accepted repository_contract is missing".to_string()))?;
    let candidate =
        contract.ok_or_else(|| rejected("candidate repository_contract is missing".to_string()))?;
    if accepted.canonical_local_target != candidate.canonical_local_target {
        return Err(rejected(
            "canonical_local_target is an immutable authority boundary and cannot change".into(),
        ));
    }
    if accepted.non_verification_paths != candidate.non_verification_paths {
        return Err(rejected(
            "non_verification_paths is an immutable authority boundary and cannot be mutated or widened by a candidate".into(),
        ));
    }
    if accepted_commands.is_empty()
        || command_contract_digest(accepted_commands, accepted)?
            != accepted.reviewed_commands_digest
    {
        return Err(rejected(
            "accepted repository contract digest is invalid".into(),
        ));
    }

    // Target monotonicity: every accepted target must remain with at least all
    // accepted commands, depends_on, shared_inputs, and platforms. Additive
    // targets/commands/deps/shared_inputs/platforms are permitted.
    for (target_name, acc_target) in &accepted.targets {
        let Some(cand_target) = candidate.targets.get(target_name) else {
            return Err(rejected(format!(
                "accepted deployment target {target_name:?} cannot be removed"
            )));
        };
        if !acc_target
            .commands
            .iter()
            .all(|cmd| cand_target.commands.contains(cmd))
        {
            return Err(rejected(format!(
                "accepted deployment target {target_name:?} cannot remove required commands"
            )));
        }
        if !acc_target
            .depends_on
            .iter()
            .all(|dep| cand_target.depends_on.contains(dep))
        {
            return Err(rejected(format!(
                "accepted deployment target {target_name:?} cannot remove depends_on entries"
            )));
        }
        if !acc_target
            .shared_inputs
            .iter()
            .all(|inp| cand_target.shared_inputs.contains(inp))
        {
            return Err(rejected(format!(
                "accepted deployment target {target_name:?} cannot remove shared_inputs entries"
            )));
        }
        if (acc_target.platforms.is_empty() && !cand_target.platforms.is_empty())
            || (!acc_target.platforms.is_empty()
                && !acc_target
                    .platforms
                    .iter()
                    .all(|plat| cand_target.platforms.contains(plat)))
        {
            return Err(rejected(format!(
                "accepted deployment target {target_name:?} cannot remove or restrict platforms"
            )));
        }
    }

    // Command & execution monotonicity: every accepted command must remain
    // required=true with identical command, args, directory, environment,
    // timeout_seconds >= accepted, and identical program + toolchain_files for
    // every accepted platform (or single-platform declaration).
    let current_host_platform = super::native_proof::NativePlatform::current()
        .ok()
        .and_then(platform_key);
    for required in accepted_commands {
        if !required.required {
            return Err(rejected(format!(
                "accepted command {:?} must be required=true",
                required.name
            )));
        }
        let Some(current) = commands
            .iter()
            .find(|command| command.name == required.name)
        else {
            return Err(rejected(format!(
                "accepted required command {:?} cannot be removed",
                required.name
            )));
        };
        let Some(acc_exec) = accepted.executions.get(&required.name) else {
            return Err(rejected(format!(
                "accepted execution declaration missing for {:?}",
                required.name
            )));
        };
        let Some(cand_exec) = candidate.executions.get(&required.name) else {
            return Err(rejected(format!(
                "candidate execution declaration missing for accepted command {:?}",
                required.name
            )));
        };
        if !current.required {
            return Err(rejected(format!(
                "accepted required command {:?} cannot be weakened to required=false",
                required.name
            )));
        }
        if cand_exec.timeout_seconds < acc_exec.timeout_seconds {
            return Err(rejected(format!(
                "execution timeout_seconds for accepted command {:?} cannot shrink ({} < {})",
                required.name, cand_exec.timeout_seconds, acc_exec.timeout_seconds
            )));
        }
        // #2594: When an accepted command's verifier file is ALREADY absent at
        // the accepted base (e.g. a legacy Python runner after Python was
        // removed), requiring the old program/args to stay identical makes
        // convergence impossible. Replacing that absent runner with a real,
        // non-trivial, required executable while retaining the command name,
        // targets, and source coverage is strictly stronger than a missing
        // verifier and is executed by `decapod validate`.
        if missing_legacy_commands.is_some_and(|set| set.contains(&required.name)) {
            if is_trivial_noop_command(current, cand_exec) {
                return Err(rejected(format!(
                    "replacement for missing legacy verifier {:?} cannot use a trivial no-op executable",
                    required.name
                )));
            }
            continue;
        }
        let is_single_to_multi = acc_exec.platforms.is_empty() && !cand_exec.platforms.is_empty();
        let expected_bare_name = Path::new(&acc_exec.program)
            .file_name()
            .and_then(|name| name.to_str());
        let single_program_refreshed = acc_exec.platforms.is_empty()
            && cand_exec.platforms.is_empty()
            && cand_exec.program != acc_exec.program
            && checkout_root.is_some_and(|root| {
                host_toolchain_file_refresh_allowed(
                    &acc_exec.program,
                    &cand_exec.program,
                    root,
                    extra_homebrew_roots,
                )
            });
        let single_program_preserved =
            cand_exec.program == acc_exec.program || single_program_refreshed;
        let command_preserved = current.command == required.command
            || (is_single_to_multi
                && expected_bare_name.is_some_and(|bare| current.command == bare)
                && (required.command == acc_exec.program
                    || expected_bare_name.is_some_and(|bare| required.command == bare)))
            || (single_program_refreshed
                && required.command == acc_exec.program
                && (current.command == cand_exec.program
                    || expected_bare_name.is_some_and(|bare| current.command == bare)));
        if !command_preserved || current.args != required.args {
            return Err(rejected(format!(
                "accepted required command {:?} cannot be weakened or have its command/args altered",
                required.name
            )));
        }
        if cand_exec.directory != acc_exec.directory
            || !host_toolchain_environment_refresh_allowed(
                &acc_exec.environment,
                &cand_exec.environment,
                checkout_root,
                extra_homebrew_roots,
            )
        {
            return Err(rejected(format!(
                "execution directory or environment for accepted command {:?} cannot change",
                required.name
            )));
        }
        if acc_exec.platforms.is_empty() {
            if cand_exec.platforms.is_empty() {
                if !single_program_preserved
                    || !host_toolchain_files_refresh_allowed(
                        &acc_exec.toolchain_files,
                        &cand_exec.toolchain_files,
                        checkout_root,
                        extra_homebrew_roots,
                    )
                {
                    return Err(rejected(format!(
                        "execution program or toolchain_files for accepted command {:?} cannot change",
                        required.name
                    )));
                }
            } else {
                // Single-platform -> multi-platform migration is allowed only when
                // the exact accepted (program, toolchain_files) is preserved intact
                // (or refreshed via #2633 when the accepted host binary is absent).
                let matches_accepted = |p: &PlatformExecution| {
                    p.program == acc_exec.program
                        && p.toolchain_files == acc_exec.toolchain_files
                        && p.environment.is_empty()
                };
                let matches_refreshed = |p: &PlatformExecution| {
                    checkout_root.is_some_and(|root| {
                        host_toolchain_file_refresh_allowed(
                            &acc_exec.program,
                            &p.program,
                            root,
                            extra_homebrew_roots,
                        )
                    }) && host_toolchain_files_refresh_allowed(
                        &acc_exec.toolchain_files,
                        &p.toolchain_files,
                        checkout_root,
                        extra_homebrew_roots,
                    ) && (p.environment.is_empty()
                        || host_toolchain_environment_refresh_allowed(
                            &acc_exec.environment,
                            &p.environment,
                            checkout_root,
                            extra_homebrew_roots,
                        ))
                };
                if !cand_exec
                    .platforms
                    .values()
                    .any(|p| matches_accepted(p) || matches_refreshed(p))
                {
                    return Err(rejected(format!(
                        "platform migration for accepted command {:?} must preserve exact accepted program and toolchain_files",
                        required.name
                    )));
                }
                if let Some(host_key) = current_host_platform
                    && let Some(host_exec) = cand_exec.platforms.get(host_key)
                    && Path::new(&acc_exec.program).exists()
                    && !matches_accepted(host_exec)
                {
                    return Err(rejected(format!(
                        "platform migration for accepted command {:?} altered host platform {host_key:?} program or toolchain_files",
                        required.name
                    )));
                }
            }
        } else {
            if cand_exec.platforms.is_empty() {
                return Err(rejected(format!(
                    "accepted multi-platform execution for {:?} cannot be collapsed to single-platform",
                    required.name
                )));
            }
            for (pkey, acc_plat) in &acc_exec.platforms {
                let Some(cand_plat) = cand_exec.platforms.get(pkey) else {
                    return Err(rejected(format!(
                        "accepted platform {pkey:?} execution (program/toolchain_files/environment) for {:?} cannot be removed or altered",
                        required.name
                    )));
                };
                if cand_plat != acc_plat {
                    let host_refresh_ok = current_host_platform == Some(pkey.as_str())
                        && checkout_root.is_some_and(|root| {
                            host_toolchain_file_refresh_allowed(
                                &acc_plat.program,
                                &cand_plat.program,
                                root,
                                extra_homebrew_roots,
                            )
                        })
                        && host_toolchain_files_refresh_allowed(
                            &acc_plat.toolchain_files,
                            &cand_plat.toolchain_files,
                            checkout_root,
                            extra_homebrew_roots,
                        )
                        && host_toolchain_environment_refresh_allowed(
                            &acc_plat.environment,
                            &cand_plat.environment,
                            checkout_root,
                            extra_homebrew_roots,
                        );
                    if !host_refresh_ok {
                        return Err(rejected(format!(
                            "accepted platform {pkey:?} execution (program/toolchain_files/environment) for {:?} cannot be removed or altered",
                            required.name
                        )));
                    }
                }
            }
        }
    }

    // Source coverage monotonicity: for every accepted row whose source still
    // exists in the candidate tree:
    // - !ci_only MUST stay !ci_only and retain every accepted command (superset allowed)
    // - ci_only may stay ci_only (with non-empty reason) OR upgrade to !ci_only with commands
    for coverage in &accepted.source_coverage {
        if let Some(workflows) = candidate_workflows
            && !workflows.contains(&coverage.source)
        {
            continue;
        }
        let Some(current) = candidate
            .source_coverage
            .iter()
            .find(|row| row.source == coverage.source)
        else {
            return Err(rejected(format!(
                "existing workflow {:?} cannot be dropped from source_coverage",
                coverage.source
            )));
        };
        if coverage.ci_only {
            if current.ci_only {
                if !current.commands.is_empty()
                    || current
                        .reason
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                {
                    return Err(rejected(format!(
                        "ci_only workflow {:?} requires a nonempty reason and no local commands",
                        coverage.source
                    )));
                }
            } else if current.commands.is_empty() {
                return Err(rejected(format!(
                    "upgrading ci_only workflow {:?} to local coverage requires at least one required command",
                    coverage.source
                )));
            }
        } else if current.ci_only {
            return Err(rejected(format!(
                "locally mapped workflow {:?} cannot be downgraded to ci_only",
                coverage.source
            )));
        } else if !coverage
            .commands
            .iter()
            .all(|name| current.commands.contains(name))
        {
            return Err(rejected(format!(
                "locally mapped workflow {:?} must retain every accepted command",
                coverage.source
            )));
        }
    }
    Ok(())
}

/// Canonical deterministic digest for legacy `repo.pr-readiness.v1` bases that
/// declared `proof.commands` before `proof.repository_contract` existed (#2231).
pub fn legacy_accepted_commands_digest(
    accepted_commands: &[ProofDef],
) -> Result<String, PlanningFailure> {
    if accepted_commands.is_empty() {
        return Err(invalid(
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy accepted proof commands are empty",
        ));
    }
    super::readiness_evidence::digest(&(
        "repo.pr-readiness.legacy-accepted-commands.v1",
        accepted_commands,
    ))
    .map_err(|_| PlanningFailure::Serialization)
}

/// Validate that a candidate repository-contract bootstrap preserves every
/// existing accepted proof command (`name`, `command`, `args`), enforces
/// `required = true` on all candidate commands, declares valid execution and
/// source coverage for every accepted command, refuses `canonical_local_target`
/// downgrade/retargeting, and matches its reviewed command contract digest.
fn preserve_legacy_accepted_commands(
    accepted_commands: &[ProofDef],
    candidate_commands: &[ProofDef],
    candidate: &RepositoryContract,
) -> Result<(), PlanningFailure> {
    if accepted_commands.is_empty() {
        return Err(invalid(
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: accepted repository contract is missing and no accepted proof commands exist for legacy bootstrap",
        ));
    }
    if candidate.canonical_local_target {
        return Err(invalid(
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy repository-contract bootstrap cannot enable canonical_local_target",
        ));
    }
    if command_contract_digest(candidate_commands, candidate)? != candidate.reviewed_commands_digest
    {
        return Err(invalid(
            "STALE_COMMAND_CONTRACT: review commands, execution inputs and source coverage before updating the digest",
        ));
    }
    if candidate_commands.is_empty() || candidate_commands.len() > 256 {
        return Err(invalid(
            "a bounded nonempty required command set is mandatory",
        ));
    }
    let mut candidate_names = BTreeSet::new();
    for command in candidate_commands {
        if command.name.trim().is_empty()
            || command.command.trim().is_empty()
            || !command.required
            || !candidate_names.insert(command.name.clone())
        {
            return Err(invalid(
                "commands need unique nonempty names, programs and required=true",
            ));
        }
        let execution = candidate
            .executions
            .get(&command.name)
            .ok_or_else(|| invalid(format!("missing execution declaration: {}", command.name)))?;
        if (execution.directory != "." && !relative(&execution.directory))
            || execution.timeout_seconds == 0
            || execution.timeout_seconds > 7200
        {
            return Err(invalid(format!(
                "invalid explicit execution/toolchain/budget: {}",
                command.name
            )));
        }
        if execution.platforms.is_empty() {
            validate_execution_target(command, &execution.program, &execution.toolchain_files)?;
        } else {
            if !execution.program.is_empty() || !execution.toolchain_files.is_empty() {
                return Err(invalid(format!(
                    "mixed top-level and per-platform execution declarations are unsupported: {}",
                    command.name
                )));
            }
            for (platform_key, platform_exec) in &execution.platforms {
                if !is_valid_platform_key(platform_key) {
                    return Err(invalid(format!(
                        "UNSUPPORTED_PLATFORM_KEY: unknown execution platform key {platform_key:?} for {}",
                        command.name
                    )));
                }
                validate_execution_target(
                    command,
                    &platform_exec.program,
                    &platform_exec.toolchain_files,
                )?;
            }
        }
    }
    if candidate.source_coverage.is_empty() {
        return Err(invalid(
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy repository-contract bootstrap requires explicit source_coverage declarations",
        ));
    }
    let mut covered_commands = BTreeSet::new();
    for row in &candidate.source_coverage {
        if !relative(&row.source) || row.source == ".decapod/config.toml" {
            return Err(invalid(format!(
                "invalid source coverage path: {}",
                row.source
            )));
        }
        if row.ci_only {
            if !row.commands.is_empty() {
                return Err(invalid(format!(
                    "ci_only source coverage cannot also list local commands: {}",
                    row.source
                )));
            }
        } else {
            if row.commands.is_empty() {
                return Err(invalid(format!(
                    "source coverage entry must map to at least one required command: {}",
                    row.source
                )));
            }
            for name in &row.commands {
                if !candidate_names.contains(name) {
                    return Err(invalid(format!(
                        "source coverage references unknown command: {name}"
                    )));
                }
                covered_commands.insert(name.as_str());
            }
        }
    }
    for accepted in accepted_commands {
        let Some(current) = candidate_commands
            .iter()
            .find(|cmd| cmd.name == accepted.name)
        else {
            return Err(invalid(format!(
                "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy repository-contract bootstrap must preserve accepted proof command {:?}",
                accepted.name
            )));
        };
        if current.command != accepted.command || current.args != accepted.args || !current.required
        {
            return Err(invalid(format!(
                "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy repository-contract bootstrap cannot alter or weaken accepted proof command {:?}",
                accepted.name
            )));
        }
        if !covered_commands.contains(accepted.name.as_str()) {
            return Err(invalid(format!(
                "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: legacy repository-contract bootstrap must cover accepted proof command {:?} in source_coverage",
                accepted.name
            )));
        }
    }
    validate_non_verification_paths(candidate, candidate_commands, None)?;
    Ok(())
}

/// Kernel-verified, non-weakening `repo.pr-readiness.v1` proof reconciliation
/// of `.decapod/config.toml` (#2594).
///
/// Returns `Ok(summary)` only when `candidate_toml` differs from the accepted
/// base `accepted_toml` exclusively inside the `[proof]` reconciliation surface
/// and the change is one the Layer A transition verifier would itself admit:
///
/// - every top-level table other than `[proof]` (including `[security]`,
///   `[custody]`, `[governance]` and RBAC) is value-identical;
/// - inside `[proof]`, only `commands`, `repository_contract` and
///   `required_profile.reviewed_sources_digest` may change; the profile id
///   and every other proof key are value-identical;
/// - the accepted profile is `repo.pr-readiness.v1` and the candidate
///   contract's `reviewed_commands_digest` matches its own content;
/// - command names stay unique and the accepted command/execution/coverage
///   contract is preserved monotonically (ordering, additive commands and
///   refreshed digests are allowed; removals, weakened commands, altered
///   programs/arguments and immutable-boundary edits are not).
///
/// This never approves anything: `decapod validate` still recomputes the
/// discovered source inventory, executes every required command and enforces
/// the transition verifier. It only removes the write-path deadlock where the
/// agent is assigned reconciliation but cannot write the protected file.
#[cfg(test)]
pub(crate) fn verify_non_weakening_proof_reconciliation(
    accepted_toml: &[u8],
    candidate_toml: &[u8],
) -> Result<String, String> {
    verify_non_weakening_proof_reconciliation_at_base(accepted_toml, candidate_toml, None)
}

pub(crate) fn verify_non_weakening_proof_reconciliation_at_base(
    accepted_toml: &[u8],
    candidate_toml: &[u8],
    base_context: Option<(&Path, &str)>,
) -> Result<String, String> {
    let parse_value = |bytes: &[u8], label: &str| -> Result<toml::Table, String> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| format!("{label} .decapod/config.toml is not valid UTF-8"))?;
        text.parse::<toml::Table>()
            .map_err(|e| format!("{label} .decapod/config.toml is not valid TOML: {e}"))
    };
    let accepted_table = parse_value(accepted_toml, "accepted")?;
    let candidate_table = parse_value(candidate_toml, "candidate")?;

    let keys: BTreeSet<&String> = accepted_table
        .keys()
        .chain(candidate_table.keys())
        .collect();
    for key in keys {
        if key == "proof" {
            continue;
        }
        if accepted_table.get(key) != candidate_table.get(key) {
            return Err(format!(
                "top-level table [{key}] differs from the accepted base; only [proof] reconciliation is kernel-admissible"
            ));
        }
    }
    let empty = toml::Table::new();
    let proof_of = |table: &toml::Table| -> Result<toml::Table, String> {
        match table.get("proof") {
            None => Ok(empty.clone()),
            Some(toml::Value::Table(t)) => Ok(t.clone()),
            Some(_) => Err("[proof] must be a table".to_string()),
        }
    };
    let accepted_proof = proof_of(&accepted_table)?;
    let candidate_proof = proof_of(&candidate_table)?;
    let proof_keys: BTreeSet<&String> = accepted_proof
        .keys()
        .chain(candidate_proof.keys())
        .collect();
    for key in proof_keys {
        if matches!(
            key.as_str(),
            "commands" | "repository_contract" | "required_profile"
        ) {
            continue;
        }
        if accepted_proof.get(key) != candidate_proof.get(key) {
            return Err(format!(
                "[proof].{key} differs from the accepted base; it is not part of the reconciliation surface"
            ));
        }
    }
    let profile_of = |proof: &toml::Table| -> Option<toml::Table> {
        match proof.get("required_profile") {
            Some(toml::Value::Table(t)) => Some(t.clone()),
            _ => None,
        }
    };
    let (Some(mut accepted_profile), Some(mut candidate_profile)) =
        (profile_of(&accepted_proof), profile_of(&candidate_proof))
    else {
        return Err(
            "both accepted and candidate must declare [proof.required_profile]".to_string(),
        );
    };
    accepted_profile.remove("reviewed_sources_digest");
    candidate_profile.remove("reviewed_sources_digest");
    if accepted_profile != candidate_profile {
        return Err(
            "[proof.required_profile] may only change reviewed_sources_digest during reconciliation"
                .to_string(),
        );
    }

    let typed = |bytes: &[u8], label: &str| {
        super::validation_runtime::proof_configuration(bytes)
            .map_err(|e| format!("{label} proof configuration is invalid: {e}"))
    };
    let accepted = typed(accepted_toml, "accepted")?;
    let candidate = typed(candidate_toml, "candidate")?;
    if accepted
        .required_profile
        .as_ref()
        .is_none_or(|p| p.id != REQUIRED_PROFILE)
    {
        return Err(format!(
            "kernel reconciliation only applies to accepted {REQUIRED_PROFILE} profiles"
        ));
    }
    let contract = candidate
        .repository_contract
        .as_ref()
        .ok_or_else(|| "candidate [proof.repository_contract] is missing".to_string())?;
    let mut names = BTreeSet::new();
    for command in &candidate.commands {
        if command.name.trim().is_empty()
            || command.command.trim().is_empty()
            || !names.insert(command.name.trim().to_string())
        {
            return Err(
                "candidate proof commands need unique non-empty names and programs".to_string(),
            );
        }
    }
    let digest =
        command_contract_digest(&candidate.commands, contract).map_err(|e| e.to_string())?;
    if digest != contract.reviewed_commands_digest {
        return Err(format!(
            "STALE_COMMAND_CONTRACT: candidate reviewed_commands_digest does not match its commands, executions and coverage (computed {digest})"
        ));
    }
    let missing_legacy = base_context
        .map(|(root, base_sha)| missing_legacy_runner_commands(root, base_sha, &accepted.commands));
    match accepted.repository_contract.as_ref() {
        Some(accepted_contract) => preserve_accepted_monotonic(
            &candidate.commands,
            Some(contract),
            &accepted.commands,
            Some(accepted_contract),
            None,
            missing_legacy.as_ref(),
            base_context.map(|(root, _)| root),
            &[],
        ),
        None => {
            preserve_legacy_accepted_commands(&accepted.commands, &candidate.commands, contract)
        }
    }
    .map_err(|e| e.to_string())?;
    Ok(format!(
        "kernel-verified non-weakening {REQUIRED_PROFILE} proof reconciliation (commands={}, reviewed_commands_digest={})",
        candidate.commands.len(),
        contract.reviewed_commands_digest
    ))
}

/// Canonical deterministic policy-transition approval identifier bound to the
/// exact accepted base, candidate head, source-inventory digests, and
/// command-contract digests under scope `"repo.pr-readiness.v1"`.
pub fn repo_policy_transition_id(
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_sources_digest: &str,
    candidate_sources_digest: &str,
    accepted_commands_digest: &str,
    candidate_commands_digest: &str,
) -> Result<String, PlanningFailure> {
    let raw = super::readiness_evidence::digest(&(
        "repo.pr-readiness.policy-transition.v1",
        POLICY_TRANSITION_SCOPE,
        accepted_base_sha,
        candidate_head_sha,
        accepted_sources_digest,
        candidate_sources_digest,
        accepted_commands_digest,
        candidate_commands_digest,
    ))
    .map_err(|_| PlanningFailure::Serialization)?;
    Ok(raw.strip_prefix("sha256:").unwrap_or(&raw).to_string())
}

pub(crate) fn transition_id_from_config(
    base: &str,
    head: &str,
    accepted: &[u8],
    candidate: &[u8],
) -> Result<String, PlanningFailure> {
    let parse = |bytes| {
        super::validation_runtime::proof_configuration(bytes)
            .map_err(|_| invalid("POLICY_APPROVAL_CONFIG_INVALID"))
    };
    let accepted = parse(accepted)?;
    let candidate = parse(candidate)?;
    let accepted_profile = accepted
        .required_profile
        .filter(|profile| profile.id == REQUIRED_PROFILE)
        .ok_or_else(|| invalid("POLICY_APPROVAL_REPOSITORY_PROFILE_REQUIRED"))?;
    let candidate_profile = candidate
        .required_profile
        .filter(|profile| profile.id == REQUIRED_PROFILE)
        .ok_or_else(|| invalid("POLICY_APPROVAL_REPOSITORY_PROFILE_REQUIRED"))?;
    let candidate_contract = candidate
        .repository_contract
        .ok_or_else(|| invalid("POLICY_APPROVAL_REPOSITORY_PROFILE_REQUIRED"))?;
    let accepted_commands_digest = match accepted.repository_contract {
        Some(contract) => contract.reviewed_commands_digest,
        None => legacy_accepted_commands_digest(&accepted.commands)?,
    };
    repo_policy_transition_id(
        base,
        head,
        &accepted_profile.reviewed_sources_digest,
        &candidate_profile.reviewed_sources_digest,
        &accepted_commands_digest,
        &candidate_contract.reviewed_commands_digest,
    )
}

#[allow(dead_code)]
pub(crate) fn has_active_policy_transition_approval(
    checkout_root: &Path,
    transition_id: &str,
) -> Result<bool, PlanningFailure> {
    let Ok(main_root) = super::workspace::get_main_repo_root(checkout_root) else {
        return Ok(false);
    };
    let data_root = main_root.join(".decapod").join("data");
    if crate::core::state_runtime::is_state_project(checkout_root)
        || crate::core::state_runtime::is_state_project(&main_root)
    {
        return crate::plugins::policy::live_scoped_approval_ids_state(
            &data_root,
            transition_id,
            POLICY_TRANSITION_SCOPE,
        )
        .map(|ids| !ids.is_empty())
        .map_err(|e| invalid(format!("POLICY_APPROVAL_CHECK_FAILED: {e}")));
    }
    let db_path = crate::plugins::policy::policy_db_path(&data_root);
    match std::fs::symlink_metadata(&db_path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Ok(false),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            return Err(invalid(
                "POLICY_STORE_UNSAFE: canonical policy datastore must be a regular file",
            ));
        }
        Ok(_) => {}
    }
    if [checkout_root, main_root.as_path()]
        .into_iter()
        .any(|root| {
            transition_approval::git_object(root, &["ls-files", "-z", "--", ".decapod/data"])
                .map_or(true, |tracked| !tracked.is_empty())
        })
    {
        return Err(invalid(
            "POLICY_STORE_UNSAFE: canonical policy data must be outside tracked repository content",
        ));
    }
    let Some(db_str) = db_path.to_str() else {
        return Err(invalid(
            "POLICY_STORE_UNSAFE: canonical policy datastore path is not valid UTF-8",
        ));
    };
    let conn = super::db::db_connect_for_validate(db_str)
        .map_err(|e| invalid(format!("POLICY_STORE_UNAVAILABLE: {e}")))?;
    crate::plugins::policy::has_live_scoped_approval_on_conn(
        &conn,
        transition_id,
        POLICY_TRANSITION_SCOPE,
    )
    .map_err(|e| invalid(format!("POLICY_APPROVAL_CHECK_FAILED: {e}")))
}

/// Schema of the single machine-readable decision request returned when a
/// `repo.pr-readiness.v1` transition cannot be proven monotonic (#2594).
pub const TRANSITION_DECISION_REQUEST_SCHEMA: &str =
    "decapod.policy-transition-decision-request.v1";

#[derive(Debug, Serialize)]
struct TransitionDecisionRequest<'a> {
    schema: &'static str,
    scope: &'static str,
    transition_id: &'a str,
    accepted_base_sha: &'a str,
    candidate_head_sha: &'a str,
    accepted_sources_digest: &'a str,
    candidate_sources_digest: &'a str,
    accepted_commands_digest: &'a str,
    candidate_commands_digest: &'a str,
    reason: String,
    /// Accepted verifier paths already absent at the accepted base: inherited
    /// defects, reported separately from candidate changes.
    inherited_missing_verifier_paths: Vec<String>,
    required_authority: &'static str,
    pre_pr_carriers: &'static [&'static str],
    resume: &'static str,
}

/// Relative file paths an accepted command invokes (program or arguments) that
/// do not exist as regular blobs or trees at the accepted base (#2594, #2587).
/// Glob/wildcard patterns (for example `-p test_*.py`) are matcher arguments,
/// never literal repository paths, and are ignored.
fn missing_legacy_runner_entries(
    checkout_root: &Path,
    accepted_base_sha: &str,
    accepted_commands: &[ProofDef],
) -> Vec<(String, String)> {
    let looks_like_path = |token: &str| {
        let token = token.trim();
        !token.is_empty()
            && !token.starts_with('-')
            && !token.starts_with('/')
            && !token.contains('=')
            && !token.contains("://")
            && !token.contains(['*', '?', '[', ']'])
            && (token.contains('/')
                || [".py", ".sh", ".js", ".mjs", ".cjs", ".ts", ".rb", ".pl"]
                    .iter()
                    .any(|ext| token.ends_with(ext)))
            && relative(token.trim_start_matches("./"))
    };
    let mut missing = BTreeSet::new();
    for command in accepted_commands {
        for token in
            std::iter::once(command.command.as_str()).chain(command.args.iter().map(String::as_str))
        {
            if !looks_like_path(token) {
                continue;
            }
            let path = token.trim().trim_start_matches("./");
            if !git_entry_exists_at_rev(checkout_root, accepted_base_sha, path) {
                missing.insert((command.name.clone(), path.to_string()));
            }
        }
    }
    missing.into_iter().collect()
}

pub(crate) fn intact_accepted_commands(
    checkout_root: &Path,
    accepted_base_sha: &str,
    accepted_commands: &[ProofDef],
) -> Vec<ProofDef> {
    let missing =
        missing_legacy_runner_commands(checkout_root, accepted_base_sha, accepted_commands);
    accepted_commands
        .iter()
        .filter(|cmd| !missing.contains(&cmd.name))
        .cloned()
        .collect()
}

fn inherited_missing_verifier_paths(
    checkout_root: &Path,
    accepted_base_sha: &str,
    accepted_commands: &[ProofDef],
) -> Vec<String> {
    missing_legacy_runner_entries(checkout_root, accepted_base_sha, accepted_commands)
        .into_iter()
        .map(|(name, path)| format!("{name}: {path}"))
        .collect()
}

fn missing_legacy_runner_commands(
    checkout_root: &Path,
    accepted_base_sha: &str,
    accepted_commands: &[ProofDef],
) -> BTreeSet<String> {
    missing_legacy_runner_entries(checkout_root, accepted_base_sha, accepted_commands)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// Independently verified decision admitting a non-monotonic transition for the
/// exact `transition_id` (#2594). Fail-closed: every error is a denial, receipts
/// are re-verified against authority outside the candidate tree, and plain
/// local approval rows (which a core-trust agent could record) never count.
fn independent_transition_approval(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    transition_id: &str,
    approval: &transition_approval::ApprovalInput,
) -> bool {
    if let Some(envelope) = approval.signed.as_ref() {
        return envelope.to_str().is_some_and(|text| {
            transition_approval::verify_signed_transition_envelope(
                checkout_root,
                accepted_base_sha,
                transition_id,
                text.trim().as_bytes(),
                approval.ci_local,
            )
        });
    }
    if approval.ci_local {
        return false;
    }
    let Ok(main_root) = super::workspace::get_main_repo_root(checkout_root) else {
        return false;
    };
    let (active_ids, receipts) = if crate::core::state_runtime::is_state_project(checkout_root)
        || crate::core::state_runtime::is_state_project(&main_root)
    {
        let data_root = main_root.join(".decapod").join("data");
        let Ok(active_ids) = crate::plugins::policy::live_scoped_approval_ids_state(
            &data_root,
            transition_id,
            POLICY_TRANSITION_SCOPE,
        ) else {
            return false;
        };
        if active_ids.is_empty() {
            return false;
        }
        let Ok(receipts) =
            crate::plugins::policy::consumed_transition_receipts_state(&data_root, transition_id)
        else {
            return false;
        };
        (active_ids, receipts)
    } else {
        let db_path =
            crate::plugins::policy::policy_db_path(&main_root.join(".decapod").join("data"));
        match std::fs::symlink_metadata(&db_path) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
            _ => return false,
        }
        if [checkout_root, main_root.as_path()]
            .into_iter()
            .any(|root| {
                transition_approval::git_object(root, &["ls-files", "-z", "--", ".decapod/data"])
                    .map_or(true, |tracked| !tracked.is_empty())
            })
        {
            return false;
        }
        let Some(db_str) = db_path.to_str() else {
            return false;
        };
        let Ok(conn) = super::db::db_connect_for_validate(db_str) else {
            return false;
        };
        let Ok(active_ids) = crate::plugins::policy::live_scoped_approval_ids_on_conn(
            &conn,
            transition_id,
            POLICY_TRANSITION_SCOPE,
        ) else {
            return false;
        };
        if active_ids.is_empty() {
            return false;
        }
        let Ok(receipts) =
            crate::plugins::policy::consumed_transition_receipts_on_conn(&conn, transition_id)
        else {
            return false;
        };
        (active_ids, receipts)
    };
    let Ok(head_tree_oid) = transition_approval::git_rev_text(
        checkout_root,
        &[
            "rev-parse",
            "--verify",
            &format!("{candidate_head_sha}^{{tree}}"),
        ],
    ) else {
        return false;
    };
    for receipt in receipts
        .iter()
        .filter(|r| active_ids.contains(&r.approval_id))
    {
        let subject = &receipt.decision_subject;
        if subject.scope != POLICY_TRANSITION_SCOPE
            || !subject.transition_id.eq_ignore_ascii_case(transition_id)
            || !subject.base_sha.eq_ignore_ascii_case(accepted_base_sha)
            || !subject.head_sha.eq_ignore_ascii_case(candidate_head_sha)
            || !subject.tree_oid.eq_ignore_ascii_case(&head_tree_oid)
        {
            continue;
        }
        let resolved = transition_approval::ResolvedTransitionSubject {
            repo: subject.repo.clone(),
            base_sha: accepted_base_sha.to_string(),
            head_sha: candidate_head_sha.to_string(),
            tree_oid: head_tree_oid.clone(),
            transition_id: transition_id.to_string(),
        };
        let verified = match receipt.authority_basis.as_str() {
            "ed25519_signed_receipt" => {
                receipt
                    .signed_envelope_json
                    .as_deref()
                    .is_some_and(|envelope| {
                        transition_approval::verify_signed_transition_envelope(
                            checkout_root,
                            accepted_base_sha,
                            transition_id,
                            envelope.as_bytes(),
                            false,
                        )
                    })
            }
            "github_pr_review" => receipt
                .github_pr_number
                .zip(receipt.github_review_id)
                .and_then(|(pr, review)| {
                    transition_approval::verify_github_pr_review(
                        checkout_root,
                        &resolved,
                        POLICY_TRANSITION_SCOPE,
                        pr,
                        Some(review),
                    )
                    .ok()
                })
                .is_some_and(|live| live.receipt_digest == receipt.receipt_digest),
            "cloud_governance_decision" => receipt
                .cloud_decision_id
                .as_deref()
                .and_then(|id| {
                    transition_approval::verify_cloud_receipt(
                        checkout_root,
                        &resolved,
                        POLICY_TRANSITION_SCOPE,
                        Some(id),
                    )
                    .ok()
                })
                .is_some_and(|live| live.receipt_digest == receipt.receipt_digest),
            _ => false,
        };
        if verified {
            return true;
        }
    }
    false
}

/// Deterministic, non-circular, machine-adjudicated verification of accepted
/// `repo.pr-readiness.v1` contract transitions (#2294, #1949, #2818).
///
/// Layer A enforces strict self-consistency, immutable authority boundaries,
/// target monotonicity, command/execution monotonicity, and source-coverage
/// monotonicity fail-closed with zero human authorization ceremonies.
/// Layer B computes the accepted command verifier closure and returns
/// `TransitionExecutionMode::DualRootRequired` whenever any accepted verifier
/// entrypoint, static verifier helper, or invoked `package.json` script changed
/// between `accepted_base_sha` and `candidate_head_sha`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_accepted_transition_mode(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_profile: Option<&ProfileDeclaration>,
    candidate_profile: Option<&ProfileDeclaration>,
    accepted_commands: &[ProofDef],
    candidate_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
    candidate_contract: Option<&RepositoryContract>,
    approval: transition_approval::ApprovalInput,
) -> Result<TransitionExecutionMode, PlanningFailure> {
    verify_accepted_transition_mode_with_contract_transitions(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        accepted_profile,
        candidate_profile,
        accepted_commands,
        candidate_commands,
        accepted_contract,
        candidate_contract,
        approval,
        ContractTransitionInputs::default(),
    )
}

/// Layer A + Layer B transition verification with auditable owner-authorized
/// `decapod.contract-transition.v1` retirement evaluation (#2818).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_accepted_transition_mode_with_contract_transitions(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_profile: Option<&ProfileDeclaration>,
    candidate_profile: Option<&ProfileDeclaration>,
    accepted_commands: &[ProofDef],
    candidate_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
    candidate_contract: Option<&RepositoryContract>,
    approval: transition_approval::ApprovalInput,
    contract_transitions: ContractTransitionInputs<'_>,
) -> Result<TransitionExecutionMode, PlanningFailure> {
    if accepted_profile.is_some_and(|p| p.id == super::readiness_profile::REQUIRED_PROFILE)
        && candidate_profile.is_some_and(|p| p.id == REQUIRED_PROFILE)
    {
        return Err(invalid(
            "REQUIRED_PROFILE_DOWNGRADE: the accepted target requires Decapod's strict source-CI proof",
        ));
    }
    let Some(accepted_decl) = accepted_profile.filter(|p| p.id == REQUIRED_PROFILE) else {
        return Ok(TransitionExecutionMode::BaseVerifierIntact);
    };
    let Some(candidate_decl) = candidate_profile.filter(|p| p.id == REQUIRED_PROFILE) else {
        return Err(invalid(
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: another profile cannot replace accepted repository-local checks",
        ));
    };
    let candidate = candidate_contract.ok_or_else(|| {
        invalid("ACCEPTED_REPOSITORY_CONTRACT_CHANGED: preserve the accepted local checks, execution declarations and coverage; candidate repository_contract is missing")
    })?;

    let mut blob_cache = BTreeMap::new();
    let base_tree =
        compute_git_tree_source_inventory(checkout_root, accepted_base_sha, &mut blob_cache)
            .ok_or_else(|| {
                invalid(
                    "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: could not inspect accepted base source inventory",
                )
            })?;
    let head_tree =
        compute_git_tree_source_inventory(checkout_root, candidate_head_sha, &mut blob_cache)
            .ok_or_else(|| {
                invalid(
                    "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: could not inspect candidate head source inventory",
                )
            })?;

    // Layer A.1: Strict digest reconciliation before transition adjudication.
    if head_tree.inventory.digest()? != candidate_decl.reviewed_sources_digest {
        return Err(PlanningFailure::SourceContractChanged);
    }
    if command_contract_digest(candidate_commands, candidate)? != candidate.reviewed_commands_digest
    {
        return Err(invalid(
            "STALE_COMMAND_CONTRACT: review commands, execution inputs and source coverage before updating the digest",
        ));
    }

    // Layer A.2: Monotonic non-weakening transition adjudication. Non-weakening
    // transitions never require a human ceremony. A transition that cannot be
    // proven monotonic (for example replacing an accepted verifier whose legacy
    // runner is missing) is admitted only by an independently verified decision
    // bound to the exact transition; otherwise the agent receives one
    // machine-readable decision request (#2594).
    let missing_legacy =
        missing_legacy_runner_commands(checkout_root, accepted_base_sha, accepted_commands);
    let monotonic = match accepted_contract {
        None => preserve_legacy_accepted_commands(accepted_commands, candidate_commands, candidate),
        Some(accepted) => {
            let candidate_workflows: BTreeSet<String> = head_tree
                .entries
                .keys()
                .filter(|path| super::init_reconciliation::is_workflow(path))
                .cloned()
                .collect();
            preserve_accepted_monotonic(
                candidate_commands,
                Some(candidate),
                accepted_commands,
                Some(accepted),
                Some(&candidate_workflows),
                Some(&missing_legacy),
                Some(checkout_root),
                &[],
            )
        }
    };
    let mut externally_approved = false;
    if let Err(failure) = monotonic {
        let accepted_commands_digest = match accepted_contract {
            Some(accepted) => accepted.reviewed_commands_digest.clone(),
            None => legacy_accepted_commands_digest(accepted_commands)?,
        };
        let transition_id = repo_policy_transition_id(
            accepted_base_sha,
            candidate_head_sha,
            &accepted_decl.reviewed_sources_digest,
            &candidate_decl.reviewed_sources_digest,
            &accepted_commands_digest,
            &candidate.reviewed_commands_digest,
        )?;
        if !independent_transition_approval(
            checkout_root,
            accepted_base_sha,
            candidate_head_sha,
            &transition_id,
            &approval,
        ) {
            let request = TransitionDecisionRequest {
                schema: TRANSITION_DECISION_REQUEST_SCHEMA,
                scope: POLICY_TRANSITION_SCOPE,
                transition_id: &transition_id,
                accepted_base_sha,
                candidate_head_sha,
                accepted_sources_digest: &accepted_decl.reviewed_sources_digest,
                candidate_sources_digest: &candidate_decl.reviewed_sources_digest,
                accepted_commands_digest: &accepted_commands_digest,
                candidate_commands_digest: &candidate.reviewed_commands_digest,
                reason: failure.to_string(),
                inherited_missing_verifier_paths: inherited_missing_verifier_paths(
                    checkout_root,
                    accepted_base_sha,
                    accepted_commands,
                ),
                required_authority: "independent maintainer decision: Ed25519 receipt signed by a key trusted at the accepted base (.decapod/repository-policy-signers.json, or the machine-local maintainer-signers.json outside CI), or a live Decapod Cloud / GitHub maintainer decision; candidate content can never approve itself",
                pre_pr_carriers: &[
                    "decapod govern policy consume --transition-id <transition_id> --receipt <signed-receipt.json>",
                    "decapod govern policy request --transition-id <transition_id> (Decapod Cloud repositories)",
                    "DECAPOD_REPO_TRANSITION_APPROVAL=<signed-receipt-json> decapod validate",
                ],
                resume: "After the decision is consumed, rerun `decapod validate` on the unchanged candidate; any change to base, head, sources or commands produces a new transition_id and requires a new decision.",
            };
            let json =
                serde_json::to_string(&request).map_err(|_| PlanningFailure::Serialization)?;
            return Err(PlanningFailure::InvalidPlan(format!(
                "{failure} POLICY_TRANSITION_DECISION_REQUIRED: {json}"
            )));
        }
        externally_approved = true;
    }

    // Layer A.3: Full candidate contract self-consistency (cycles, workflows, schemas).
    validate_contract(
        candidate_decl,
        &head_tree.inventory,
        candidate_commands,
        candidate,
    )?;

    // Layer B: Accepted command verifier closure & dual-root mode determination.
    // Scope `missing_legacy` strictly per command (#2587): an unrelated command
    // whose legacy runner was absent at the base MUST NEVER disable Layer B
    // dual-root protection for intact accepted commands.
    let intact_commands: Vec<ProofDef> = accepted_commands
        .iter()
        .filter(|cmd| !missing_legacy.contains(&cmd.name))
        .cloned()
        .collect();
    if externally_approved || intact_commands.is_empty() {
        return Ok(TransitionExecutionMode::BaseVerifierIntact);
    }
    let (mut base_verifier_paths, overlay_package_json_scripts) =
        compute_dual_root_verifier_changes(
            checkout_root,
            accepted_base_sha,
            candidate_head_sha,
            &base_tree,
            &head_tree,
            &intact_commands,
            accepted_contract,
        );

    // Layer B.1 (#2818): Fail-closed evaluation of owner-authorized
    // `decapod.contract-transition.v1` retirements. Exclude ONLY verified
    // `retired_verifier_path` entries from `base_verifier_paths` while leaving
    // every unaffected sibling verifier path overlaid and enforced in Pass 1.
    let applied_contract_transitions = resolve_verified_contract_transitions(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        &head_tree,
        candidate_commands,
        candidate,
        contract_transitions,
        &base_verifier_paths,
    )?;
    for applied in &applied_contract_transitions {
        base_verifier_paths.remove(&applied.retired_verifier_path);
    }

    // Reject unapproved rollbacks or deletions of previously accepted verifier files (#2587).
    if let Some(rollback_reason) = detect_accepted_verifier_rollbacks(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        &base_verifier_paths,
    ) {
        let accepted_commands_digest = match accepted_contract {
            Some(accepted) => accepted.reviewed_commands_digest.clone(),
            None => legacy_accepted_commands_digest(accepted_commands)?,
        };
        let transition_id = repo_policy_transition_id(
            accepted_base_sha,
            candidate_head_sha,
            &accepted_decl.reviewed_sources_digest,
            &candidate_decl.reviewed_sources_digest,
            &accepted_commands_digest,
            &candidate.reviewed_commands_digest,
        )?;
        if !independent_transition_approval(
            checkout_root,
            accepted_base_sha,
            candidate_head_sha,
            &transition_id,
            &approval,
        ) {
            let request = TransitionDecisionRequest {
                schema: TRANSITION_DECISION_REQUEST_SCHEMA,
                scope: POLICY_TRANSITION_SCOPE,
                transition_id: &transition_id,
                accepted_base_sha,
                candidate_head_sha,
                accepted_sources_digest: &accepted_decl.reviewed_sources_digest,
                candidate_sources_digest: &candidate_decl.reviewed_sources_digest,
                accepted_commands_digest: &accepted_commands_digest,
                candidate_commands_digest: &candidate.reviewed_commands_digest,
                reason: rollback_reason.clone(),
                inherited_missing_verifier_paths: inherited_missing_verifier_paths(
                    checkout_root,
                    accepted_base_sha,
                    accepted_commands,
                ),
                required_authority: "independent maintainer decision: Ed25519 receipt signed by a key trusted at the accepted base (.decapod/repository-policy-signers.json, or the machine-local maintainer-signers.json outside CI), or a live Decapod Cloud / GitHub maintainer decision; candidate content can never approve itself",
                pre_pr_carriers: &[
                    "decapod govern policy consume --transition-id <transition_id> --receipt <signed-receipt.json>",
                    "decapod govern policy request --transition-id <transition_id> (Decapod Cloud repositories)",
                    "DECAPOD_REPO_TRANSITION_APPROVAL=<signed-receipt-json> decapod validate",
                ],
                resume: "After the decision is consumed, rerun `decapod validate` on the unchanged candidate; any change to base, head, sources or commands produces a new transition_id and requires a new decision.",
            };
            let json =
                serde_json::to_string(&request).map_err(|_| PlanningFailure::Serialization)?;
            return Err(PlanningFailure::InvalidPlan(format!(
                "{rollback_reason} POLICY_TRANSITION_DECISION_REQUIRED: {json}"
            )));
        }
        return Ok(TransitionExecutionMode::BaseVerifierIntact);
    }
    if base_verifier_paths.is_empty()
        && !overlay_package_json_scripts
        && applied_contract_transitions.is_empty()
    {
        Ok(TransitionExecutionMode::BaseVerifierIntact)
    } else {
        Ok(TransitionExecutionMode::DualRootRequired {
            base_verifier_paths,
            overlay_package_json_scripts,
            applied_contract_transitions,
        })
    }
}

/// Enforce monotonic non-weakening `repo.pr-readiness.v1` transitions (#2294, #1949).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_accepted_transition(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_profile: Option<&ProfileDeclaration>,
    candidate_profile: Option<&ProfileDeclaration>,
    accepted_commands: &[ProofDef],
    candidate_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
    candidate_contract: Option<&RepositoryContract>,
    approval: transition_approval::ApprovalInput,
) -> Result<(), PlanningFailure> {
    verify_accepted_transition_mode(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        accepted_profile,
        candidate_profile,
        accepted_commands,
        candidate_commands,
        accepted_contract,
        candidate_contract,
        approval,
    )
    .map(|_| ())
}

/// Enforce monotonic non-weakening `repo.pr-readiness.v1` transitions together
/// with auditable `decapod.contract-transition.v1` retirements (#2818).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_accepted_transition_with_contract_transitions(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_profile: Option<&ProfileDeclaration>,
    candidate_profile: Option<&ProfileDeclaration>,
    accepted_commands: &[ProofDef],
    candidate_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
    candidate_contract: Option<&RepositoryContract>,
    approval: transition_approval::ApprovalInput,
    contract_transitions: ContractTransitionInputs<'_>,
) -> Result<(), PlanningFailure> {
    verify_accepted_transition_mode_with_contract_transitions(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        accepted_profile,
        candidate_profile,
        accepted_commands,
        candidate_commands,
        accepted_contract,
        candidate_contract,
        approval,
        contract_transitions,
    )
    .map(|_| ())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitTreeEntry {
    mode: String,
    oid: String,
    size: usize,
}

#[derive(Debug, Clone)]
struct GitTreeInventory {
    inventory: SourceInventory,
    entries: BTreeMap<String, GitTreeEntry>,
}

fn is_regular_git_mode(mode: &str) -> bool {
    mode == "100644" || mode == "100755"
}

fn is_valid_inventory_path(path: &str) -> bool {
    !path.is_empty()
        && path != ".decapod/config.toml"
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn source_discovery_roots() -> BTreeSet<&'static str> {
    super::init_reconciliation::SOURCE_DIRECTORIES
        .iter()
        .copied()
        .chain(super::init_reconciliation::SOURCE_FILES.iter().copied())
        .chain(
            super::readiness_profile::catalog_source_paths()
                .iter()
                .copied(),
        )
        .collect()
}

fn source_root_ancestors(roots: &BTreeSet<&str>) -> Vec<String> {
    let mut ancestors = BTreeSet::new();
    for root in roots {
        let mut cursor = *root;
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            ancestors.insert(parent.to_owned());
            cursor = parent;
        }
    }
    ancestors.into_iter().collect()
}

fn relative_depth_under_roots(path: &str, roots: &BTreeSet<&str>) -> Option<usize> {
    if roots.contains(path) {
        return Some(0);
    }
    let mut best: Option<usize> = None;
    for root in roots {
        if let Some(tail) = path
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            let depth = tail.split('/').count();
            best = Some(best.map_or(depth, |current| current.min(depth)));
        }
    }
    best
}

/// Compute the committed Git tree source-inventory digest at `rev` for
/// transition diagnostics (`#2760`).
pub(crate) fn compute_git_tree_sources_digest(checkout_root: &Path, rev: &str) -> Option<String> {
    let mut blob_cache = BTreeMap::new();
    let tree = compute_git_tree_source_inventory(checkout_root, rev, &mut blob_cache)?;
    tree.inventory.digest().ok()
}

fn compute_git_tree_source_inventory(
    checkout_root: &Path,
    rev: &str,
    blob_cache: &mut BTreeMap<String, (usize, String)>,
) -> Option<GitTreeInventory> {
    use super::init_reconciliation::{
        MAX_DEPTH, MAX_ENTRIES, MAX_FILE_BYTES, MAX_TOTAL_BYTES, TOOLCHAIN_ALIAS, TOOLCHAIN_TARGET,
    };
    use sha2::{Digest, Sha256};

    let roots = source_discovery_roots();
    if roots.contains(".decapod/config.toml") {
        return None;
    }

    // Reject any symlink or submodule ancestor above discovery roots.
    // Group by component depth so no ancestor/descendant pair appears in the
    // same `git ls-tree` call (which would cause Git to list child entries).
    let ancestors = source_root_ancestors(&roots);
    let mut ancestors_by_depth: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for ancestor in &ancestors {
        let depth = ancestor.matches('/').count();
        ancestors_by_depth
            .entry(depth)
            .or_default()
            .push(ancestor.as_str());
    }
    for group in ancestors_by_depth.values() {
        let mut ancestor_args: Vec<&str> = vec!["ls-tree", "-z", rev, "--"];
        ancestor_args.extend(group.iter().copied());
        let ancestor_raw = transition_approval::git_object(checkout_root, &ancestor_args).ok()?;
        for record in ancestor_raw.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let text = std::str::from_utf8(record).ok()?;
            let (header, _) = text.split_once('\t')?;
            let mode = header.split_whitespace().next()?;
            if mode != "040000" {
                return None;
            }
        }
    }

    let mut tree_args: Vec<&str> = vec!["ls-tree", "-r", "-l", "-z", rev, "--"];
    tree_args.extend(roots.iter().copied());
    let tree_raw = transition_approval::git_object(checkout_root, &tree_args).ok()?;

    let mut entries = BTreeMap::new();
    let mut visited_dirs = BTreeSet::new();
    let mut total_bytes: usize = 0;

    for record in tree_raw.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let text = std::str::from_utf8(record).ok()?;
        let (header, path) = text.split_once('\t')?;
        if !is_valid_inventory_path(path) {
            return None;
        }
        let mut parts = header.split_whitespace();
        let mode = parts.next()?;
        let obj_type = parts.next()?;
        let oid = parts.next()?;
        let size_str = parts.next()?;
        if parts.next().is_some() || obj_type != "blob" {
            return None;
        }
        let is_alias = mode == "120000" && path == TOOLCHAIN_ALIAS;
        if !is_regular_git_mode(mode) && !is_alias {
            return None;
        }
        let depth = relative_depth_under_roots(path, &roots)?;
        if depth > MAX_DEPTH {
            return None;
        }
        let size: usize = size_str.parse().ok()?;
        if size > MAX_FILE_BYTES {
            return None;
        }
        total_bytes = total_bytes.checked_add(size)?;
        if total_bytes > MAX_TOTAL_BYTES {
            return None;
        }

        // Count intermediate directories visited under matching discovery roots.
        for root in &roots {
            if let Some(tail) = path
                .strip_prefix(root)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                visited_dirs.insert((*root).to_owned());
                let mut acc = (*root).to_owned();
                let components: Vec<&str> = tail.split('/').collect();
                for dir in &components[..components.len().saturating_sub(1)] {
                    acc.push('/');
                    acc.push_str(dir);
                    visited_dirs.insert(acc.clone());
                }
            }
        }

        entries.insert(
            path.to_owned(),
            GitTreeEntry {
                mode: mode.to_owned(),
                oid: oid.to_owned(),
                size,
            },
        );
        if entries.len().saturating_add(visited_dirs.len()) > MAX_ENTRIES {
            return None;
        }
    }

    let mut files = BTreeMap::new();
    for (path, entry) in &entries {
        if entry.mode == "120000" {
            if path != TOOLCHAIN_ALIAS {
                return None;
            }
            let target_entry = entries.get(TOOLCHAIN_TARGET)?;
            if !is_regular_git_mode(&target_entry.mode) {
                return None;
            }
            let link_bytes =
                transition_approval::git_object(checkout_root, &["cat-file", "blob", &entry.oid])
                    .ok()?;
            if link_bytes.len() != entry.size || link_bytes != TOOLCHAIN_TARGET.as_bytes() {
                return None;
            }
            files.insert(
                path.clone(),
                format!("sha256:{:x}", Sha256::digest(&link_bytes)),
            );
            continue;
        }
        let digest = if let Some((cached_size, cached_digest)) = blob_cache.get(&entry.oid) {
            if *cached_size != entry.size {
                return None;
            }
            cached_digest.clone()
        } else {
            let bytes =
                transition_approval::git_object(checkout_root, &["cat-file", "blob", &entry.oid])
                    .ok()?;
            if bytes.len() != entry.size || bytes.len() > MAX_FILE_BYTES {
                return None;
            }
            let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
            blob_cache.insert(entry.oid.clone(), (bytes.len(), digest.clone()));
            digest
        };
        files.insert(path.clone(), digest);
    }

    Some(GitTreeInventory {
        inventory: SourceInventory { files },
        entries,
    })
}

fn read_bounded_utf8_blob(checkout_root: &Path, entry: &GitTreeEntry) -> Option<String> {
    if !is_regular_git_mode(&entry.mode) || entry.size > super::init_reconciliation::MAX_FILE_BYTES
    {
        return None;
    }
    let bytes =
        transition_approval::git_object(checkout_root, &["cat-file", "blob", &entry.oid]).ok()?;
    if bytes.len() != entry.size {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn compute_inventory_diff_paths(
    base_tree: &GitTreeInventory,
    head_tree: &GitTreeInventory,
) -> Vec<String> {
    let all_paths: BTreeSet<&str> = base_tree
        .entries
        .keys()
        .chain(head_tree.entries.keys())
        .map(String::as_str)
        .collect();
    let mut changed = Vec::new();
    for path in all_paths {
        let base_entry = base_tree.entries.get(path);
        let head_entry = head_tree.entries.get(path);
        let base_digest = base_tree.inventory.files.get(path);
        let head_digest = head_tree.inventory.files.get(path);
        let differs = match (base_entry, head_entry) {
            (Some(b), Some(h)) => b.mode != h.mode || b.oid != h.oid || base_digest != head_digest,
            _ => true,
        };
        if differs {
            changed.push(path.to_owned());
        }
    }
    changed
}

pub(crate) fn changed_inventory_paths_between(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
) -> Vec<String> {
    let mut blob_cache = BTreeMap::new();
    let Some(base_tree) =
        compute_git_tree_source_inventory(checkout_root, accepted_base_sha, &mut blob_cache)
    else {
        return Vec::new();
    };
    let Some(head_tree) =
        compute_git_tree_source_inventory(checkout_root, candidate_head_sha, &mut blob_cache)
    else {
        return Vec::new();
    };
    compute_inventory_diff_paths(&base_tree, &head_tree)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManifestEcosystem {
    Rust,
    Node,
    Python,
    Go,
    Container,
    ReleaseMetadata,
}

fn routine_manifest_ecosystem(path: &str) -> Option<ManifestEcosystem> {
    match path {
        "Cargo.toml" | "Cargo.lock" => Some(ManifestEcosystem::Rust),
        "package.json" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" => {
            Some(ManifestEcosystem::Node)
        }
        "pyproject.toml" | "requirements.txt" | "uv.lock" | "poetry.lock" => {
            Some(ManifestEcosystem::Python)
        }
        "go.mod" | "go.sum" => Some(ManifestEcosystem::Go),
        "Dockerfile" => Some(ManifestEcosystem::Container),
        "dist-workspace.toml"
        | "dist.toml"
        | ".github/release.toml"
        | "release-plz.toml"
        | "cliff.toml"
        | ".releaserc"
        | ".releaserc.json"
        | "release-please-config.json"
        | "release-please-manifest.json" => Some(ManifestEcosystem::ReleaseMetadata),
        _ => None,
    }
}

fn ecosystem_is_coupled_to_text(ecosystem: ManifestEcosystem, text: &str) -> bool {
    let commands: &[&str] = match ecosystem {
        ManifestEcosystem::Rust => &[
            "cargo",
            "rustc",
            "rustup",
            "rustdoc",
            "clippy",
            "cargo-clippy",
            "cargo-nextest",
            "cargo-test",
            "cargo-check",
            "cargo-audit",
            "cargo-deny",
            "bazel",
            "bazelisk",
        ],
        ManifestEcosystem::Node => &[
            "npm",
            "npx",
            "node",
            "nodejs",
            "yarn",
            "pnpm",
            "bun",
            "deno",
            "tsx",
            "vitest",
            "jest",
            "mocha",
            "eslint",
            "tsc",
            "playwright",
            "turbo",
            "nx",
            "biome",
            "webpack",
            "vite",
        ],
        ManifestEcosystem::Python => &[
            "python", "python3", "pytest", "uv", "poetry", "pip", "pip3", "ruff", "mypy", "tox",
            "nox", "hatch", "pdm", "flake8", "black", "pyright", "unittest",
        ],
        ManifestEcosystem::Go => &["go", "gofmt", "golangci-lint", "staticcheck", "govulncheck"],
        ManifestEcosystem::Container => &[
            "docker",
            "podman",
            "buildah",
            "nerdctl",
            "hadolint",
            "kaniko",
            "docker-compose",
            "compose",
        ],
        ManifestEcosystem::ReleaseMetadata => &[],
    };
    if commands.is_empty() {
        return false;
    }
    text.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '\'' | '"'
                    | '`'
                    | ','
                    | ';'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '='
                    | ':'
                    | '|'
                    | '&'
            )
    })
    .filter(|token| !token.is_empty())
    .any(|token| {
        let cmd = token
            .rsplit('/')
            .next()
            .unwrap_or(token)
            .to_ascii_lowercase();
        commands.contains(&cmd.as_str())
    })
}

fn is_non_ci_helper_path(path: &str) -> bool {
    const HELPER_PREFIXES: [&str; 4] = [
        "scripts/",
        "assets/scripts/",
        "assets/tools/",
        "assets/build/",
    ];
    HELPER_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
        && !super::init_reconciliation::is_workflow(path)
        && !super::init_reconciliation::SOURCE_FILES.contains(&path)
        && !super::readiness_profile::catalog_source_paths().contains(&path)
}

fn path_matches_accepted_non_verification(
    path: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: &RepositoryContract,
) -> bool {
    if accepted_contract.non_verification_paths.is_empty()
        || path == ".decapod/config.toml"
        || path.starts_with(".decapod/")
        || super::init_reconciliation::is_workflow(path)
        || path_is_directly_referenced_in_contract(path, accepted_commands, accepted_contract)
    {
        return false;
    }
    accepted_contract
        .non_verification_paths
        .iter()
        .any(|pattern| matches_shared_input(pattern, path))
}

fn is_candidate_non_proof_path(
    path: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: &RepositoryContract,
) -> bool {
    if path_matches_accepted_non_verification(path, accepted_commands, accepted_contract) {
        return true;
    }
    if is_non_ci_helper_path(path) {
        return true;
    }
    let Some(eco) = routine_manifest_ecosystem(path) else {
        return false;
    };
    !super::init_reconciliation::is_workflow(path)
        && !super::readiness_profile::catalog_source_paths().contains(&path)
        && !contract_referenced_strings(accepted_commands, accepted_contract)
            .into_iter()
            .any(|text| ecosystem_is_coupled_to_text(eco, text))
}

fn line_has_sibling_invocation_or_import_context(line_tokens: &[&str]) -> bool {
    const CONTEXT_KEYWORDS: &[&str] = &[
        "source",
        ".",
        "sh",
        "bash",
        "zsh",
        "dash",
        "ash",
        "exec",
        "node",
        "nodejs",
        "deno",
        "bun",
        "tsx",
        "ts-node",
        "python",
        "python3",
        "ruby",
        "perl",
        "php",
        "pwsh",
        "import",
        "require",
        "include",
        "load",
        "dofile",
        "__dirname",
        "__file__",
        "import.meta.url",
        "import.meta.dirname",
        "with_name",
        "bash_source",
        "dirname",
        "execfile",
        "execfilesync",
        "execsync",
        "spawn",
        "spawnsync",
        "fork",
        "run_path",
        "subprocess",
        "path.join",
        "path.resolve",
        "os.path.join",
    ];
    line_tokens.iter().any(|raw| {
        let trimmed = raw.trim_matches(|c: char| matches!(c, '$' | '{' | '}' | ':'));
        if trimmed.is_empty() {
            return false;
        }
        let lower = trimmed.to_ascii_lowercase();
        if CONTEXT_KEYWORDS.contains(&lower.as_str()) {
            return true;
        }
        if let Some(last) = lower.rsplit('.').next()
            && CONTEXT_KEYWORDS.contains(&last)
        {
            return true;
        }
        if let Some(last) = lower.rsplit('/').next()
            && CONTEXT_KEYWORDS.contains(&last)
        {
            return true;
        }
        false
    })
}

fn same_dir_helper_referenced_in_text(referrer: &str, target: &str, text: &str) -> bool {
    if !is_non_ci_helper_path(referrer) || !is_non_ci_helper_path(target) {
        return false;
    }
    let (Some((ref_dir, _)), Some((target_dir, target_base))) =
        (referrer.rsplit_once('/'), target.rsplit_once('/'))
    else {
        return false;
    };
    if ref_dir != target_dir || target_base.is_empty() {
        return false;
    }
    let dot_slash_base = format!("./{target_base}");
    let slash_base = format!("/{target_base}");
    let target_stem = target_base
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.is_empty());
    let dot_slash_stem = target_stem.map(|stem| format!("./{stem}"));
    for line in text.lines() {
        let tokens: Vec<&str> = line
            .split(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '\'' | '"' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '='
                    )
            })
            .map(|t| t.trim_end_matches(':'))
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            continue;
        }
        let has_explicit_path = tokens.iter().any(|token| {
            *token == dot_slash_base
                || *token == slash_base
                || token.ends_with(&slash_base)
                || dot_slash_stem.as_deref().is_some_and(|s| *token == s)
        });
        if has_explicit_path {
            return true;
        }
        if tokens.contains(&target_base) && line_has_sibling_invocation_or_import_context(&tokens) {
            return true;
        }
        // Detect Python / JS sibling module imports (`import helper`, `from helper import ...`, `from .helper import ...`).
        if let Some(stem) = target_stem {
            let dot_stem = format!(".{stem}");
            let is_import_line = tokens
                .first()
                .is_some_and(|t| matches!(*t, "import" | "from"));
            if is_import_line && tokens.iter().skip(1).any(|t| *t == stem || *t == dot_stem) {
                return true;
            }
        }
    }
    false
}

/// Strict path reference matcher for direct `accepted_commands` / `accepted_contract`
/// strings, where passing a bare directory name (e.g., `pytest scripts`) directly
/// executes files under that directory.
fn path_is_referenced_in_contract_text(path: &str, text: &str) -> bool {
    let clean = path.strip_prefix("./").unwrap_or(path);
    if clean.is_empty() {
        return false;
    }
    if text.contains(clean) {
        return true;
    }
    let mut ancestors = Vec::new();
    let mut cursor = clean;
    while let Some((parent, _)) = cursor.rsplit_once('/') {
        ancestors.push(parent);
        cursor = parent;
    }
    if ancestors.is_empty() {
        return false;
    }
    for dir in &ancestors {
        if text.contains(&format!("{dir}/*")) || text.contains(&format!("{dir}/**")) {
            return true;
        }
    }
    for raw_token in text.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '\'' | '"' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '='
            )
    }) {
        let token = raw_token.trim_end_matches(':');
        if token.is_empty() {
            continue;
        }
        let normalized = token.strip_prefix("./").unwrap_or(token);
        let without_trailing = normalized.trim_end_matches('/');
        if ancestors.contains(&without_trailing) {
            return true;
        }
    }
    false
}

/// Transitive source-file reference matcher (#2294). Requires an explicit path
/// reference (`scripts/<file>`) or an explicit directory glob (`scripts/*`,
/// `scripts/**`). Bare ancestor directory tokens (such as `['dist', 'scripts']`
/// in a syntax checker) do not taint every sibling file under that directory.
fn path_is_referenced_in_source_text(path: &str, text: &str) -> bool {
    let clean = path.strip_prefix("./").unwrap_or(path);
    if clean.is_empty() {
        return false;
    }
    if text.contains(clean) {
        return true;
    }
    let mut cursor = clean;
    while let Some((parent, _)) = cursor.rsplit_once('/') {
        if text.contains(&format!("{parent}/*")) || text.contains(&format!("{parent}/**")) {
            return true;
        }
        cursor = parent;
    }
    false
}

fn contract_referenced_strings<'a>(
    accepted_commands: &'a [ProofDef],
    accepted_contract: &'a RepositoryContract,
) -> Vec<&'a str> {
    let mut texts = Vec::new();
    for cmd in accepted_commands {
        texts.push(cmd.command.as_str());
        for arg in &cmd.args {
            texts.push(arg.as_str());
        }
    }
    for execution in accepted_contract.executions.values() {
        texts.push(execution.directory.as_str());
        if !execution.program.is_empty() {
            texts.push(execution.program.as_str());
        }
        for val in execution.environment.values() {
            texts.push(val.as_str());
        }
        for val in execution.toolchain_files.values() {
            texts.push(val.as_str());
        }
        for platform in execution.platforms.values() {
            texts.push(platform.program.as_str());
            for val in platform.toolchain_files.values() {
                texts.push(val.as_str());
            }
            for val in platform.environment.values() {
                texts.push(val.as_str());
            }
        }
    }
    for row in &accepted_contract.source_coverage {
        texts.push(row.source.as_str());
    }
    texts
}

fn path_is_directly_referenced_in_contract(
    path: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: &RepositoryContract,
) -> bool {
    let clean = path.strip_prefix("./").unwrap_or(path);
    if contract_referenced_strings(accepted_commands, accepted_contract)
        .into_iter()
        .any(|text| path_is_referenced_in_contract_text(clean, text))
    {
        return true;
    }
    for cmd in accepted_commands {
        let Some(execution) = accepted_contract.executions.get(&cmd.name) else {
            continue;
        };
        let dir = execution.directory.trim_end_matches('/');
        if dir.is_empty() || dir == "." {
            continue;
        }
        if let Some(rel) = clean.strip_prefix(&format!("{dir}/"))
            && (path_is_referenced_in_contract_text(rel, &cmd.command)
                || cmd
                    .args
                    .iter()
                    .any(|arg| path_is_referenced_in_contract_text(rel, arg))
                || execution
                    .environment
                    .values()
                    .any(|val| path_is_referenced_in_contract_text(rel, val)))
        {
            return true;
        }
    }
    false
}

struct ProofRelevantBlobs {
    /// Every proof-relevant inventoried path, including `ci_only = true` workflows
    /// (so editing a `ci_only` workflow itself still requires transition approval).
    paths: BTreeSet<String>,
    /// Non-`ci_only` proof-relevant files whose contents participate in transitive
    /// reference and ecosystem-coupling propagation.
    transitive_sources: BTreeMap<String, String>,
    /// Provenance mapping transitive proof-relevant paths to the referrer that pulled them in.
    referrers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ProofRelevantChangedPath {
    pub path: String,
    pub reason: String,
}

fn collect_proof_relevant_blobs(
    checkout_root: &Path,
    base_tree: &GitTreeInventory,
    accepted_commands: &[ProofDef],
    accepted_contract: &RepositoryContract,
) -> Option<ProofRelevantBlobs> {
    let ci_only_workflows: BTreeSet<&str> = accepted_contract
        .source_coverage
        .iter()
        .filter(|row| row.ci_only)
        .map(|row| row.source.as_str())
        .collect();
    let mut paths = BTreeSet::new();
    let mut transitive_sources = BTreeMap::new();
    let mut referrers = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();

    for path in base_tree.entries.keys() {
        if path_matches_accepted_non_verification(path, accepted_commands, accepted_contract) {
            continue;
        }
        if !is_candidate_non_proof_path(path, accepted_commands, accepted_contract)
            || path_is_directly_referenced_in_contract(path, accepted_commands, accepted_contract)
        {
            paths.insert(path.clone());
            visited.insert(path.clone());
            // Modifying a `ci_only = true` workflow itself still requires transition
            // approval (it remains in `paths`), but its body is not transitively
            // expanded into unrelated helper scripts when the workflow is untouched (#2294).
            if !ci_only_workflows.contains(path.as_str()) {
                queue.push_back(path.clone());
            }
        }
    }

    while let Some(current) = queue.pop_front() {
        let entry = base_tree.entries.get(&current)?;
        // Fail closed if any proof-relevant file cannot be inspected as bounded UTF-8.
        let content = read_bounded_utf8_blob(checkout_root, entry)?;
        for candidate in base_tree.entries.keys() {
            if visited.contains(candidate)
                || path_matches_accepted_non_verification(
                    candidate,
                    accepted_commands,
                    accepted_contract,
                )
            {
                continue;
            }
            let referenced = path_is_referenced_in_source_text(candidate, &content)
                || same_dir_helper_referenced_in_text(&current, candidate, &content)
                || routine_manifest_ecosystem(candidate)
                    .is_some_and(|eco| ecosystem_is_coupled_to_text(eco, &content));
            if referenced {
                paths.insert(candidate.clone());
                visited.insert(candidate.clone());
                referrers
                    .entry(candidate.clone())
                    .or_insert_with(|| current.clone());
                queue.push_back(candidate.clone());
            }
        }
        transitive_sources.insert(current, content);
    }

    Some(ProofRelevantBlobs {
        paths,
        transitive_sources,
        referrers,
    })
}

pub(crate) fn classify_proof_relevant_changed_paths(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: &RepositoryContract,
    commands_changed: bool,
) -> Vec<ProofRelevantChangedPath> {
    let mut results = Vec::new();
    if commands_changed {
        results.push(ProofRelevantChangedPath {
            path: ".decapod/config.toml".to_string(),
            reason: "command_contract_changed".to_string(),
        });
    }
    let mut blob_cache = BTreeMap::new();
    let Some(base_tree) =
        compute_git_tree_source_inventory(checkout_root, accepted_base_sha, &mut blob_cache)
    else {
        return results;
    };
    let Some(head_tree) =
        compute_git_tree_source_inventory(checkout_root, candidate_head_sha, &mut blob_cache)
    else {
        return results;
    };
    let changed_paths = compute_inventory_diff_paths(&base_tree, &head_tree);
    let proof_relevant = collect_proof_relevant_blobs(
        checkout_root,
        &base_tree,
        accepted_commands,
        accepted_contract,
    );
    for path in changed_paths {
        if path_matches_accepted_non_verification(&path, accepted_commands, accepted_contract) {
            continue;
        }
        if super::init_reconciliation::is_workflow(&path) {
            let is_ci_only = accepted_contract
                .source_coverage
                .iter()
                .any(|row| row.ci_only && row.source == path);
            results.push(ProofRelevantChangedPath {
                path,
                reason: if is_ci_only {
                    "ci_only_workflow_modified".to_string()
                } else {
                    "workflow_file_modified".to_string()
                },
            });
            continue;
        }
        if path_is_directly_referenced_in_contract(&path, accepted_commands, accepted_contract) {
            results.push(ProofRelevantChangedPath {
                path,
                reason: "direct_contract_reference".to_string(),
            });
            continue;
        }
        let Some(pr) = proof_relevant.as_ref() else {
            results.push(ProofRelevantChangedPath {
                path,
                reason: "uninspectable_proof_closure".to_string(),
            });
            continue;
        };
        if let Some(referrer) = pr.referrers.get(&path) {
            results.push(ProofRelevantChangedPath {
                path,
                reason: format!("transitive_reference_from:{referrer}"),
            });
            continue;
        }
        if let Some((other, _)) = pr.transitive_sources.iter().find(|(other, content)| {
            path_is_referenced_in_source_text(&path, content)
                || same_dir_helper_referenced_in_text(other, &path, content)
        }) {
            results.push(ProofRelevantChangedPath {
                path,
                reason: format!("transitive_reference_from:{other}"),
            });
            continue;
        }
        if let Some(eco) = routine_manifest_ecosystem(&path)
            && (contract_referenced_strings(accepted_commands, accepted_contract)
                .into_iter()
                .any(|text| ecosystem_is_coupled_to_text(eco, text))
                || pr
                    .transitive_sources
                    .values()
                    .any(|content| ecosystem_is_coupled_to_text(eco, content)))
        {
            results.push(ProofRelevantChangedPath {
                path,
                reason: format!("ecosystem_coupled_manifest:{eco:?}"),
            });
            continue;
        }
        if pr.paths.contains(&path)
            || !is_candidate_non_proof_path(&path, accepted_commands, accepted_contract)
        {
            results.push(ProofRelevantChangedPath {
                path,
                reason: "inventoried_proof_source".to_string(),
            });
        }
    }
    results
}

/// Check whether `path` is directly referenced by any accepted command's
/// `command`, `args`, or `executions[*].environment` (optionally relative to
/// `executions[*].directory`), excluding `source_coverage` workflows.
fn path_is_directly_referenced_in_commands(
    path: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> bool {
    let clean = path.strip_prefix("./").unwrap_or(path);
    for cmd in accepted_commands {
        if path_is_referenced_in_contract_text(clean, &cmd.command)
            || cmd
                .args
                .iter()
                .any(|arg| path_is_referenced_in_contract_text(clean, arg))
        {
            return true;
        }
        if let Some(execution) = accepted_contract.and_then(|c| c.executions.get(&cmd.name)) {
            if execution
                .environment
                .values()
                .chain(
                    execution
                        .platforms
                        .values()
                        .flat_map(|p| p.environment.values()),
                )
                .any(|val| path_is_referenced_in_contract_text(clean, val))
            {
                return true;
            }
            let dir = execution.directory.trim_end_matches('/');
            if !dir.is_empty()
                && dir != "."
                && let Some(rel) = clean.strip_prefix(&format!("{dir}/"))
                && (path_is_referenced_in_contract_text(rel, &cmd.command)
                    || cmd
                        .args
                        .iter()
                        .any(|arg| path_is_referenced_in_contract_text(rel, arg))
                    || execution
                        .environment
                        .values()
                        .chain(
                            execution
                                .platforms
                                .values()
                                .flat_map(|p| p.environment.values()),
                        )
                        .any(|val| path_is_referenced_in_contract_text(rel, val)))
            {
                return true;
            }
        }
    }
    false
}

/// Extract `package.json` script names invoked by `accepted_commands` via
/// `npm`, `pnpm`, `yarn`, or `bun`.
fn extract_package_json_script_names(accepted_commands: &[ProofDef]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for cmd in accepted_commands {
        let bin = Path::new(&cmd.command)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&cmd.command)
            .to_ascii_lowercase();
        if !matches!(bin.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            continue;
        }
        let non_flag_args: Vec<&str> = cmd
            .args
            .iter()
            .map(String::as_str)
            .filter(|arg| !arg.starts_with('-'))
            .collect();
        match non_flag_args.as_slice() {
            ["run" | "run-script", script, ..] => {
                names.insert((*script).to_string());
            }
            ["test", ..] => {
                names.insert("test".to_string());
            }
            ["start", ..] => {
                names.insert("start".to_string());
            }
            [first, ..]
                if matches!(bin.as_str(), "pnpm" | "yarn" | "bun")
                    && !matches!(
                        *first,
                        "install"
                            | "i"
                            | "ci"
                            | "add"
                            | "remove"
                            | "exec"
                            | "dlx"
                            | "init"
                            | "publish"
                            | "pack"
                    ) =>
            {
                names.insert((*first).to_string());
            }
            _ => {}
        }
    }
    names
}

fn git_blob_entry_at_rev(checkout_root: &Path, rev: &str, path: &str) -> Option<(String, String)> {
    let raw =
        transition_approval::git_object(checkout_root, &["ls-tree", "-z", rev, "--", path]).ok()?;
    let record = raw.split(|b| *b == 0).find(|r| !r.is_empty())?;
    let text = std::str::from_utf8(record).ok()?;
    let (header, entry_path) = text.split_once('\t')?;
    if entry_path != path {
        return None;
    }
    let mut parts = header.split_whitespace();
    let mode = parts.next()?;
    let obj_type = parts.next()?;
    let oid = parts.next()?;
    if obj_type != "blob" || !is_regular_git_mode(mode) {
        return None;
    }
    Some((mode.to_owned(), oid.to_owned()))
}

fn git_entry_exists_at_rev(checkout_root: &Path, rev: &str, path: &str) -> bool {
    let Ok(raw) =
        transition_approval::git_object(checkout_root, &["ls-tree", "-z", rev, "--", path])
    else {
        return false;
    };
    let Some(record) = raw.split(|b| *b == 0).find(|r| !r.is_empty()) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(record) else {
        return false;
    };
    let Some((header, entry_path)) = text.split_once('\t') else {
        return false;
    };
    if entry_path != path {
        return false;
    }
    let mut parts = header.split_whitespace();
    let Some(mode) = parts.next() else {
        return false;
    };
    let Some(obj_type) = parts.next() else {
        return false;
    };
    (obj_type == "blob" && is_regular_git_mode(mode)) || (obj_type == "tree" && mode == "040000")
}

fn git_tree_exists_at_rev(checkout_root: &Path, rev: &str, path: &str) -> bool {
    let Ok(raw) =
        transition_approval::git_object(checkout_root, &["ls-tree", "-z", rev, "--", path])
    else {
        return false;
    };
    let Some(record) = raw.split(|b| *b == 0).find(|r| !r.is_empty()) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(record) else {
        return false;
    };
    let Some((header, entry_path)) = text.split_once('\t') else {
        return false;
    };
    if entry_path != path {
        return false;
    }
    let mut parts = header.split_whitespace();
    let Some(mode) = parts.next() else {
        return false;
    };
    let Some(obj_type) = parts.next() else {
        return false;
    };
    obj_type == "tree" && mode == "040000"
}

fn git_diff_changed_paths(
    checkout_root: &Path,
    base_rev: &str,
    head_rev: &str,
    pathspec: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["diff", "--name-only", "-z", base_rev, head_rev];
    if let Some(dir) = pathspec {
        args.push("--");
        args.push(dir);
    }
    let Ok(raw) = transition_approval::git_object(checkout_root, &args) else {
        return Vec::new();
    };
    raw.split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .filter_map(|r| std::str::from_utf8(r).ok())
        .filter(|p| is_valid_inventory_path(p))
        .map(str::to_owned)
        .collect()
}

fn is_generic_test_suite_command(cmd: &ProofDef) -> bool {
    let prog = cmd
        .command
        .rsplit('/')
        .next()
        .unwrap_or(cmd.command.as_str())
        .to_ascii_lowercase();
    let args_lower: Vec<String> = cmd.args.iter().map(|a| a.to_ascii_lowercase()).collect();
    if matches!(
        prog.as_str(),
        "pytest" | "jest" | "vitest" | "mocha" | "ctest"
    ) {
        return true;
    }
    if matches!(prog.as_str(), "cargo" | "go" | "swift")
        && args_lower
            .iter()
            .any(|a| matches!(a.as_str(), "test" | "nextest"))
    {
        return true;
    }
    if (prog == "python" || prog == "python3" || prog.starts_with("python3."))
        && args_lower
            .iter()
            .any(|a| matches!(a.as_str(), "unittest" | "pytest"))
    {
        return true;
    }
    if prog == "node" && args_lower.iter().any(|a| a == "--test") {
        return true;
    }
    false
}

fn is_test_suite_file_path(path: &str) -> bool {
    if path.starts_with(".decapod/") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.contains("/tests/")
        || lower.contains("/__tests__/")
    {
        return true;
    }
    let file = lower.rsplit('/').next().unwrap_or(lower.as_str());
    file.ends_with("_test.go")
        || (file.starts_with("test_") && file.ends_with(".py"))
        || file.ends_with("_test.py")
        || file.ends_with("_test.rs")
        || file.ends_with("tests.swift")
        || file.ends_with("test.swift")
        || file.ends_with(".test.js")
        || file.ends_with(".test.ts")
        || file.ends_with(".test.jsx")
        || file.ends_with(".test.tsx")
        || file.ends_with(".test.mjs")
        || file.ends_with(".test.cjs")
        || file.ends_with(".spec.js")
        || file.ends_with(".spec.ts")
        || file.ends_with(".spec.jsx")
        || file.ends_with(".spec.tsx")
        || file.ends_with(".spec.mjs")
        || file.ends_with(".spec.cjs")
}

/// Detect edits or deletions to accepted base test-suite files executed by
/// generic suite runners (`unittest`, `pytest`, `cargo test`, `go test`,
/// `swift test`, `jest`, `vitest`, `mocha`, `node --test`) or explicit test
/// directories passed to accepted commands (#2587).
fn collect_suite_runner_changed_test_paths(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    let is_exempt = |path: &str| {
        accepted_contract
            .is_some_and(|c| path_matches_accepted_non_verification(path, accepted_commands, c))
    };

    // 1. Explicit test/verifier directory arguments passed to accepted commands.
    for cmd in accepted_commands {
        let is_suite = is_generic_test_suite_command(cmd);
        for token in candidate_command_path_tokens(std::slice::from_ref(cmd), accepted_contract) {
            if token == "." || token == "src" || token.starts_with(".decapod") {
                continue;
            }
            if !git_tree_exists_at_rev(checkout_root, accepted_base_sha, &token) {
                continue;
            }
            let lower = token.to_ascii_lowercase();
            let dir_is_verifier = is_suite
                || lower == "tests"
                || lower == "test"
                || lower.starts_with("tests/")
                || lower.starts_with("test/")
                || lower.starts_with("scripts/")
                || lower == "scripts"
                || lower.starts_with("tools/");
            if !dir_is_verifier {
                continue;
            }
            for path in git_diff_changed_paths(
                checkout_root,
                accepted_base_sha,
                candidate_head_sha,
                Some(&token),
            ) {
                if is_exempt(&path) {
                    continue;
                }
                if git_blob_entry_at_rev(checkout_root, accepted_base_sha, &path).is_some() {
                    changed.insert(path);
                }
            }
        }
    }

    // 2. Implicit test files covered by generic test suite runners.
    if accepted_commands.iter().any(is_generic_test_suite_command) {
        for path in
            git_diff_changed_paths(checkout_root, accepted_base_sha, candidate_head_sha, None)
        {
            if is_exempt(&path) || !is_test_suite_file_path(&path) {
                continue;
            }
            if git_blob_entry_at_rev(checkout_root, accepted_base_sha, &path).is_some() {
                changed.insert(path);
            }
        }
    }

    changed
}

/// Detect unapproved historical rollbacks or deletions of previously accepted
/// verifier files (`R1 -> R0`) so a two-step verifier downgrade cannot silently
/// strip accepted invariants when candidate source still passes both revisions (#2587).
fn detect_accepted_verifier_rollbacks(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    changed_verifier_paths: &BTreeSet<String>,
) -> Option<String> {
    for path in changed_verifier_paths {
        let Some((_, base_oid)) = git_blob_entry_at_rev(checkout_root, accepted_base_sha, path)
        else {
            continue;
        };
        let Some((_, head_oid)) = git_blob_entry_at_rev(checkout_root, candidate_head_sha, path)
        else {
            return Some(format!(
                "ACCEPTED_VERIFIER_DELETED: candidate deleted accepted verifier '{path}' without independent maintainer approval"
            ));
        };
        if head_oid == base_oid {
            continue;
        }
        let Ok(raw_log) = transition_approval::git_object(
            checkout_root,
            &[
                "log",
                "--format=%H",
                "--max-count=64",
                accepted_base_sha,
                "--",
                path,
            ],
        ) else {
            continue;
        };
        let Ok(log_text) = std::str::from_utf8(&raw_log) else {
            continue;
        };
        let mut saw_earlier_distinct_blob = false;
        for rev in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some((_, rev_oid)) = git_blob_entry_at_rev(checkout_root, rev, path) else {
                continue;
            };
            if rev_oid == base_oid && !saw_earlier_distinct_blob {
                continue;
            }
            saw_earlier_distinct_blob = true;
            if rev_oid == head_oid {
                return Some(format!(
                    "ACCEPTED_VERIFIER_ROLLBACK: candidate reverts accepted verifier '{path}' to previously superseded revision '{rev}'; independent maintainer approval required"
                ));
            }
        }
    }
    None
}

fn candidate_command_path_tokens(
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    let mut push_token = |raw: &str, dir: Option<&str>| {
        let clean = raw.trim().strip_prefix("./").unwrap_or(raw.trim());
        if clean.is_empty() || clean.starts_with('-') || clean.starts_with('/') {
            return;
        }
        if is_valid_inventory_path(clean) {
            paths.insert(clean.to_owned());
        }
        if let Some(d) = dir.filter(|d| !d.is_empty() && *d != ".") {
            let joined = format!("{}/{clean}", d.trim_end_matches('/'));
            if is_valid_inventory_path(&joined) {
                paths.insert(joined);
            }
        }
    };
    for cmd in accepted_commands {
        let dir = accepted_contract
            .and_then(|c| c.executions.get(&cmd.name))
            .map(|e| e.directory.as_str());
        push_token(&cmd.command, dir);
        for arg in &cmd.args {
            push_token(arg, dir);
        }
        if let Some(exec) = accepted_contract.and_then(|c| c.executions.get(&cmd.name)) {
            for val in exec
                .environment
                .values()
                .chain(exec.platforms.values().flat_map(|p| p.environment.values()))
            {
                push_token(val, dir);
            }
        }
    }
    paths
}

/// Compute the accepted command verifier closure on `base_tree` (#2294, #1949):
///
/// Seeds strictly from:
/// 1. Files directly named in `accepted_commands` (`command`, `args`, `executions[*].environment`,
///    and script bodies in `package.json` for invoked `npm`/`pnpm`/`yarn`/`bun` scripts).
/// 2. Non-`ci_only` workflows in `accepted_contract.source_coverage`.
///
/// Traces direct static imports/sources ONLY within `scripts/` or
/// `assets/{scripts,tools,build}/` (never `package.json`, never `ci_only = true`
/// workflows, and never unreferenced scripts).
fn collect_accepted_command_verifier_paths(
    checkout_root: &Path,
    base_tree: &GitTreeInventory,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut closure = BTreeSet::new();
    let mut extra_script_tokens = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();

    let is_exempt = |path: &str| {
        accepted_contract
            .is_some_and(|c| path_matches_accepted_non_verification(path, accepted_commands, c))
    };

    // 1. Direct command / args / environment references in base_tree.
    for path in base_tree.entries.keys() {
        if is_exempt(path) {
            continue;
        }
        if path_is_directly_referenced_in_commands(path, accepted_commands, accepted_contract) {
            closure.insert(path.clone());
            if visited.insert(path.clone()) {
                queue.push_back(path.clone());
            }
        }
    }

    // 2. Non-ci_only workflows in accepted_contract.source_coverage.
    if let Some(contract) = accepted_contract {
        for row in &contract.source_coverage {
            if !row.ci_only && base_tree.entries.contains_key(&row.source) {
                closure.insert(row.source.clone());
                if visited.insert(row.source.clone()) {
                    queue.push_back(row.source.clone());
                }
            }
        }
    }

    // 3. Script targets referenced inside `package.json` `scripts[name]` when
    //    `accepted_commands` invokes `npm`/`pnpm`/`yarn`/`bun`.
    let invoked_scripts = extract_package_json_script_names(accepted_commands);
    if !invoked_scripts.is_empty()
        && let Some(base_pkg_entry) = base_tree.entries.get("package.json")
        && let Some(base_pkg_raw) = read_bounded_utf8_blob(checkout_root, base_pkg_entry)
        && let Ok(base_pkg_json) = serde_json::from_str::<serde_json::Value>(&base_pkg_raw)
        && let Some(scripts_obj) = base_pkg_json.get("scripts").and_then(|v| v.as_object())
    {
        for script_name in &invoked_scripts {
            let Some(cmd_text) = scripts_obj.get(script_name).and_then(|v| v.as_str()) else {
                continue;
            };
            for path in base_tree.entries.keys() {
                if !is_non_ci_helper_path(path) || is_exempt(path) {
                    continue;
                }
                if path_is_referenced_in_contract_text(path, cmd_text) {
                    closure.insert(path.clone());
                    if visited.insert(path.clone()) {
                        queue.push_back(path.clone());
                    }
                }
            }
            for raw in cmd_text.split(|ch: char| {
                ch.is_whitespace() || matches!(ch, '\'' | '"' | '`' | ',' | ';' | '|' | '&')
            }) {
                let clean = raw.trim().strip_prefix("./").unwrap_or(raw.trim());
                if !clean.is_empty()
                    && !clean.starts_with('-')
                    && !clean.starts_with('/')
                    && is_valid_inventory_path(clean)
                    && !base_tree.entries.contains_key(clean)
                {
                    extra_script_tokens.insert(clean.to_owned());
                }
            }
        }
    }

    // 4. Static import/source BFS strictly within helper script paths.
    while let Some(current) = queue.pop_front() {
        let Some(entry) = base_tree.entries.get(&current) else {
            continue;
        };
        let Some(content) = read_bounded_utf8_blob(checkout_root, entry) else {
            continue;
        };
        for candidate in base_tree.entries.keys() {
            if !is_non_ci_helper_path(candidate)
                || visited.contains(candidate)
                || is_exempt(candidate)
            {
                continue;
            }
            if path_is_referenced_in_source_text(candidate, &content)
                || same_dir_helper_referenced_in_text(&current, candidate, &content)
            {
                closure.insert(candidate.clone());
                visited.insert(candidate.clone());
                queue.push_back(candidate.clone());
            }
        }
    }

    (closure, extra_script_tokens)
}

/// Layer B verifier diff computation: returns `(changed_verifier_paths, overlay_package_json_scripts)`.
fn compute_dual_root_verifier_changes(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    base_tree: &GitTreeInventory,
    head_tree: &GitTreeInventory,
    accepted_commands: &[ProofDef],
    accepted_contract: Option<&RepositoryContract>,
) -> (BTreeSet<String>, bool) {
    let (closure, extra_script_tokens) = collect_accepted_command_verifier_paths(
        checkout_root,
        base_tree,
        accepted_commands,
        accepted_contract,
    );
    let mut changed_verifier_paths = BTreeSet::new();

    for path in &closure {
        let base_entry = base_tree.entries.get(path);
        let head_entry = head_tree.entries.get(path);
        let base_digest = base_tree.inventory.files.get(path);
        let head_digest = head_tree.inventory.files.get(path);
        let differs = match (base_entry, head_entry) {
            (Some(b), Some(h)) => b.mode != h.mode || b.oid != h.oid || base_digest != head_digest,
            _ => true,
        };
        if differs {
            changed_verifier_paths.insert(path.clone());
        }
    }

    // Also detect edits to explicit repo-relative verifier files directly named in
    // accepted_commands (or invoked package.json scripts) outside SOURCE_DIRECTORIES.
    let mut outside_tokens = candidate_command_path_tokens(accepted_commands, accepted_contract);
    outside_tokens.extend(extra_script_tokens);
    for path in outside_tokens {
        if base_tree.entries.contains_key(&path) || closure.contains(&path) {
            continue;
        }
        if let Some(base_blob) = git_blob_entry_at_rev(checkout_root, accepted_base_sha, &path) {
            let head_blob = git_blob_entry_at_rev(checkout_root, candidate_head_sha, &path);
            if head_blob.as_ref() != Some(&base_blob) {
                changed_verifier_paths.insert(path);
            }
        }
    }

    // Also detect edits or deletions to accepted base test-suite files under
    // generic suite runners (`unittest`, `pytest`, `cargo test`, `go test`, etc.)
    // or explicit test directories passed to accepted commands (#2587).
    changed_verifier_paths.extend(collect_suite_runner_changed_test_paths(
        checkout_root,
        accepted_base_sha,
        candidate_head_sha,
        accepted_commands,
        accepted_contract,
    ));

    // Check whether any `package.json` script invoked by `accepted_commands` changed.
    let mut overlay_package_json_scripts = false;
    let invoked_scripts = extract_package_json_script_names(accepted_commands);
    if !invoked_scripts.is_empty()
        && let Some(base_pkg_entry) = base_tree.entries.get("package.json")
        && let Some(base_pkg_raw) = read_bounded_utf8_blob(checkout_root, base_pkg_entry)
        && let Ok(base_pkg_json) = serde_json::from_str::<serde_json::Value>(&base_pkg_raw)
    {
        let head_pkg_json = head_tree
            .entries
            .get("package.json")
            .and_then(|e| read_bounded_utf8_blob(checkout_root, e))
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
        for script_name in &invoked_scripts {
            let base_cmd = base_pkg_json
                .get("scripts")
                .and_then(|s| s.get(script_name))
                .and_then(|v| v.as_str());
            let head_cmd = head_pkg_json
                .as_ref()
                .and_then(|j| j.get("scripts"))
                .and_then(|s| s.get(script_name))
                .and_then(|v| v.as_str());
            if base_cmd != head_cmd {
                overlay_package_json_scripts = true;
                break;
            }
        }
    }

    (changed_verifier_paths, overlay_package_json_scripts)
}

fn contract_transition_error(code: &str, detail: impl std::fmt::Display) -> PlanningFailure {
    PlanningFailure::InvalidPlan(format!("ACCEPTED_BASE_VERIFIER_FAILED: {code}: {detail}"))
}

/// Load accepted-base-pinned 64-char lowercase hex Ed25519 owner public keys
/// strictly from `accepted_base_sha` (NEVER from the candidate tree) (#2818).
fn load_accepted_base_owner_public_keys(
    checkout_root: &Path,
    accepted_base_sha: &str,
    accepted_owner_keys: &[String],
) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for key in accepted_owner_keys {
        if is_lowercase_hex(key, 64) {
            keys.insert(key.clone());
        }
    }
    if let Ok(raw) = transition_approval::git_object(
        checkout_root,
        &[
            "show",
            &format!("{accepted_base_sha}:.decapod/repository-policy-signers.json"),
        ],
    ) && raw.len() <= 16 * 1024
        && let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&raw)
        && parsed.get("schema").and_then(|v| v.as_str())
            == Some("decapod.repository-policy-signers.v1")
        && let Some(map) = parsed.get("keys").and_then(|v| v.as_object())
    {
        for val in map.values().filter_map(|v| v.as_str()) {
            let lowered = val.to_ascii_lowercase();
            if is_lowercase_hex(&lowered, 64) {
                keys.insert(lowered);
            }
        }
    }
    keys
}

/// Compute lowercase SHA-256 and non-whitespace flag for a regular Git blob at
/// `rev:path`. Rejects missing files, directories, symlinks, and submodules.
fn git_regular_blob_sha256_at_rev(
    checkout_root: &Path,
    rev: &str,
    path: &str,
) -> Option<(String, bool)> {
    let (_, oid) = git_blob_entry_at_rev(checkout_root, rev, path)?;
    let bytes = transition_approval::git_object(checkout_root, &["cat-file", "blob", &oid]).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = format!("{:x}", hasher.finalize());
    let non_empty = !bytes.is_empty() && !bytes.iter().all(|b| b.is_ascii_whitespace());
    Some((sha256, non_empty))
}

fn package_json_script_invokes_generic_test_runner(script_body: &str) -> bool {
    let lower = script_body.to_ascii_lowercase();
    lower.contains("node --test")
        || lower.contains("vitest")
        || lower.contains("jest")
        || lower.contains("mocha")
        || lower.contains("playwright")
        || lower.contains("bun test")
        || lower.contains("pytest")
        || lower.contains("unittest")
        || lower.contains("ava ")
        || lower.contains("tap ")
}

/// Fail-closed verification that `replacement_path` in the candidate tree is
/// actually covered by Pass 2 (`candidate_commands` + `candidate_contract`) and
/// not exempted by `non_verification_paths` (#2818).
fn replacement_verifier_covered_by_pass2(
    checkout_root: &Path,
    head_tree: &GitTreeInventory,
    candidate_commands: &[ProofDef],
    candidate_contract: &RepositoryContract,
    replacement_path: &str,
) -> bool {
    if path_matches_accepted_non_verification(
        replacement_path,
        candidate_commands,
        candidate_contract,
    ) {
        return false;
    }
    let (closure, extra_script_tokens) = collect_accepted_command_verifier_paths(
        checkout_root,
        head_tree,
        candidate_commands,
        Some(candidate_contract),
    );
    if closure.contains(replacement_path) || extra_script_tokens.contains(replacement_path) {
        return true;
    }
    let direct_tokens = candidate_command_path_tokens(candidate_commands, Some(candidate_contract));
    if direct_tokens.contains(replacement_path) {
        return true;
    }
    if is_test_suite_file_path(replacement_path) {
        if candidate_commands.iter().any(is_generic_test_suite_command) {
            return true;
        }
        let invoked_scripts = extract_package_json_script_names(candidate_commands);
        if !invoked_scripts.is_empty()
            && let Some(pkg_entry) = head_tree.entries.get("package.json")
            && let Some(pkg_raw) = read_bounded_utf8_blob(checkout_root, pkg_entry)
            && let Ok(pkg_json) = serde_json::from_str::<serde_json::Value>(&pkg_raw)
            && let Some(scripts) = pkg_json.get("scripts").and_then(|v| v.as_object())
            && invoked_scripts.iter().any(|name| {
                scripts
                    .get(name)
                    .and_then(|v| v.as_str())
                    .is_some_and(package_json_script_invokes_generic_test_runner)
            })
        {
            return true;
        }
    }
    for cmd in candidate_commands {
        let is_suite = is_generic_test_suite_command(cmd);
        for token in
            candidate_command_path_tokens(std::slice::from_ref(cmd), Some(candidate_contract))
        {
            if token == "." || token == "src" || token.starts_with(".decapod") {
                continue;
            }
            let lower = token.to_ascii_lowercase();
            let dir_is_verifier = is_suite
                || lower == "tests"
                || lower == "test"
                || lower.starts_with("tests/")
                || lower.starts_with("test/")
                || lower.starts_with("scripts/")
                || lower == "scripts"
                || lower.starts_with("tools/");
            if dir_is_verifier
                && replacement_path
                    .strip_prefix(&token)
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return true;
            }
        }
    }
    false
}

/// Check whether an unsigned transition already present on `accepted_base_sha`
/// was freshly introduced on `accepted_base_sha` against its immediate first
/// parent commit `P = accepted_base_sha^1` (resolving Git's commit-SHA
/// self-reference cycle while auto-expiring once `main` advances past
/// `accepted_base_sha`) (#2818).
fn accepted_base_transition_matches_parent_introduction(
    checkout_root: &Path,
    accepted_base_sha: &str,
    transition: &ProofContractTransition,
) -> bool {
    let Ok(parent_sha) = transition_approval::git_rev_text(
        checkout_root,
        &[
            "rev-parse",
            "--verify",
            &format!("{accepted_base_sha}^1^{{commit}}"),
        ],
    ) else {
        return false;
    };
    if parent_sha.to_ascii_lowercase() != transition.accepted_base_sha {
        return false;
    }
    // The transition MUST have been newly introduced in `accepted_base_sha`
    // (absent from `parent_sha:.decapod/config.toml`) so it cannot silently
    // replay across later commits on `main`.
    if let Ok(parent_cfg_bytes) = transition_approval::git_object(
        checkout_root,
        &["show", &format!("{parent_sha}:.decapod/config.toml")],
    ) && let Ok(parent_proof) = super::validation_runtime::proof_configuration(&parent_cfg_bytes)
        && parent_proof.contract_transitions.contains(transition)
    {
        return false;
    }
    // The retired verifier blob MUST be byte-for-byte unchanged between
    // `parent_sha` and `accepted_base_sha`.
    let Some((parent_blob_sha256, _)) = git_regular_blob_sha256_at_rev(
        checkout_root,
        &parent_sha,
        &transition.retired_verifier_path,
    ) else {
        return false;
    };
    let Some((base_blob_sha256, _)) = git_regular_blob_sha256_at_rev(
        checkout_root,
        accepted_base_sha,
        &transition.retired_verifier_path,
    ) else {
        return false;
    };
    parent_blob_sha256 == base_blob_sha256
}

fn verify_contract_transition_ed25519(
    transition: &ProofContractTransition,
    trusted_owner_keys: &BTreeSet<String>,
) -> Result<String, PlanningFailure> {
    let (Some(pk_hex), Some(sig_hex)) =
        (&transition.owner_public_key_hex, &transition.signature_hex)
    else {
        return Err(contract_transition_error(
            "CONTRACT_TRANSITION_UNAUTHORIZED",
            format!(
                "candidate-only contract transition for '{}' requires an accepted-base declaration or an Ed25519 signature under an accepted-base pinned owner key",
                transition.retired_verifier_path
            ),
        ));
    };
    if !trusted_owner_keys.contains(pk_hex) {
        return Err(contract_transition_error(
            "CONTRACT_TRANSITION_UNTRUSTED_OWNER_KEY",
            format!(
                "owner_public_key_hex '{pk_hex}' for '{}' is not pinned on accepted base commit (candidate keys are never trusted)",
                transition.retired_verifier_path
            ),
        ));
    }
    let pk_bytes = decode_lowercase_hex::<32>(pk_hex).ok_or_else(|| {
        contract_transition_error(
            "CONTRACT_TRANSITION_SCHEMA_INVALID",
            format!("invalid Ed25519 owner_public_key_hex '{pk_hex}'"),
        )
    })?;
    let sig_bytes = decode_lowercase_hex::<64>(sig_hex).ok_or_else(|| {
        contract_transition_error(
            "CONTRACT_TRANSITION_SIGNATURE_INVALID",
            format!(
                "invalid 64-byte hex Ed25519 signature_hex for '{}'",
                transition.retired_verifier_path
            ),
        )
    })?;
    let payload = canonical_contract_transition_payload(transition)
        .map_err(|err| contract_transition_error("CONTRACT_TRANSITION_SCHEMA_INVALID", err))?;
    UnparsedPublicKey::new(&ED25519, pk_bytes)
        .verify(&payload, &sig_bytes)
        .map_err(|_| {
            contract_transition_error(
                "CONTRACT_TRANSITION_SIGNATURE_INVALID",
                format!(
                    "Ed25519 signature verification failed for contract transition retiring '{}'",
                    transition.retired_verifier_path
                ),
            )
        })?;
    Ok(pk_hex.clone())
}

/// Fail-closed verification and resolution of Layer B `decapod.contract-transition.v1`
/// declarations (#2818).
///
/// Guarantees:
/// - Candidate-introduced unsigned transitions or transitions signed by keys not
///   pinned on `accepted_base_sha` ALWAYS fail closed.
/// - Signed transitions MUST bind exact `accepted_base_sha` (never parent fallback).
/// - Unsigned accepted-base-declared transitions MUST bind `accepted_base_sha`
///   exactly or match immediate-parent introduction on `accepted_base_sha`.
/// - Every active transition MUST match the exact SHA-256 of
///   `retired_verifier_path` at `accepted_base_sha`, verify that
///   `replacement_verifier_path` exists as a non-empty regular blob in
///   `candidate_head_sha`, and verify that `replacement_verifier_path` is covered
///   by Pass 2 (`candidate_commands` + `candidate_contract`).
/// - Stale historical transitions already present on `accepted_base_sha` from
///   prior merges remain inert (never applied) so unrelated later PRs are not
///   broken.
#[allow(clippy::too_many_arguments)]
fn resolve_verified_contract_transitions(
    checkout_root: &Path,
    accepted_base_sha: &str,
    candidate_head_sha: &str,
    head_tree: &GitTreeInventory,
    candidate_commands: &[ProofDef],
    candidate_contract: &RepositoryContract,
    inputs: ContractTransitionInputs<'_>,
    changed_verifier_paths: &BTreeSet<String>,
) -> Result<Vec<AppliedContractTransition>, PlanningFailure> {
    if inputs.accepted_transitions.is_empty() && inputs.candidate_transitions.is_empty() {
        return Ok(Vec::new());
    }
    validate_contract_transitions_schema(inputs.candidate_transitions)
        .map_err(|err| contract_transition_error("CONTRACT_TRANSITION_SCHEMA_INVALID", err))?;

    let normalized_base_sha = accepted_base_sha.to_ascii_lowercase();
    let trusted_owner_keys = load_accepted_base_owner_public_keys(
        checkout_root,
        accepted_base_sha,
        inputs.accepted_owner_keys,
    );

    let mut applied = Vec::new();
    let mut retired_seen = BTreeSet::new();

    let mut verify_active_transition = |transition: &ProofContractTransition,
                                        authority_basis: &'static str,
                                        verified_owner_key: Option<String>,
                                        require_changed_path: bool|
     -> Result<(), PlanningFailure> {
        let (actual_retired_sha256, _) = git_regular_blob_sha256_at_rev(
            checkout_root,
            accepted_base_sha,
            &transition.retired_verifier_path,
        )
        .ok_or_else(|| {
            contract_transition_error(
                "CONTRACT_TRANSITION_RETIRED_MISSING",
                format!(
                    "retired_verifier_path '{}' does not exist as a regular file at accepted base '{accepted_base_sha}'",
                    transition.retired_verifier_path
                ),
            )
        })?;
        if actual_retired_sha256 != transition.retired_verifier_sha256 {
            return Err(contract_transition_error(
                "CONTRACT_TRANSITION_DIGEST_MISMATCH",
                format!(
                    "retired_verifier_sha256 mismatch for '{}' at accepted base '{accepted_base_sha}': declared '{}', actual '{actual_retired_sha256}'",
                    transition.retired_verifier_path, transition.retired_verifier_sha256
                ),
            ));
        }
        let (replacement_sha256, replacement_non_empty) = git_regular_blob_sha256_at_rev(
            checkout_root,
            candidate_head_sha,
            &transition.replacement_verifier_path,
        )
        .ok_or_else(|| {
            contract_transition_error(
                "CONTRACT_TRANSITION_REPLACEMENT_MISSING",
                format!(
                    "replacement_verifier_path '{}' does not exist as a regular file in candidate commit '{candidate_head_sha}'",
                    transition.replacement_verifier_path
                ),
            )
        })?;
        if !replacement_non_empty {
            return Err(contract_transition_error(
                "CONTRACT_TRANSITION_REPLACEMENT_MISSING",
                format!(
                    "replacement_verifier_path '{}' in candidate commit '{candidate_head_sha}' must be non-empty",
                    transition.replacement_verifier_path
                ),
            ));
        }
        if !replacement_verifier_covered_by_pass2(
            checkout_root,
            head_tree,
            candidate_commands,
            candidate_contract,
            &transition.replacement_verifier_path,
        ) {
            return Err(contract_transition_error(
                "CONTRACT_TRANSITION_REPLACEMENT_UNCOVERED",
                format!(
                    "replacement_verifier_path '{}' is not covered by Pass 2 candidate proof commands",
                    transition.replacement_verifier_path
                ),
            ));
        }
        if require_changed_path
            && !changed_verifier_paths.contains(&transition.retired_verifier_path)
        {
            return Ok(());
        }
        if !retired_seen.insert(transition.retired_verifier_path.clone()) {
            return Err(contract_transition_error(
                "CONTRACT_TRANSITION_DUPLICATE_PATH",
                format!(
                    "multiple active contract transitions target retired_verifier_path '{}'",
                    transition.retired_verifier_path
                ),
            ));
        }
        let transition_digest = super::readiness_evidence::digest(&(
            CONTRACT_TRANSITION_SCHEMA,
            &normalized_base_sha,
            &transition.accepted_base_sha,
            &transition.retired_verifier_path,
            &transition.retired_verifier_sha256,
            &transition.replacement_verifier_path,
            &replacement_sha256,
            &transition.owner_decision_ref,
            &transition.reason,
            authority_basis,
            verified_owner_key.as_deref().unwrap_or(""),
        ))
        .map_err(|_| PlanningFailure::Serialization)?;
        applied.push(AppliedContractTransition {
            schema: CONTRACT_TRANSITION_SCHEMA.to_string(),
            accepted_base_sha: normalized_base_sha.clone(),
            declared_base_sha: transition.accepted_base_sha.clone(),
            retired_verifier_path: transition.retired_verifier_path.clone(),
            retired_verifier_sha256: actual_retired_sha256,
            replacement_verifier_path: transition.replacement_verifier_path.clone(),
            replacement_verifier_sha256: replacement_sha256,
            owner_decision_ref: transition.owner_decision_ref.clone(),
            reason: transition.reason.clone(),
            authority_basis: authority_basis.to_string(),
            owner_public_key_hex: verified_owner_key,
            transition_digest,
        });
        Ok(())
    };

    // 1. Evaluate all candidate-introduced transitions strictly fail-closed:
    //    every newly introduced transition MUST be validly signed by an owner
    //    key pinned on `accepted_base_sha` and bound to exact `accepted_base_sha`.
    for transition in inputs.candidate_transitions {
        if inputs.accepted_transitions.contains(transition) {
            continue;
        }
        let verified_owner_key =
            verify_contract_transition_ed25519(transition, &trusted_owner_keys)?;
        if transition.accepted_base_sha != normalized_base_sha {
            return Err(contract_transition_error(
                "CONTRACT_TRANSITION_BASE_SHA_MISMATCH",
                format!(
                    "contract transition for '{}' targets accepted_base_sha '{}', but actual accepted base is '{normalized_base_sha}'",
                    transition.retired_verifier_path, transition.accepted_base_sha
                ),
            ));
        }
        verify_active_transition(
            transition,
            "owner_ed25519_signed",
            Some(verified_owner_key),
            true,
        )?;
    }

    // 2. Evaluate accepted-base-declared transitions. Stale historical entries
    //    whose `accepted_base_sha` does not bind the current accepted base remain
    //    inert (never applied) so subsequent unrelated PRs are unaffected.
    for transition in inputs.accepted_transitions {
        if validate_single_contract_transition_schema(transition).is_err() {
            continue;
        }
        let is_signed =
            transition.owner_public_key_hex.is_some() || transition.signature_hex.is_some();
        let (bound_to_current_base, authority_basis, verified_owner_key) = if is_signed {
            if transition.accepted_base_sha != normalized_base_sha {
                (false, "", None)
            } else {
                let pk = verify_contract_transition_ed25519(transition, &trusted_owner_keys)?;
                (true, "owner_ed25519_signed", Some(pk))
            }
        } else if transition.accepted_base_sha == normalized_base_sha
            || accepted_base_transition_matches_parent_introduction(
                checkout_root,
                accepted_base_sha,
                transition,
            )
        {
            (true, "accepted_base_declared", None)
        } else {
            (false, "", None)
        };
        if !bound_to_current_base
            || !changed_verifier_paths.contains(&transition.retired_verifier_path)
        {
            continue;
        }
        verify_active_transition(transition, authority_basis, verified_owner_key, true)?;
    }

    Ok(applied)
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn validate_execution_target(
    command: &ProofDef,
    program: &str,
    toolchain_files: &BTreeMap<String, String>,
) -> Result<(), PlanningFailure> {
    if !Path::new(program).is_absolute()
        || program.contains('\0')
        || toolchain_files.is_empty()
        || toolchain_files.iter().any(|(name, path)| {
            name.trim().is_empty()
                || name == "program"
                || !Path::new(path).is_absolute()
                || path.contains('\0')
        })
    {
        return Err(invalid(format!(
            "invalid explicit execution/toolchain/budget: {}",
            command.name
        )));
    }
    // A reviewed canonical program may resolve a named installed command;
    // absolute proof commands must match it exactly. No silent substitution.
    let declared = Path::new(&command.command);
    if (declared.is_absolute() && command.command != program)
        || (!declared.is_absolute()
            && (declared.components().count() != 1
                || declared.file_name() != Path::new(program).file_name()))
    {
        return Err(invalid(format!(
            "execution program differs from proof command: {}",
            command.name
        )));
    }
    Ok(())
}

pub fn validate_contract(
    declaration: &ProfileDeclaration,
    sources: &SourceInventory,
    commands: &[ProofDef],
    contract: &RepositoryContract,
) -> Result<(), PlanningFailure> {
    if declaration.id != REQUIRED_PROFILE {
        return Err(PlanningFailure::UnknownProfile(declaration.id.clone()));
    }
    if sources.files.is_empty()
        || sources
            .files
            .keys()
            .any(|path| !relative(path) || path == ".decapod/config.toml")
        || sources
            .files
            .values()
            .any(|digest| !super::readiness_profile::valid_digest(digest))
        || sources.digest()? != declaration.reviewed_sources_digest
    {
        return Err(PlanningFailure::SourceContractChanged);
    }
    if command_contract_digest(commands, contract)? != contract.reviewed_commands_digest {
        return Err(invalid(
            "STALE_COMMAND_CONTRACT: review commands, execution inputs and source coverage before updating the digest",
        ));
    }
    if commands.is_empty() || commands.len() > 256 {
        return Err(invalid(
            "a bounded nonempty required command set is mandatory",
        ));
    }
    let mut names = BTreeSet::new();
    for command in commands {
        if command.name.trim().is_empty()
            || command.command.trim().is_empty()
            || !command.required
            || !names.insert(command.name.clone())
        {
            return Err(invalid(
                "commands need unique nonempty names, programs and required=true",
            ));
        }
        let execution = contract
            .executions
            .get(&command.name)
            .ok_or_else(|| invalid(format!("missing execution declaration: {}", command.name)))?;
        if (execution.directory != "." && !relative(&execution.directory))
            || execution.timeout_seconds == 0
            || execution.timeout_seconds > 7200
        {
            return Err(invalid(format!(
                "invalid explicit execution/toolchain/budget: {}",
                command.name
            )));
        }
        if execution.platforms.is_empty() {
            validate_execution_target(command, &execution.program, &execution.toolchain_files)?;
        } else {
            if !execution.program.is_empty() || !execution.toolchain_files.is_empty() {
                return Err(invalid(format!(
                    "execution {} cannot mix top-level program/toolchain_files with platforms",
                    command.name
                )));
            }
            for (platform_key, platform_exec) in &execution.platforms {
                if !is_valid_platform_key(platform_key) {
                    return Err(invalid(format!(
                        "unsupported platform key {platform_key:?} in execution {}",
                        command.name
                    )));
                }
                validate_execution_target(
                    command,
                    &platform_exec.program,
                    &platform_exec.toolchain_files,
                )?;
            }
        }
    }
    if contract.executions.keys().cloned().collect::<BTreeSet<_>>() != names {
        return Err(invalid(
            "execution declarations must exactly cover required commands",
        ));
    }
    let expected: BTreeSet<_> = sources
        .files
        .keys()
        .filter(|source| super::init_reconciliation::is_workflow(source))
        .cloned()
        .collect();
    let mut covered = BTreeSet::new();
    let mut mapped = BTreeSet::new();
    for row in &contract.source_coverage {
        if !expected.contains(&row.source) || !covered.insert(row.source.clone()) {
            return Err(invalid(
                "coverage must identify each discovered workflow exactly once, without exclusions",
            ));
        }
        if row.ci_only {
            // #1531: an honest CI-only declaration is a reviewed limitation, not
            // a coverage claim, so it must carry a reason and no local commands.
            if row.commands.is_empty()
                && row
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
            {
                return Err(invalid(
                    "ci_only coverage requires a nonempty reviewed reason",
                ));
            }
            if !row.commands.is_empty() {
                return Err(invalid(
                    "ci_only coverage must not map local commands; declare the limitation, not a false mapping",
                ));
            }
            continue;
        }
        if row.reason.is_some() {
            return Err(invalid("reason is only valid together with ci_only = true"));
        }
        if row.commands.is_empty() {
            return Err(invalid(
                "coverage must identify each discovered workflow exactly once, without exclusions",
            ));
        }
        let mut row_names = BTreeSet::new();
        for name in &row.commands {
            if !names.contains(name) || !row_names.insert(name) {
                return Err(invalid(
                    "source coverage references an unknown or duplicate required command",
                ));
            }
            mapped.insert(name.clone());
        }
    }
    if covered != expected {
        return Err(invalid(
            "one or more discovered workflows have no reviewed local proof mapping",
        ));
    }
    // Repositories without hosted workflows still have their declared local
    // build/test contract. All commands execute regardless of source mapping.
    // #1531: when every discovered workflow is a reviewed ci_only limitation,
    // no row maps commands by design, so the local contract stands on its own
    // and this invariant must not reject it.
    if !expected.is_empty() && !mapped.is_empty() && mapped != names {
        return Err(invalid(
            "every required command must appear in the reviewed workflow coverage",
        ));
    }
    validate_targets(contract, &names)?;
    validate_non_verification_paths(contract, commands, Some(sources))?;
    Ok(())
}

fn validate_non_verification_paths(
    contract: &RepositoryContract,
    commands: &[ProofDef],
    sources: Option<&SourceInventory>,
) -> Result<(), PlanningFailure> {
    if contract.non_verification_paths.len() > 256 {
        return Err(invalid("non_verification_paths exceed bounded count (256)"));
    }
    let mut seen = BTreeSet::new();
    for pattern in &contract.non_verification_paths {
        if !valid_shared_input_pattern(pattern) || !seen.insert(pattern) {
            return Err(invalid(format!(
                "invalid or duplicate non_verification_paths pattern {pattern:?}"
            )));
        }
        if pattern == ".decapod"
            || pattern.starts_with(".decapod/")
            || matches_shared_input(pattern, ".decapod/config.toml")
            || matches_shared_input(pattern, ".decapod/repository-policy-signers.json")
        {
            return Err(invalid(format!(
                "non_verification_paths pattern {pattern:?} cannot cover .decapod/ governance paths"
            )));
        }
        if super::init_reconciliation::is_workflow(pattern)
            || pattern == ".github"
            || pattern == ".github/workflows"
            || pattern.starts_with(".github/workflows/")
            || pattern == ".buildkite"
            || pattern.starts_with(".buildkite/")
            || matches_shared_input(pattern, ".github/workflows/ci.yml")
            || matches_shared_input(pattern, ".buildkite/pipeline.yml")
        {
            return Err(invalid(format!(
                "non_verification_paths pattern {pattern:?} cannot cover workflow files"
            )));
        }
        for row in &contract.source_coverage {
            if matches_shared_input(pattern, &row.source) {
                return Err(invalid(format!(
                    "non_verification_paths pattern {pattern:?} overlaps covered workflow {:?}",
                    row.source
                )));
            }
        }
        for cmd in commands {
            for candidate_str in
                std::iter::once(cmd.command.as_str()).chain(cmd.args.iter().map(String::as_str))
            {
                let clean = candidate_str.strip_prefix("./").unwrap_or(candidate_str);
                if relative(clean) && matches_shared_input(pattern, clean) {
                    return Err(invalid(format!(
                        "non_verification_paths pattern {pattern:?} overlaps accepted command {:?} path {clean:?}",
                        cmd.name
                    )));
                }
            }
        }
        for (cmd_name, exec) in &contract.executions {
            let dir = exec.directory.trim_end_matches('/');
            if dir != "." && relative(dir) && matches_shared_input(pattern, dir) {
                return Err(invalid(format!(
                    "non_verification_paths pattern {pattern:?} overlaps execution directory {dir:?} for command {cmd_name:?}"
                )));
            }
            for env_val in exec
                .environment
                .values()
                .chain(exec.platforms.values().flat_map(|p| p.environment.values()))
            {
                let clean = env_val.strip_prefix("./").unwrap_or(env_val);
                if relative(clean) && matches_shared_input(pattern, clean) {
                    return Err(invalid(format!(
                        "non_verification_paths pattern {pattern:?} overlaps execution environment path {clean:?} for command {cmd_name:?}"
                    )));
                }
            }
        }
        if let Some(sources) = sources {
            for path in sources.files.keys() {
                if !matches_shared_input(pattern, path) {
                    continue;
                }
                if super::init_reconciliation::is_workflow(path)
                    || path_is_directly_referenced_in_contract(path, commands, contract)
                {
                    return Err(invalid(format!(
                        "non_verification_paths pattern {pattern:?} overlaps verification-relevant path {path:?}"
                    )));
                }
            }
        }
    }
    Ok(())
}

fn valid_target_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.len() <= 128
        && !name.chars().any(|ch| ch.is_control() || ch.is_whitespace())
}

fn valid_shared_input_pattern(pattern: &str) -> bool {
    if pattern.is_empty()
        || pattern != pattern.trim()
        || pattern.len() > 512
        || pattern.starts_with('/')
        || pattern.contains(['\\', '\0', '\n', '\r', '?'])
        || pattern.contains("***")
    {
        return false;
    }
    let trimmed = pattern.strip_suffix('/').unwrap_or(pattern);
    if trimmed.is_empty() || trimmed.contains("//") {
        return false;
    }
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.len() > 64 {
        return false;
    }
    !segments.iter().any(|seg| {
        seg.is_empty() || *seg == "." || *seg == ".." || (seg.contains("**") && *seg != "**")
    })
}

fn segment_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn matches_shared_input(pattern: &str, path: &str) -> bool {
    if !valid_shared_input_pattern(pattern) || !relative(path) {
        return false;
    }
    if pattern.ends_with('/') {
        return path.starts_with(pattern);
    }
    if !pattern.contains('*') {
        return path == pattern || path.starts_with(&format!("{pattern}/"));
    }
    let pat_segs: Vec<&str> = pattern.split('/').collect();
    let path_segs: Vec<&str> = path.split('/').collect();
    if pat_segs.len() > 64 || path_segs.len() > 64 {
        return false;
    }
    let m = pat_segs.len();
    let n = path_segs.len();
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if pat_segs[i - 1] == "**" {
            dp[i][0] = dp[i - 1][0];
        }
        for j in 1..=n {
            if pat_segs[i - 1] == "**" {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if dp[i - 1][j - 1] && segment_glob_match(pat_segs[i - 1], path_segs[j - 1]) {
                dp[i][j] = true;
            }
        }
    }
    dp[m][n]
}

fn check_target_cycles(contract: &RepositoryContract) -> Result<(), PlanningFailure> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mark {
        Visiting,
        Visited,
    }
    fn visit<'a>(
        name: &'a str,
        contract: &'a RepositoryContract,
        marks: &mut BTreeMap<&'a str, Mark>,
    ) -> Result<(), PlanningFailure> {
        match marks.get(name).copied() {
            Some(Mark::Visited) => return Ok(()),
            Some(Mark::Visiting) => {
                return Err(invalid(format!(
                    "DEPLOYMENT_TARGET_CYCLE: cyclic depends_on involving target {name:?}"
                )));
            }
            None => {}
        }
        marks.insert(name, Mark::Visiting);
        let def = contract.targets.get(name).ok_or_else(|| {
            invalid(format!(
                "deployment target dependency {name:?} is not declared"
            ))
        })?;
        for dep in &def.depends_on {
            if dep == name {
                return Err(invalid(format!(
                    "DEPLOYMENT_TARGET_CYCLE: target {name:?} cannot depend on itself"
                )));
            }
            visit(dep, contract, marks)?;
        }
        marks.insert(name, Mark::Visited);
        Ok(())
    }
    let mut marks = BTreeMap::new();
    for name in contract.targets.keys() {
        visit(name, contract, &mut marks)?;
    }
    Ok(())
}

fn validate_targets(
    contract: &RepositoryContract,
    known_commands: &BTreeSet<String>,
) -> Result<(), PlanningFailure> {
    if contract.targets.len() > 256 {
        return Err(invalid("deployment targets exceed bounded count (256)"));
    }
    for (name, target) in &contract.targets {
        if !valid_target_name(name) {
            return Err(invalid(format!("invalid deployment target name {name:?}")));
        }
        if target.commands.is_empty() || target.commands.len() > 256 {
            return Err(invalid(format!(
                "deployment target {name:?} must declare a bounded nonempty command list"
            )));
        }
        let mut seen_commands = BTreeSet::new();
        for cmd in &target.commands {
            if !known_commands.contains(cmd) || !seen_commands.insert(cmd) {
                return Err(invalid(format!(
                    "deployment target {name:?} references unknown or duplicate command {cmd:?}"
                )));
            }
        }
        if target.depends_on.len() > 256 {
            return Err(invalid(format!(
                "deployment target {name:?} depends_on exceeds bounded count (256)"
            )));
        }
        let mut seen_deps = BTreeSet::new();
        for dep in &target.depends_on {
            if dep == name || !contract.targets.contains_key(dep) || !seen_deps.insert(dep) {
                return Err(invalid(format!(
                    "deployment target {name:?} has unknown, cyclic or duplicate depends_on {dep:?}"
                )));
            }
        }
        if target.shared_inputs.len() > 256 {
            return Err(invalid(format!(
                "deployment target {name:?} shared_inputs exceed bounded count (256)"
            )));
        }
        let mut seen_inputs = BTreeSet::new();
        for pattern in &target.shared_inputs {
            if !valid_shared_input_pattern(pattern) || !seen_inputs.insert(pattern) {
                return Err(invalid(format!(
                    "deployment target {name:?} has invalid or duplicate shared_inputs pattern {pattern:?}"
                )));
            }
        }
        if target.platforms.len() > 16 {
            return Err(invalid(format!(
                "deployment target {name:?} platforms exceed bounded count (16)"
            )));
        }
        let mut seen_platforms = BTreeSet::new();
        for platform in &target.platforms {
            if !is_valid_platform_key(platform) || !seen_platforms.insert(platform) {
                return Err(invalid(format!(
                    "deployment target {name:?} has unsupported or duplicate platform key {platform:?}"
                )));
            }
        }
    }
    check_target_cycles(contract)
}

/// Resolve the transitive `depends_on` closure for `target`, expanded with any
/// additional targets whose `shared_inputs` intersect `changed_paths` (and
/// their transitive dependencies). Fails closed if diff context is missing,
/// `target` is unknown, or the target dependency graph is invalid/cyclic.
pub fn resolve_target_closure(
    contract: &RepositoryContract,
    target: &str,
    changed_paths: Option<&BTreeSet<String>>,
) -> Result<ResolvedTargetScope, PlanningFailure> {
    let changed_paths = changed_paths.ok_or_else(|| {
        invalid(
            "MISSING_SHARED_INPUT_DIFF_CONTEXT: changed paths between accepted base and candidate are required to resolve deployment target closure",
        )
    })?;
    if changed_paths.iter().any(|path| !relative(path)) {
        return Err(PlanningFailure::InvalidFacts);
    }
    if !valid_target_name(target) || !contract.targets.contains_key(target) {
        return Err(invalid(format!(
            "UNKNOWN_DEPLOYMENT_TARGET: deployment target {target:?} is not declared in proof.repository_contract.targets"
        )));
    }
    let known_commands: BTreeSet<String> = contract.executions.keys().cloned().collect();
    validate_targets(contract, &known_commands)?;

    let mut shared_input_targets = BTreeSet::new();
    let mut resolved_set = BTreeSet::new();
    let mut stack = vec![target.to_string()];
    for (candidate_name, candidate_def) in &contract.targets {
        if candidate_def.shared_inputs.iter().any(|pattern| {
            changed_paths
                .iter()
                .any(|changed| matches_shared_input(pattern, changed))
        }) {
            shared_input_targets.insert(candidate_name.clone());
            stack.push(candidate_name.clone());
        }
    }
    while let Some(current) = stack.pop() {
        if !resolved_set.insert(current.clone()) {
            continue;
        }
        let def = contract.targets.get(&current).ok_or_else(|| {
            invalid(format!(
                "UNKNOWN_DEPLOYMENT_TARGET: dependency {current:?} missing"
            ))
        })?;
        for dep in &def.depends_on {
            if !resolved_set.contains(dep) {
                stack.push(dep.clone());
            }
        }
    }
    let mut commands = BTreeSet::new();
    let resolved_targets: Vec<String> = resolved_set.into_iter().collect();
    for name in &resolved_targets {
        let def = &contract.targets[name];
        commands.extend(def.commands.iter().cloned());
    }
    if commands.is_empty() {
        return Err(invalid(format!(
            "deployment target {target:?} resolved to an empty command closure"
        )));
    }
    Ok(ResolvedTargetScope {
        target: target.to_string(),
        resolved_targets,
        commands,
        shared_input_targets,
    })
}

pub fn required_catalog(
    declaration: &ProfileDeclaration,
    sources: &SourceInventory,
    facts: &ApplicabilityFacts,
    commands: &[ProofDef],
    contract: &RepositoryContract,
) -> Result<RequiredCatalog, PlanningFailure> {
    required_catalog_for_target(declaration, sources, facts, commands, contract, None)
}

pub fn required_catalog_for_target(
    declaration: &ProfileDeclaration,
    sources: &SourceInventory,
    facts: &ApplicabilityFacts,
    commands: &[ProofDef],
    contract: &RepositoryContract,
    target: Option<&str>,
) -> Result<RequiredCatalog, PlanningFailure> {
    validate_contract(declaration, sources, commands, contract)?;
    if facts.event != "pull_request" || facts.target_branch.trim().is_empty() {
        return Err(PlanningFailure::InvalidFacts);
    }
    let target_scope = match target {
        Some(target_name) => Some(resolve_target_closure(
            contract,
            target_name,
            Some(&facts.changed_paths),
        )?),
        None => None,
    };
    let source_inventory_digest = sources.digest()?;
    let catalog_inventory_digest = match &target_scope {
        Some(scope) => super::readiness_evidence::digest(&(&source_inventory_digest, scope))
            .map_err(|_| PlanningFailure::Serialization)?,
        None => source_inventory_digest.clone(),
    };
    let evidence_scope = if target_scope.is_some() {
        TARGET_READINESS_SCOPE
    } else {
        READINESS_SCOPE
    };
    let mut obligations = Vec::new();
    let mut out_of_scope_stages = Vec::new();
    for command in commands {
        if let Some(scope) = &target_scope
            && !scope.commands.contains(&command.name)
        {
            out_of_scope_stages.push(StageDisposition {
                stage: command.name.clone(),
                key: None,
                disposition: StageDispositionKind::NonApplicable,
                policy: REQUIRED_PROFILE.into(),
                reason: format!(
                    "Command excluded by reviewed deployment target scope {:?} (resolved closure: {}); provides no full-repository or unrelated-target assurance",
                    scope.target,
                    scope.resolved_targets.join(", ")
                ),
                evidence_scope: "out_of_target_scope_no_assurance".into(),
            });
            continue;
        }
        let key = CheckKey {
            provider: Provider::Native,
            workflow: ".decapod/config.toml".into(),
            job: command.name.clone(),
            matrix: BTreeMap::new(),
            profile: REQUIRED_PROFILE.into(),
        };
        let definition_digest = match &target_scope {
            Some(scope) => super::readiness_evidence::digest(&(
                &source_inventory_digest,
                &contract.reviewed_commands_digest,
                command,
                &contract.executions[&command.name],
                scope,
            )),
            None => super::readiness_evidence::digest(&(
                &source_inventory_digest,
                &contract.reviewed_commands_digest,
                command,
                &contract.executions[&command.name],
            )),
        }
        .map_err(|_| PlanningFailure::Serialization)?;
        obligations.push(Obligation {
            key,
            kind: CheckKind::RepositoryLocal,
            role: InvocationRole::SourceCheck,
            definition_digest,
        });
    }
    let mut stages: Vec<_> = obligations
        .iter()
        .map(|row| StageDisposition {
            stage: row.key.job.clone(),
            key: Some(row.key.clone()),
            disposition: StageDispositionKind::Real,
            policy: REQUIRED_PROFILE.into(),
            reason:
                "Required repository-declared local command; actual bounded execution is mandatory"
                    .into(),
            evidence_scope: evidence_scope.into(),
        })
        .collect();
    stages.extend(out_of_scope_stages);
    // #1531: a ci_only row is reported as an explicit reviewed limitation, so
    // validation-results.v3 shows it as NonApplicable and never counts it as a
    // passed check.
    for row in &contract.source_coverage {
        if row.ci_only {
            stages.push(StageDisposition {
                stage: row.source.clone(),
                key: None,
                disposition: StageDispositionKind::NonApplicable,
                policy: REQUIRED_PROFILE.into(),
                reason: format!(
                    "Reviewed CI-only limitation: no local proof mapping for this workflow; never counted as a passed check. Reason: {}",
                    row.reason.clone().unwrap_or_default()
                ),
                evidence_scope: evidence_scope.into(),
            });
        }
    }
    stages.push(StageDisposition { stage: "hosted-ci-and-release".into(), key: None,
        disposition: StageDispositionKind::NonApplicable, policy: REQUIRED_PROFILE.into(),
        reason: "Local contract mappings do not attest hosted workflow, platform matrix, release packaging or deployment execution".into(),
        evidence_scope: "no_hosted_ci_or_release_assurance".into() });
    Ok(RequiredCatalog::repository_local(
        obligations,
        stages,
        facts.clone(),
        catalog_inventory_digest,
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/core/repository_profile_tests.rs"]
mod tests;
