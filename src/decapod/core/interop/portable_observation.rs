//! Optional offline portable signed observation import/export adapter (#2606).
//!
//! Extends `#2272` and `native_boundary.rs` while preserving the existing
//! host-reported evidence contract. Imported signed observations are strictly
//! descriptive: they NEVER grant validation credit, readiness, custody,
//! publication authority, merge authority, or per-effect admission, and they
//! NEVER turn imported text into commands, policy, required checks, or
//! approvals.
//!
//! Cryptographic verification reuses Decapod's existing offline `ring` Ed25519
//! verifier with zero mandatory runtime, network, or new signing infrastructure.

use crate::core::error::DecapodError;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Stable profile identifier for the offline portable signed observation adapter.
pub const PORTABLE_OBSERVATION_PROFILE_ID: &str = "decapod.portable-signed-observation";
/// Current profile version.
pub const PORTABLE_OBSERVATION_PROFILE_VERSION: &str = "1.0.0";
/// Supported envelope profile versions accepted by this adapter.
pub const SUPPORTED_PORTABLE_OBSERVATION_VERSIONS: &[&str] = &["1.0.0", "atrib.observation.v1"];
/// Upstream `atrib` conformance commit whose concepts this prototype aligns with.
pub const ATRIB_CONFORMANCE_REFERENCE_COMMIT: &str = "4a4eb11c72c5cd2892eb08c556855f3396be693f";
/// Licensing statement for synthetic conformance fixtures.
pub const SYNTHETIC_FIXTURE_LICENSE: &str =
    "Apache-2.0 OR MIT (synthetic Decapod conformance fixtures; zero copied proprietary payloads)";
/// Hard size cap enforced before parsing or persistence.
pub const MAX_PORTABLE_OBSERVATION_BYTES: usize = 64 * 1024;

const OBSERVATIONS_REL_DIR: &str = "interop/portable_observations";
const INDEX_FILENAME: &str = "index.json";

fn invalid(msg: impl Into<String>) -> DecapodError {
    DecapodError::ValidationError(msg.into())
}

fn is_secret_free(value: &str) -> bool {
    crate::core::trace::redact_string(value) == value
        && crate::core::db_maintenance::redact_secrets(value) == value
}

fn has_disallowed_control_chars(value: &str) -> bool {
    value
        .bytes()
        .any(|b| b == 0 || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) || b == 0x7f)
}

fn hex_decode(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    if !trimmed.len().is_multiple_of(2) || trimmed.is_empty() {
        return Err("expected non-empty even-length hex string".to_string());
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| "invalid hex digit".to_string())?;
        let lo = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| "invalid hex digit".to_string())?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Safe omission record for a non-disclosable artifact (digest + reason only; zero private payloads).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RedactedArtifactOmission {
    pub artifact_id: String,
    pub digest_sha256: String,
    pub omission_reason: String,
}

/// Signer-asserted observation fields carried inside the signed payload.
/// Kept strictly distinct from local Decapod associations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignerAssertedObservation {
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Signer-asserted outcome (e.g. `passed`, `failed`, `error`, `skipped`, `unknown`).
    /// A valid signed report of `failed` MUST remain `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redacted_artifacts: Vec<RedactedArtifactOmission>,
}

/// Portable signed observation envelope (offline JSON wire format).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PortableObservationEnvelope {
    pub profile_version: String,
    pub algorithm: String,
    pub signer_id: String,
    /// Hex-encoded 32-byte Ed25519 public key asserted by the envelope.
    pub public_key_hex: String,
    /// Canonical UTF-8 JSON string of `SignerAssertedObservation` over which `signature_hex` was computed.
    pub payload_json: String,
    /// Hex-encoded 64-byte Ed25519 signature over `payload_json.as_bytes()`.
    pub signature_hex: String,
}

/// Locally configured trusted signer key entry (never inferred from envelope alone).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrustedSignerKey {
    pub signer_id: String,
    pub public_key_hex: String,
    pub trusted: bool,
    #[serde(default)]
    pub independent_witness: bool,
}

/// Local repository/run context supplied by the Decapod host to compute local associations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LocalObservationContext {
    pub local_repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_run_id: Option<String>,
    /// Independent local validation state observed by Decapod (never derived from imported bytes).
    #[serde(default)]
    pub local_validation: LocalValidationStatus,
}

/// 1. Cryptographic signature verification status (independent of trust & applicability).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    Verified,
    InvalidSignature,
    CorruptBytes,
    UnsupportedAlgorithm,
    VerifierUnavailable,
}

