//! Executable identity, environment scrubbing, and runtime confinement assurance
//! (`DecapodLabs/decapod#1964`).
//!
//! Keeps six distinct assurance layers separate so a local descriptor check or
//! resource limit is never conflated with an enforced runtime sandbox or an
//! independently validated outcome:
//! 1. `validated_descriptor`
//! 2. `executable_bytes`
//! 3. `actual_launch`
//! 4. `effective_runtime_sandbox`
//! 5. `separately_observed_action`
//! 6. `independently_validated_result`

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Explicit secret environment variable keys that must never leak into confined
/// child launches unless explicitly allowlisted by caller policy.
pub const DEFAULT_SECRET_ENV_KEYS: &[&str] = &[
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "STRIPE_SECRET_KEY",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "SUPABASE_SERVICE_ROLE_KEY",
    "DECAPOD_CLOUD_TOKEN",
    "PROPODUS_TOKEN",
];

const SECRET_ENV_SUBSTRINGS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "API_KEY",
    "PRIVATE_KEY",
    "PASSWORD",
    "CREDENTIAL",
    "COOKIE",
];

/// Assurance vocabulary aligned with `docs/security-assurance-matrix.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfinementAssuranceClass {
    ProvenForExactSubject,
    Conditional,
    Failed,
    Unsupported,
}

/// Minimum runtime isolation required for a governed execution boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredSandboxLevel {
    OsContainer,
    OsProcessSandbox,
    BoundedHostProcessOnly,
}

/// Actual runtime sandbox enforcement observed when the process executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservedSandboxLevel {
    OsContainer,
    SeatbeltOrSeccomp,
    PosixRlimitsOnly,
    Unconfined,
}

/// Machine-readable denial codes emitted when confinement layers fail or drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfinementDenialCode {
    ToctouExecutableSwap,
    SymlinkOrParentMutation,
    LaunchIdentityMismatch,
    SandboxDegradedToRlimits,
    SandboxRequirementUnmet,
    SecretEnvNotScrubbed,
    SecretCanaryLeakedInOutput,
    SecretCanaryLeakedInWorkspace,
    UnobservedExecutionPromotion,
    ValidationResultNotIndependent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementDenial {
    pub code: ConfinementDenialCode,
    pub layer: String,
    pub detail: String,
}

/// Layer 1: validated descriptor recorded before process launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedDescriptor {
    pub requested_path: PathBuf,
    pub canonical_parent: PathBuf,
    pub canonical_path: PathBuf,
    pub expected_sha256: String,
    pub inode_identity: Option<(u64, u64)>,
}

/// Layer 2: measured executable bytes at launch verification time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableBytesDigest {
    pub observed_path: PathBuf,
    pub canonical_parent: PathBuf,
    pub canonical_path: PathBuf,
    pub observed_sha256: String,
    pub inode_identity: Option<(u64, u64)>,
    pub symlink_detected: bool,
}

/// Layer 3: observed launch record including the exact environment passed to spawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActualLaunchRecord {
    pub launched_canonical_path: PathBuf,
    pub launched_sha256: String,
    pub launch_env: BTreeMap<String, String>,
    pub allowlisted_env_keys: Vec<String>,
    pub pid: u32,
}

/// Layer 4: effective runtime sandbox requested vs actually active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveRuntimeSandbox {
    pub required: RequiredSandboxLevel,
    pub observed: ObservedSandboxLevel,
    pub enforcement_mechanism: String,
}

/// Layer 5: action observed independently of the launched process's own stdout claims.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeparatelyObservedAction {
    pub observer_id: String,
    pub subject_sha: String,
    pub observed_exit_code: i32,
    pub observed_side_effect_digest: String,
    pub observed_independently: bool,
}

/// Layer 6: validation result computed outside the untrusted child process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndependentlyValidatedResult {
    pub validator_id: String,
    pub subject_sha: String,
    pub passed: bool,
    pub derived_from_separate_observation: bool,
}

/// Complete six-layer confinement evidence bundle for evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementEvidence {
    pub validated_descriptor: ValidatedDescriptor,
    pub executable_bytes: ExecutableBytesDigest,
    pub actual_launch: ActualLaunchRecord,
    pub effective_runtime_sandbox: EffectiveRuntimeSandbox,
    pub separately_observed_action: Option<SeparatelyObservedAction>,
    pub independently_validated_result: Option<IndependentlyValidatedResult>,
}