/// 2. Configured trust status for the asserted signer key.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConfiguredTrustStatus {
    ConfiguredTrusted,
    UnknownSigner,
    UntrustedSigner,
}

/// 3. Subject applicability against the current local repository/revision/tree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubjectApplicabilityStatus {
    MatchesCurrentSubject,
    WrongRepository,
    WrongRevision,
    WrongTree,
    MissingSubjectBinding,
}

/// 4. Witness independence classification.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WitnessIndependenceStatus {
    ExternalSignedObservation,
    SelfAsserted,
    Unknown,
}

/// 5. Independent local validation status (never altered by imported observations).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LocalValidationStatus {
    #[default]
    NotEvaluated,
    ObservedLocalPass,
    ObservedLocalFail,
}

/// Local associations computed by Decapod (strictly separate from signer-asserted fields).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalObservationAssociation {
    pub local_repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_run_id: Option<String>,
    pub matched_subject_repo: bool,
    pub matched_revision: bool,
    pub matched_tree: bool,
    pub missing_bindings: Vec<String>,
}

/// Explicit zero-elevation authority guarantees for every imported observation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableObservationAuthorityLimits {
    pub grants_validation_credit: bool,
    pub grants_readiness: bool,
    pub grants_custody: bool,
    pub grants_publication_authority: bool,
    pub grants_merge_authority: bool,
    pub admits_effects: bool,
    pub turns_text_into_policy_or_commands: bool,
    pub available_for_proof: bool,
}

impl PortableObservationAuthorityLimits {
    pub fn zero_elevation() -> Self {
        Self {
            grants_validation_credit: false,
            grants_readiness: false,
            grants_custody: false,
            grants_publication_authority: false,
            grants_merge_authority: false,
            admits_effects: false,
            turns_text_into_policy_or_commands: false,
            available_for_proof: false,
        }
    }
}

/// Conflict record when two imported observations assert different outcomes for the same subject/action/scope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConflictingObservationClaim {
    pub existing_observation_sha256: String,
    pub existing_event_id: String,
    pub existing_outcome: String,
    pub incoming_outcome: String,
    pub subject_key: String,
}

/// Stored & returned observation reference with all 5 independent verification dimensions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportedPortableObservation {
    pub schema_version: String,
    pub observation_ref: String,
    pub raw_envelope_sha256: String,
    pub stored_bytes_path: String,
    pub byte_length: usize,
    pub profile_version: String,
    pub algorithm: String,
    pub signer_id: String,
    pub public_key_hex: String,
    pub idempotent_replay: bool,
    pub repeated_event_across_runs: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prior_run_ids_for_event: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicting_claims: Vec<ConflictingObservationClaim>,
    pub signature_status: SignatureStatus,
    pub configured_trust: ConfiguredTrustStatus,
    pub subject_applicability: SubjectApplicabilityStatus,
    pub witness_independence: WitnessIndependenceStatus,
    pub local_validation: LocalValidationStatus,
    pub signer_asserted: SignerAssertedObservation,
    pub local_association: LocalObservationAssociation,
    pub authority_limits: PortableObservationAuthorityLimits,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
}