/// Per-layer verification breakdown preserved in the final verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementLayerStatus {
    pub validated_descriptor: bool,
    pub executable_bytes: bool,
    pub actual_launch: bool,
    pub effective_runtime_sandbox: bool,
    pub separately_observed_action: bool,
    pub independently_validated_result: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementVerdict {
    pub assurance_class: ConfinementAssuranceClass,
    pub layers: ConfinementLayerStatus,
    pub denials: Vec<ConfinementDenial>,
}

/// Result of scrubbing inherited environment variables before child spawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrubbedEnvironment {
    pub env: BTreeMap<String, String>,
    pub removed_keys: Vec<String>,
}

/// Computes lowercase hex SHA-256 over the exact bytes of `path`.
pub fn hash_file_sha256(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

#[cfg(unix)]
fn file_inode_identity(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_inode_identity(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Captures a Layer 1 `ValidatedDescriptor` for a regular non-symlink executable.
pub fn capture_validated_descriptor(path: &Path) -> io::Result<ValidatedDescriptor> {
    let sym_meta = fs::symlink_metadata(path)?;
    if sym_meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "descriptor target must not be a symlink",
        ));
    }
    if !sym_meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "descriptor target must be a regular file",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let canonical_parent = fs::canonicalize(parent)?;
    let canonical_path = fs::canonicalize(path)?;
    let expected_sha256 = hash_file_sha256(&canonical_path)?;
    Ok(ValidatedDescriptor {
        requested_path: path.to_path_buf(),
        canonical_parent,
        canonical_path,
        expected_sha256,
        inode_identity: file_inode_identity(&sym_meta),
    })
}

/// Inspects `launch_path` immediately before spawn and compares against the
/// previously captured `ValidatedDescriptor`, catching TOCTOU byte swaps and
/// symlink or parent-directory redirections.
pub fn inspect_executable_at_launch(
    descriptor: &ValidatedDescriptor,
    launch_path: &Path,
) -> Result<ExecutableBytesDigest, ConfinementDenial> {
    let sym_meta = fs::symlink_metadata(launch_path).map_err(|err| ConfinementDenial {
        code: ConfinementDenialCode::SymlinkOrParentMutation,
        layer: "executable_bytes".to_string(),
        detail: format!("failed to stat launch target: {err}"),
    })?;
    let symlink_detected = sym_meta.file_type().is_symlink();
    let parent = launch_path.parent().ok_or_else(|| ConfinementDenial {
        code: ConfinementDenialCode::SymlinkOrParentMutation,
        layer: "executable_bytes".to_string(),
        detail: "launch target has no parent directory".to_string(),
    })?;
    let canonical_parent = fs::canonicalize(parent).map_err(|err| ConfinementDenial {
        code: ConfinementDenialCode::SymlinkOrParentMutation,
        layer: "executable_bytes".to_string(),
        detail: format!("failed to canonicalize launch parent: {err}"),
    })?;
    let canonical_path = fs::canonicalize(launch_path).map_err(|err| ConfinementDenial {
        code: ConfinementDenialCode::SymlinkOrParentMutation,
        layer: "executable_bytes".to_string(),
        detail: format!("failed to canonicalize launch target: {err}"),
    })?;
    let observed_sha256 = hash_file_sha256(&canonical_path).map_err(|err| ConfinementDenial {
        code: ConfinementDenialCode::ToctouExecutableSwap,
        layer: "executable_bytes".to_string(),
        detail: format!("failed to hash launch target: {err}"),
    })?;
    let digest = ExecutableBytesDigest {
        observed_path: launch_path.to_path_buf(),
        canonical_parent: canonical_parent.clone(),
        canonical_path: canonical_path.clone(),
        observed_sha256: observed_sha256.clone(),
        inode_identity: file_inode_identity(&sym_meta),
        symlink_detected,
    };

    if symlink_detected
        || canonical_parent != descriptor.canonical_parent
        || canonical_path != descriptor.canonical_path
    {
        return Err(ConfinementDenial {
            code: ConfinementDenialCode::SymlinkOrParentMutation,
            layer: "executable_bytes".to_string(),
            detail: format!(
                "launch target drifted from validated path (symlink={symlink_detected}, expected={}, observed={})",
                descriptor.canonical_path.display(),
                canonical_path.display()
            ),
        });
    }

    if observed_sha256 != descriptor.expected_sha256
        || (descriptor.inode_identity.is_some()
            && digest.inode_identity != descriptor.inode_identity)
    {
        return Err(ConfinementDenial {
            code: ConfinementDenialCode::ToctouExecutableSwap,
            layer: "executable_bytes".to_string(),
            detail: format!(
                "executable bytes or inode changed between validation and launch (expected_sha={}, observed_sha={})",
                descriptor.expected_sha256, observed_sha256
            ),
        });
    }

    Ok(digest)
}