/// Offline signature verifier abstraction reusing `ring::signature::ED25519` by default.
pub trait PortableObservationVerifier {
    fn verify_ed25519(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<bool, SignatureStatus>;
}

/// Default offline verifier backed by Decapod's existing `ring::signature::ED25519`.
pub struct RingEd25519Verifier;

impl PortableObservationVerifier for RingEd25519Verifier {
    fn verify_ed25519(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<bool, SignatureStatus> {
        if public_key.len() != 32 || signature.len() != 64 {
            return Err(SignatureStatus::CorruptBytes);
        }
        let key = UnparsedPublicKey::new(&ED25519, public_key);
        Ok(key.verify(message, signature).is_ok())
    }
}

/// Explicit unavailable verifier for offline/degraded-environment testing.
pub struct UnavailableObservationVerifier;

impl PortableObservationVerifier for UnavailableObservationVerifier {
    fn verify_ed25519(
        &self,
        _public_key: &[u8],
        _message: &[u8],
        _signature: &[u8],
    ) -> Result<bool, SignatureStatus> {
        Err(SignatureStatus::VerifierUnavailable)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ObservationStoreIndex {
    schema_version: String,
    entries: BTreeMap<String, ImportedPortableObservation>,
}

fn store_dir(data_root: &Path) -> PathBuf {
    data_root.join(OBSERVATIONS_REL_DIR)
}

fn load_index(dir: &Path) -> Result<ObservationStoreIndex, DecapodError> {
    let idx_path = dir.join(INDEX_FILENAME);
    if !idx_path.exists() {
        return Ok(ObservationStoreIndex {
            schema_version: "1.0.0".to_string(),
            entries: BTreeMap::new(),
        });
    }
    let raw = fs::read(&idx_path)?;
    serde_json::from_slice(&raw)
        .map_err(|e| invalid(format!("PORTABLE_OBSERVATION_INDEX_CORRUPT: {e}")))
}

fn save_index(dir: &Path, index: &ObservationStoreIndex) -> Result<(), DecapodError> {
    fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec_pretty(index)
        .map_err(|e| invalid(format!("PORTABLE_OBSERVATION_INDEX_ENCODE: {e}")))?;
    fs::write(dir.join(INDEX_FILENAME), bytes)?;
    Ok(())
}

fn validate_asserted_fields(obs: &SignerAssertedObservation) -> Result<(), DecapodError> {
    if obs.event_id.trim().is_empty()
        || obs.event_id.len() > 256
        || has_disallowed_control_chars(&obs.event_id)
        || !is_secret_free(&obs.event_id)
    {
        return Err(invalid(
            "PORTABLE_OBSERVATION_MALFORMED: event_id must be non-empty, bounded, and secret-free",
        ));
    }
    let opt_fields = [
        ("source", obs.source.as_deref()),
        ("subject_repo", obs.subject_repo.as_deref()),
        ("revision", obs.revision.as_deref()),
        ("tree", obs.tree.as_deref()),
        ("run_id", obs.run_id.as_deref()),
        ("action", obs.action.as_deref()),
        ("scope", obs.scope.as_deref()),
        ("outcome", obs.outcome.as_deref()),
        ("summary", obs.summary.as_deref()),
        ("recorded_at", obs.recorded_at.as_deref()),
    ];
    for (name, val) in opt_fields {
        if let Some(s) = val {
            if s.len() > 1024 || has_disallowed_control_chars(s) {
                return Err(invalid(format!(
                    "PORTABLE_OBSERVATION_MALFORMED: field '{name}' exceeds bounds or contains control bytes"
                )));
            }
            if !is_secret_free(s) {
                return Err(invalid(format!(
                    "PORTABLE_OBSERVATION_PRIVATE_PAYLOAD_REJECTED: field '{name}' contains secret-like material; use redacted_artifacts omission instead"
                )));
            }
        }
    }
    if obs.redacted_artifacts.len() > 64 {
        return Err(invalid(
            "PORTABLE_OBSERVATION_MALFORMED: redacted_artifacts exceeds budget (64)",
        ));
    }
    for omitted in &obs.redacted_artifacts {
        if omitted.artifact_id.trim().is_empty()
            || omitted.omission_reason.trim().is_empty()
            || !is_secret_free(&omitted.artifact_id)
            || !is_secret_free(&omitted.omission_reason)
            || omitted.digest_sha256.len() != 64
            || !omitted.digest_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid(
                "PORTABLE_OBSERVATION_MALFORMED: invalid redacted_artifacts entry",
            ));
        }
    }
    Ok(())
}

fn subject_conflict_key(obs: &SignerAssertedObservation) -> Option<String> {
    let repo = obs.subject_repo.as_deref()?.trim();
    let rev = obs.revision.as_deref()?.trim();
    let action = obs.action.as_deref()?.trim();
    let scope = obs.scope.as_deref().unwrap_or("default").trim();
    if repo.is_empty() || rev.is_empty() || action.is_empty() {
        return None;
    }
    Some(format!("{repo}@{rev}::{action}::{scope}"))
}

/// Import a portable signed observation offline under `data_root` without granting any validation credit.
///
/// Enforces size bounds and structural validation before persistence, retains original signed bytes
/// content-addressed under `data_root/interop/portable_observations/`, and preserves all 5 independent
/// verification dimensions separately.
pub fn import_portable_observation(
    data_root: &Path,
    raw_bytes: &[u8],
    trusted_signers: &[TrustedSignerKey],
    local_ctx: &LocalObservationContext,
    verifier: &dyn PortableObservationVerifier,
) -> Result<ImportedPortableObservation, DecapodError> {
    if raw_bytes.is_empty() {
        return Err(invalid(
            "PORTABLE_OBSERVATION_MALFORMED: empty observation input",
        ));
    }
    if raw_bytes.len() > MAX_PORTABLE_OBSERVATION_BYTES {
        return Err(invalid(format!(
            "PORTABLE_OBSERVATION_TOO_LARGE: observation ({} bytes) exceeds limit ({MAX_PORTABLE_OBSERVATION_BYTES} bytes)",
            raw_bytes.len()
        )));
    }

    let envelope: PortableObservationEnvelope = serde_json::from_slice(raw_bytes).map_err(|e| {
        invalid(format!(
            "PORTABLE_OBSERVATION_MALFORMED: invalid JSON envelope: {e}"
        ))
    })?;

    if !SUPPORTED_PORTABLE_OBSERVATION_VERSIONS.contains(&envelope.profile_version.as_str()) {
        return Err(invalid(format!(
            "PORTABLE_OBSERVATION_UNSUPPORTED_VERSION: '{}' is not in {:?}; unsupported input is unavailable for proof",
            envelope.profile_version, SUPPORTED_PORTABLE_OBSERVATION_VERSIONS
        )));
    }
    if envelope.signer_id.trim().is_empty()
        || envelope.signer_id.len() > 256
        || !is_secret_free(&envelope.signer_id)
    {
        return Err(invalid(
            "PORTABLE_OBSERVATION_MALFORMED: signer_id must be non-empty, bounded, and secret-free",
        ));
    }

    let asserted: SignerAssertedObservation = serde_json::from_str(&envelope.payload_json)
        .map_err(|e| {
            invalid(format!(
                "PORTABLE_OBSERVATION_MALFORMED: invalid payload_json: {e}"
            ))
        })?;
    validate_asserted_fields(&asserted)?;

    let raw_sha256 = sha256_hex(raw_bytes);
    let mut diagnostics = Vec::new();

    // 1. Signature verification (independent of trust & applicability).
    let signature_status = if envelope.algorithm != "ed25519" {
        diagnostics.push(format!(
            "Unsupported signature algorithm '{}'; only 'ed25519' is verified offline.",
            envelope.algorithm
        ));
        SignatureStatus::UnsupportedAlgorithm
    } else {
        match (
            hex_decode(&envelope.public_key_hex),
            hex_decode(&envelope.signature_hex),
        ) {
            (Ok(pk), Ok(sig)) => {
                match verifier.verify_ed25519(&pk, envelope.payload_json.as_bytes(), &sig) {
                    Ok(true) => SignatureStatus::Verified,
                    Ok(false) => {
                        diagnostics.push("Ed25519 signature verification failed.".to_string());
                        SignatureStatus::InvalidSignature
                    }
                    Err(status) => {
                        diagnostics.push(format!("Signature verifier returned {:?}.", status));
                        status
                    }
                }
            }
            _ => {
                diagnostics.push("Public key or signature hex bytes are malformed.".to_string());
                SignatureStatus::CorruptBytes
            }
        }
    };

    // 2. Configured trust status (strictly separate from signature validity).
    let matched_signer = trusted_signers.iter().find(|k| {
        k.signer_id == envelope.signer_id
            && k.public_key_hex
                .eq_ignore_ascii_case(&envelope.public_key_hex)
    });
    let configured_trust = match matched_signer {
        Some(k) if k.trusted => ConfiguredTrustStatus::ConfiguredTrusted,
        Some(_) => ConfiguredTrustStatus::UntrustedSigner,
        None => {
            diagnostics.push(format!(
                "Signer '{}' is not in locally configured trusted_signers.",
                envelope.signer_id
            ));
            ConfiguredTrustStatus::UnknownSigner
        }
    };

    // 3. Subject applicability & explicit missing bindings.
    let mut missing_bindings = Vec::new();
    for (field, present) in [
        (
            "source",
            asserted
                .source
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "subject_repo",
            asserted
                .subject_repo
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "revision",
            asserted
                .revision
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "tree",
            asserted
                .tree
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "run_id",
            asserted
                .run_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "action",
            asserted
                .action
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "scope",
            asserted
                .scope
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
        (
            "outcome",
            asserted
                .outcome
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        ),
    ] {
        if !present {
            missing_bindings.push(field.to_string());
        }
    }

    let matched_subject_repo = asserted
        .subject_repo
        .as_deref()
        .is_some_and(|r| r.trim() == local_ctx.local_repo_id.trim());
    let matched_revision = match (
        asserted.revision.as_deref().map(str::trim),
        local_ctx.local_revision.as_deref().map(str::trim),
    ) {
        (Some(a), Some(l)) if !a.is_empty() && !l.is_empty() => a == l,
        _ => false,
    };
    let matched_tree = match (
        asserted.tree.as_deref().map(str::trim),
        local_ctx.local_tree.as_deref().map(str::trim),
    ) {
        (Some(a), Some(l)) if !a.is_empty() && !l.is_empty() => a == l,
        _ => false,
    };

    let subject_applicability = if asserted.subject_repo.is_none() || asserted.revision.is_none() {
        SubjectApplicabilityStatus::MissingSubjectBinding
    } else if !matched_subject_repo {
        SubjectApplicabilityStatus::WrongRepository
    } else if local_ctx.local_revision.is_some() && !matched_revision {
        SubjectApplicabilityStatus::WrongRevision
    } else if asserted.tree.is_some() && local_ctx.local_tree.is_some() && !matched_tree {
        SubjectApplicabilityStatus::WrongTree
    } else {
        SubjectApplicabilityStatus::MatchesCurrentSubject
    };

    // 4. Witness independence.
    let witness_independence = match matched_signer {
        Some(k) if k.independent_witness => WitnessIndependenceStatus::ExternalSignedObservation,
        Some(_) => WitnessIndependenceStatus::SelfAsserted,
        None => WitnessIndependenceStatus::Unknown,
    };

    // 5. Local validation (strictly preserved from local_ctx; NEVER modified by import).
    let local_validation = local_ctx.local_validation;

    let dir = store_dir(data_root);
    let mut index = load_index(&dir)?;
    let rel_blob_path = format!("{OBSERVATIONS_REL_DIR}/{raw_sha256}.envelope.json");

    // Idempotent repeated import check.
    if let Some(existing) = index.entries.get(&raw_sha256) {
        let mut replay = existing.clone();
        replay.idempotent_replay = true;
        return Ok(replay);
    }

    // Detect repeated event across runs & conflicting claims against already-imported observations.
    let mut prior_run_ids_for_event = Vec::new();
    let mut conflicting_claims = Vec::new();
    let incoming_key = subject_conflict_key(&asserted);
    let incoming_outcome = asserted.outcome.as_deref().map(str::trim);

    for existing in index.entries.values() {
        if existing.signer_asserted.event_id == asserted.event_id
            && existing.signer_asserted.run_id != asserted.run_id
            && let Some(prior_run) = existing.signer_asserted.run_id.as_ref()
            && !prior_run_ids_for_event.contains(prior_run)
        {
            prior_run_ids_for_event.push(prior_run.clone());
        }
        if let (Some(key), Some(inc_out), Some(ex_key), Some(ex_out)) = (
            incoming_key.as_deref(),
            incoming_outcome,
            subject_conflict_key(&existing.signer_asserted).as_deref(),
            existing.signer_asserted.outcome.as_deref().map(str::trim),
        ) && key == ex_key
            && !inc_out.is_empty()
            && !ex_out.is_empty()
            && inc_out != ex_out
        {
            conflicting_claims.push(ConflictingObservationClaim {
                existing_observation_sha256: existing.raw_envelope_sha256.clone(),
                existing_event_id: existing.signer_asserted.event_id.clone(),
                existing_outcome: ex_out.to_string(),
                incoming_outcome: inc_out.to_string(),
                subject_key: key.to_string(),
            });
        }
    }
    let repeated_event_across_runs = !prior_run_ids_for_event.is_empty();
    if repeated_event_across_runs {
        diagnostics.push(format!(
            "Event '{}' was previously observed in different run(s): {:?}.",
            asserted.event_id, prior_run_ids_for_event
        ));
    }
    if !conflicting_claims.is_empty() {
        diagnostics.push(format!(
            "Conflicting outcome claim detected against {} prior imported observation(s).",
            conflicting_claims.len()
        ));
    }

    // Persist exact original signed bytes under existing `.decapod/data/` storage policy
    // (never into `.decapod/governance.json`).
    fs::create_dir_all(&dir)?;
    let blob_abs_path = dir.join(format!("{raw_sha256}.envelope.json"));
    if !blob_abs_path.exists() {
        fs::write(&blob_abs_path, raw_bytes)?;
    }

    let record = ImportedPortableObservation {
        schema_version: "decapod.portable-signed-observation-record.v1".to_string(),
        observation_ref: format!("portable_observation:sha256:{raw_sha256}"),
        raw_envelope_sha256: raw_sha256.clone(),
        stored_bytes_path: rel_blob_path,
        byte_length: raw_bytes.len(),
        profile_version: envelope.profile_version,
        algorithm: envelope.algorithm,
        signer_id: envelope.signer_id,
        public_key_hex: envelope.public_key_hex,
        idempotent_replay: false,
        repeated_event_across_runs,
        prior_run_ids_for_event,
        conflicting_claims,
        signature_status,
        configured_trust,
        subject_applicability,
        witness_independence,
        local_validation,
        signer_asserted: asserted,
        local_association: LocalObservationAssociation {
            local_repo_id: local_ctx.local_repo_id.clone(),
            local_revision: local_ctx.local_revision.clone(),
            local_tree: local_ctx.local_tree.clone(),
            local_run_id: local_ctx.local_run_id.clone(),
            matched_subject_repo,
            matched_revision,
            matched_tree,
            missing_bindings,
        },
        authority_limits: PortableObservationAuthorityLimits::zero_elevation(),
        diagnostics,
    };

    index.entries.insert(raw_sha256, record.clone());
    save_index(&dir, &index)?;
    Ok(record)
}

/// Offline export of a previously stored portable signed observation, preserving its exact original signed bytes.
pub fn export_portable_observation(
    data_root: &Path,
    raw_envelope_sha256: &str,
) -> Result<(Vec<u8>, ImportedPortableObservation), DecapodError> {
    if raw_envelope_sha256.len() != 64
        || !raw_envelope_sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid(
            "PORTABLE_OBSERVATION_INVALID_DIGEST: expected 64-hex sha256",
        ));
    }
    let dir = store_dir(data_root);
    let index = load_index(&dir)?;
    let record = index
        .entries
        .get(raw_envelope_sha256)
        .cloned()
        .ok_or_else(|| {
            invalid(format!(
                "PORTABLE_OBSERVATION_NOT_FOUND: no stored observation for sha256:{raw_envelope_sha256}"
            ))
        })?;
    let blob_path = dir.join(format!("{raw_envelope_sha256}.envelope.json"));
    let raw_bytes = fs::read(&blob_path)?;
    if sha256_hex(&raw_bytes) != raw_envelope_sha256 {
        return Err(invalid(
            "PORTABLE_OBSERVATION_STORAGE_CORRUPT: stored bytes digest mismatch",
        ));
    }
    Ok((raw_bytes, record))
}

/// Compatibility report for the optional offline portable signed observation prototype (#2606).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableObservationCompatibilityReport {
    pub profile_id: String,
    pub profile_version: String,
    pub supported_versions: Vec<String>,
    pub atrib_conformance_reference_commit: String,
    pub fixture_licensing: String,
    pub verifier_backend: String,
    pub requires_network: bool,
    pub requires_new_signing_infrastructure: bool,
    pub max_observation_bytes: usize,
    pub storage_policy: String,
    pub redaction_and_omission_policy: String,
    pub authority_limits: PortableObservationAuthorityLimits,
}