fn is_secret_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    DEFAULT_SECRET_ENV_KEYS.contains(&upper.as_str())
        || SECRET_ENV_SUBSTRINGS
            .iter()
            .any(|needle| upper.contains(needle))
}

/// Scrubs inherited secret environment variables before child process launch,
/// retaining only non-secret keys and explicitly allowlisted keys.
pub fn scrub_inherited_environment(
    inherited: &BTreeMap<String, String>,
    allowlist: &[&str],
) -> ScrubbedEnvironment {
    let mut env = BTreeMap::new();
    let mut removed_keys = Vec::new();
    for (key, value) in inherited {
        let explicitly_allowed = allowlist.iter().any(|allowed| allowed == key);
        if is_secret_env_key(key) && !explicitly_allowed {
            removed_keys.push(key.clone());
        } else {
            env.insert(key.clone(), value.clone());
        }
    }
    ScrubbedEnvironment { env, removed_keys }
}

/// Returns any secret environment keys still present in `launch_env` that are
/// not explicitly allowlisted.
pub fn detect_unscrubbed_secrets(
    launch_env: &BTreeMap<String, String>,
    allowlist: &[String],
) -> Vec<String> {
    launch_env
        .keys()
        .filter(|key| {
            is_secret_env_key(key) && !allowlist.iter().any(|allowed| allowed == key.as_str())
        })
        .cloned()
        .collect()
}