pub fn compatibility_report() -> PortableObservationCompatibilityReport {
    PortableObservationCompatibilityReport {
        profile_id: PORTABLE_OBSERVATION_PROFILE_ID.to_string(),
        profile_version: PORTABLE_OBSERVATION_PROFILE_VERSION.to_string(),
        supported_versions: SUPPORTED_PORTABLE_OBSERVATION_VERSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        atrib_conformance_reference_commit: ATRIB_CONFORMANCE_REFERENCE_COMMIT.to_string(),
        fixture_licensing: SYNTHETIC_FIXTURE_LICENSE.to_string(),
        verifier_backend: "ring::signature::ED25519 (existing offline verifier)".to_string(),
        requires_network: false,
        requires_new_signing_infrastructure: false,
        max_observation_bytes: MAX_PORTABLE_OBSERVATION_BYTES,
        storage_policy: "Retains exact original signed bytes content-addressed under .decapod/data/interop/portable_observations/<sha256>.envelope.json; never writes raw or private payloads into .decapod/governance.json.".to_string(),
        redaction_and_omission_policy: "Rejects secret-bearing fields before persistence; non-disclosable artifacts are represented only via redacted_artifacts (artifact_id, digest_sha256, omission_reason) with zero private payload retention in governance.json.".to_string(),
        authority_limits: PortableObservationAuthorityLimits::zero_elevation(),
    }
}