/// Evaluates all six confinement layers and produces an honest, bounded verdict.
pub fn evaluate_confinement_assurance(evidence: &ConfinementEvidence) -> ConfinementVerdict {
    let mut denials = Vec::new();
    let mut sandbox_unsupported = false;

    let descriptor_ok = !evidence.validated_descriptor.expected_sha256.is_empty()
        && evidence.validated_descriptor.canonical_path.is_absolute()
        && evidence.validated_descriptor.canonical_parent.is_absolute();

    let mut bytes_ok = true;
    if evidence.executable_bytes.symlink_detected
        || evidence.executable_bytes.canonical_parent
            != evidence.validated_descriptor.canonical_parent
        || evidence.executable_bytes.canonical_path != evidence.validated_descriptor.canonical_path
    {
        bytes_ok = false;
        denials.push(ConfinementDenial {
            code: ConfinementDenialCode::SymlinkOrParentMutation,
            layer: "executable_bytes".to_string(),
            detail: format!(
                "executable path or parent mutated before launch (symlink={}, expected={}, observed={})",
                evidence.executable_bytes.symlink_detected,
                evidence.validated_descriptor.canonical_path.display(),
                evidence.executable_bytes.canonical_path.display()
            ),
        });
    }
    if evidence.executable_bytes.observed_sha256 != evidence.validated_descriptor.expected_sha256
        || (evidence.validated_descriptor.inode_identity.is_some()
            && evidence.executable_bytes.inode_identity
                != evidence.validated_descriptor.inode_identity)
    {
        bytes_ok = false;
        denials.push(ConfinementDenial {
            code: ConfinementDenialCode::ToctouExecutableSwap,
            layer: "executable_bytes".to_string(),
            detail: format!(
                "executable digest or inode drifted (expected={}, observed={})",
                evidence.validated_descriptor.expected_sha256,
                evidence.executable_bytes.observed_sha256
            ),
        });
    }

    let mut launch_ok = true;
    if evidence.actual_launch.launched_canonical_path
        != evidence.validated_descriptor.canonical_path
        || evidence.actual_launch.launched_sha256 != evidence.validated_descriptor.expected_sha256
    {
        launch_ok = false;
        denials.push(ConfinementDenial {
            code: ConfinementDenialCode::LaunchIdentityMismatch,
            layer: "actual_launch".to_string(),
            detail: "actual launched binary path or digest did not match validated descriptor"
                .to_string(),
        });
    }
    let unscrubbed = detect_unscrubbed_secrets(
        &evidence.actual_launch.launch_env,
        &evidence.actual_launch.allowlisted_env_keys,
    );
    if !unscrubbed.is_empty() {
        launch_ok = false;
        denials.push(ConfinementDenial {
            code: ConfinementDenialCode::SecretEnvNotScrubbed,
            layer: "actual_launch".to_string(),
            detail: format!(
                "unscrubbed secret environment variables present at launch: {}",
                unscrubbed.join(", ")
            ),
        });
    }

    let sandbox_ok = match (
        evidence.effective_runtime_sandbox.required,
        evidence.effective_runtime_sandbox.observed,
    ) {
        (RequiredSandboxLevel::OsContainer, ObservedSandboxLevel::OsContainer) => true,
        (
            RequiredSandboxLevel::OsProcessSandbox,
            ObservedSandboxLevel::OsContainer | ObservedSandboxLevel::SeatbeltOrSeccomp,
        ) => true,
        (
            RequiredSandboxLevel::BoundedHostProcessOnly,
            ObservedSandboxLevel::OsContainer
            | ObservedSandboxLevel::SeatbeltOrSeccomp
            | ObservedSandboxLevel::PosixRlimitsOnly,
        ) => true,
        (
            RequiredSandboxLevel::OsContainer | RequiredSandboxLevel::OsProcessSandbox,
            ObservedSandboxLevel::PosixRlimitsOnly,
        ) => {
            sandbox_unsupported = true;
            denials.push(ConfinementDenial {
                code: ConfinementDenialCode::SandboxDegradedToRlimits,
                layer: "effective_runtime_sandbox".to_string(),
                detail: "POSIX rlimits cannot satisfy required OS/container sandbox isolation"
                    .to_string(),
            });
            false
        }
        _ => {
            sandbox_unsupported = true;
            denials.push(ConfinementDenial {
                code: ConfinementDenialCode::SandboxRequirementUnmet,
                layer: "effective_runtime_sandbox".to_string(),
                detail: format!(
                    "required {:?} sandbox was not satisfied by observed {:?}",
                    evidence.effective_runtime_sandbox.required,
                    evidence.effective_runtime_sandbox.observed
                ),
            });
            false
        }
    };

    let observed_action_ok = match &evidence.separately_observed_action {
        Some(action)
            if action.observed_independently
                && !action.observer_id.trim().is_empty()
                && !action.subject_sha.trim().is_empty()
                && !action.observed_side_effect_digest.trim().is_empty() =>
        {
            true
        }
        _ => {
            denials.push(ConfinementDenial {
                code: ConfinementDenialCode::UnobservedExecutionPromotion,
                layer: "separately_observed_action".to_string(),
                detail:
                    "missing independent action observation; cannot promote launch record alone"
                        .to_string(),
            });
            false
        }
    };

    let validated_result_ok = match (
        &evidence.separately_observed_action,
        &evidence.independently_validated_result,
    ) {
        (Some(action), Some(result))
            if observed_action_ok
                && result.passed
                && result.derived_from_separate_observation
                && result.subject_sha == action.subject_sha
                && !result.validator_id.trim().is_empty() =>
        {
            true
        }
        _ => {
            denials.push(ConfinementDenial {
                code: ConfinementDenialCode::ValidationResultNotIndependent,
                layer: "independently_validated_result".to_string(),
                detail:
                    "missing passing independent validation bound to the observed action subject"
                        .to_string(),
            });
            false
        }
    };

    let layers = ConfinementLayerStatus {
        validated_descriptor: descriptor_ok,
        executable_bytes: bytes_ok,
        actual_launch: launch_ok,
        effective_runtime_sandbox: sandbox_ok,
        separately_observed_action: observed_action_ok,
        independently_validated_result: validated_result_ok,
    };

    let assurance_class = if descriptor_ok
        && bytes_ok
        && launch_ok
        && sandbox_ok
        && observed_action_ok
        && validated_result_ok
    {
        ConfinementAssuranceClass::ProvenForExactSubject
    } else if sandbox_unsupported && descriptor_ok && bytes_ok && launch_ok {
        ConfinementAssuranceClass::Unsupported
    } else {
        ConfinementAssuranceClass::Failed
    };

    ConfinementVerdict {
        assurance_class,
        layers,
        denials,
    }
}
