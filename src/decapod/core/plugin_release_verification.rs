//! Offline Plugin Release Provenance Verification (`#1093`).
//!
//! Provides a strictly offline, fail-closed verifier for plugin release bundles
//! reusing the same `ring` Ed25519 / ECDSA P-256 verification pattern as
//! [`crate::core::admission_receipt`].
//!
//! Guarantees:
//! - Verifies a pinned platform trust root (`active` lifecycle, non-stale epoch,
//!   SHA-256 public key fingerprint match).
//! - Rejects test/development/ephemeral keys in production mode (`production_mode = true`).
//! - Verifies the full provenance tuple: workflow revision, source commit, builder identity,
//!   dependencies digest, target triple, artifact digest, manifest digest, declared capabilities,
//!   inventory reference, and conformance result/digest.
//! - Rejects mutated artifacts/manifests, stale/expired or future-dated attestations,
//!   and cancelled/withdrawn/failed builds.
//! - Transactional staging (`verify_and_stage_plugin_install`) preserves any prior accepted
//!   installation completely intact when verification fails.

#![forbid(unsafe_code)]

use crate::core::admission_receipt::{
    ECDSA_P256_SPKI_DER_PREFIX, ED25519_SPKI_DER_PREFIX, is_valid_sha256_prefixed, sha256_prefixed,
};
use crate::core::crypto_agility::{decode_hex, encode_hex_lower};
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED, ED25519, UnparsedPublicKey,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const PLUGIN_RELEASE_PROVENANCE_SCHEMA: &str = "decapod.plugin-release-provenance.v1";
pub const PLUGIN_RELEASE_ENVELOPE_SCHEMA: &str = "decapod.plugin-release-envelope.v1";
pub const PLUGIN_RELEASE_DOMAIN_SEPARATOR: &str = "decapod.plugin-release-provenance.v1\n";

/// Build lifecycle outcome recorded in the signed provenance attestation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginBuildStatus {
    Succeeded,
    Cancelled,
    Withdrawn,
    Failed,
}

impl PluginBuildStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Cancelled => "cancelled",
            Self::Withdrawn => "withdrawn",
            Self::Failed => "failed",
        }
    }
}

/// Pinned platform signing trust root for offline plugin release verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginPlatformTrustRoot {
    pub key_id: String,
    pub key_epoch: u64,
    pub min_accepted_epoch: u64,
    pub lifecycle_state: String,
    pub sig_alg: String,
    pub public_key_encoding: String,
    pub public_key_b64: String,
    pub public_key_fingerprint: String,
    #[serde(default)]
    pub is_test_key: bool,
    #[serde(default)]
    pub allowed_builder_identities: Vec<String>,
}

/// Full signed plugin release provenance tuple (`decapod.plugin-release-provenance.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginReleaseProvenancePayload {
    pub schema: String,
    pub plugin_id: String,
    pub plugin_version: String,
    pub workflow_rev: String,
    pub source_commit: String,
    pub builder_identity: String,
    pub dependencies_digest: String,
    pub target_triple: String,
    pub artifact_digest: String,
    pub manifest_digest: String,
    pub capabilities: Vec<String>,
    pub inventory_ref: String,
    pub conformance_digest: String,
    pub conformance_passed: bool,
    pub build_status: PluginBuildStatus,
    pub key_id: String,
    pub key_epoch: u64,
    pub sig_alg: String,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
}

impl PluginReleaseProvenancePayload {
    /// Produce deterministic compact JSON bytes with lexicographically sorted ASCII keys.
    pub fn canonical_payload_bytes(&self) -> Result<Vec<u8>, PluginReleaseVerificationError> {
        let mut map = BTreeMap::<&'static str, serde_json::Value>::new();
        map.insert(
            "artifact_digest",
            serde_json::Value::String(self.artifact_digest.clone()),
        );
        map.insert(
            "build_status",
            serde_json::Value::String(self.build_status.as_str().to_string()),
        );
        map.insert(
            "builder_identity",
            serde_json::Value::String(self.builder_identity.clone()),
        );
        map.insert(
            "capabilities",
            serde_json::Value::Array(
                self.capabilities
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            ),
        );
        map.insert(
            "conformance_digest",
            serde_json::Value::String(self.conformance_digest.clone()),
        );
        map.insert(
            "conformance_passed",
            serde_json::Value::Bool(self.conformance_passed),
        );
        map.insert(
            "dependencies_digest",
            serde_json::Value::String(self.dependencies_digest.clone()),
        );
        map.insert(
            "expires_at_epoch",
            serde_json::Value::from(self.expires_at_epoch),
        );
        map.insert(
            "inventory_ref",
            serde_json::Value::String(self.inventory_ref.clone()),
        );
        map.insert(
            "issued_at_epoch",
            serde_json::Value::from(self.issued_at_epoch),
        );
        map.insert("key_epoch", serde_json::Value::from(self.key_epoch));
        map.insert("key_id", serde_json::Value::String(self.key_id.clone()));
        map.insert(
            "manifest_digest",
            serde_json::Value::String(self.manifest_digest.clone()),
        );
        map.insert(
            "plugin_id",
            serde_json::Value::String(self.plugin_id.clone()),
        );
        map.insert(
            "plugin_version",
            serde_json::Value::String(self.plugin_version.clone()),
        );
        map.insert("schema", serde_json::Value::String(self.schema.clone()));
        map.insert("sig_alg", serde_json::Value::String(self.sig_alg.clone()));
        map.insert(
            "source_commit",
            serde_json::Value::String(self.source_commit.clone()),
        );
        map.insert(
            "target_triple",
            serde_json::Value::String(self.target_triple.clone()),
        );
        map.insert(
            "workflow_rev",
            serde_json::Value::String(self.workflow_rev.clone()),
        );
        serde_json::to_vec(&map).map_err(|err| {
            PluginReleaseVerificationError::new(
                "PLUGIN_PROVENANCE_CANONICALIZATION_FAILED",
                format!("failed to serialize canonical plugin provenance payload: {err}"),
            )
        })
    }

    pub fn payload_sha256(&self) -> Result<String, PluginReleaseVerificationError> {
        Ok(sha256_prefixed(&self.canonical_payload_bytes()?))
    }

    pub fn signing_input(&self) -> Result<Vec<u8>, PluginReleaseVerificationError> {
        let canonical = self.canonical_payload_bytes()?;
        Ok(build_plugin_signing_input(&canonical))
    }
}

/// Signed envelope wrapping [`PluginReleaseProvenancePayload`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginReleaseEnvelope {
    pub schema: String,
    pub payload: PluginReleaseProvenancePayload,
    pub payload_sha256: String,
    pub sig_alg: String,
    pub key_id: String,
    pub key_epoch: u64,
    pub public_key_fingerprint: String,
    pub signature_hex: String,
}

/// Expected local verification inputs for a candidate plugin release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginReleaseVerificationRequest {
    pub expected_plugin_id: String,
    pub expected_target_triple: String,
    pub expected_artifact_bytes_digest: String,
    pub expected_manifest_bytes_digest: String,
    #[serde(default)]
    pub allowed_capabilities: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_inventory_ref: Option<String>,
    pub production_mode: bool,
    pub now_epoch: u64,
    pub max_clock_skew_secs: u64,
}

/// Verified provenance summary emitted on successful offline verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPluginRelease {
    pub plugin_id: String,
    pub plugin_version: String,
    pub workflow_rev: String,
    pub source_commit: String,
    pub builder_identity: String,
    pub dependencies_digest: String,
    pub target_triple: String,
    pub artifact_digest: String,
    pub manifest_digest: String,
    pub capabilities: Vec<String>,
    pub inventory_ref: String,
    pub conformance_digest: String,
    pub key_id: String,
    pub key_epoch: u64,
    pub sig_alg: String,
    pub payload_sha256: String,
}

/// Metadata tracking an accepted installed plugin release on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPluginRecord {
    pub plugin_id: String,
    pub plugin_version: String,
    pub artifact_digest: String,
    pub manifest_digest: String,
    pub source_commit: String,
    pub installed_path: PathBuf,
}

/// Typed fail-closed error returned by offline plugin release verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct PluginReleaseVerificationError {
    pub code: String,
    pub detail: String,
}

impl PluginReleaseVerificationError {
    pub fn new(code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            detail: detail.into(),
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }
}

pub fn build_plugin_signing_input(canonical_payload_bytes: &[u8]) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(PLUGIN_RELEASE_DOMAIN_SEPARATOR.len() + canonical_payload_bytes.len());
    out.extend_from_slice(PLUGIN_RELEASE_DOMAIN_SEPARATOR.as_bytes());
    out.extend_from_slice(canonical_payload_bytes);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginSigAlg {
    Ed25519,
    EcdsaP256Sha256,
}

fn parse_plugin_sig_alg(sig_alg: &str) -> Result<PluginSigAlg, PluginReleaseVerificationError> {
    match sig_alg {
        "ed25519" => Ok(PluginSigAlg::Ed25519),
        "ecdsa_p256_sha256" => Ok(PluginSigAlg::EcdsaP256Sha256),
        other => Err(PluginReleaseVerificationError::new(
            "PLUGIN_UNSUPPORTED_SIGNATURE_ALGORITHM",
            format!("unsupported plugin release signature algorithm `{other}`"),
        )),
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn matches_sha256_digest(observed: &str, expected_digest: &[u8; 32]) -> bool {
    let expected_hex = encode_hex_lower(expected_digest);
    let Some(stripped) = observed.strip_prefix("sha256:") else {
        return false;
    };
    stripped.len() == 64
        && stripped
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && ct_eq(stripped.as_bytes(), expected_hex.as_bytes())
}

fn looks_like_test_key_id(key_id: &str) -> bool {
    let lower = key_id.to_ascii_lowercase();
    lower.split(['-', '_', '.', ':', '/']).any(|seg| {
        matches!(
            seg,
            "test" | "testing" | "dev" | "local" | "ephemeral" | "fixture" | "dummy"
        )
    })
}

fn base64_std_decode(input: &str) -> Result<Vec<u8>, PluginReleaseVerificationError> {
    let bytes = input.trim().as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
            "invalid base64 public key length",
        ));
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let is_last = (idx + 1) * 4 == bytes.len();
        let a = val(chunk[0]).ok_or_else(|| {
            PluginReleaseVerificationError::new(
                "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                "invalid base64 character",
            )
        })?;
        let b = val(chunk[1]).ok_or_else(|| {
            PluginReleaseVerificationError::new(
                "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                "invalid base64 character",
            )
        })?;
        match (chunk[2], chunk[3]) {
            (b'=', b'=') => {
                if !is_last || (b & 0x0f) != 0 {
                    return Err(PluginReleaseVerificationError::new(
                        "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                        "non-canonical base64 padding",
                    ));
                }
                out.push((a << 2) | (b >> 4));
            }
            (c2, b'=') => {
                let c = val(c2).ok_or_else(|| {
                    PluginReleaseVerificationError::new(
                        "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                        "invalid base64 character",
                    )
                })?;
                if !is_last || (c & 0x03) != 0 {
                    return Err(PluginReleaseVerificationError::new(
                        "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                        "non-canonical base64 padding",
                    ));
                }
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            }
            (c2, c3) => {
                let c = val(c2).ok_or_else(|| {
                    PluginReleaseVerificationError::new(
                        "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                        "invalid base64 character",
                    )
                })?;
                let d = val(c3).ok_or_else(|| {
                    PluginReleaseVerificationError::new(
                        "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                        "invalid base64 character",
                    )
                })?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn extract_key_bytes<'a>(
    alg: PluginSigAlg,
    encoding: &str,
    decoded_bytes: &'a [u8],
) -> Result<&'a [u8], PluginReleaseVerificationError> {
    match (alg, encoding) {
        (PluginSigAlg::Ed25519, "raw_base64") => {
            if decoded_bytes.len() != 32 {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                    format!(
                        "Ed25519 raw_base64 public key must be 32 bytes, got {}",
                        decoded_bytes.len()
                    ),
                ));
            }
            Ok(decoded_bytes)
        }
        (PluginSigAlg::Ed25519, "spki_der_base64") => {
            if decoded_bytes.len() != ED25519_SPKI_DER_PREFIX.len() + 32
                || !decoded_bytes.starts_with(&ED25519_SPKI_DER_PREFIX)
            {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                    "Ed25519 spki_der_base64 public key must be 44-byte RFC 8410 SPKI DER",
                ));
            }
            Ok(&decoded_bytes[ED25519_SPKI_DER_PREFIX.len()..])
        }
        (PluginSigAlg::EcdsaP256Sha256, "raw_base64") => {
            if decoded_bytes.len() != 65 || decoded_bytes[0] != 0x04 {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 raw_base64 public key must be 65-byte uncompressed SEC1 point",
                ));
            }
            Ok(decoded_bytes)
        }
        (PluginSigAlg::EcdsaP256Sha256, "spki_der_base64") => {
            if decoded_bytes.len() != ECDSA_P256_SPKI_DER_PREFIX.len() + 65
                || !decoded_bytes.starts_with(&ECDSA_P256_SPKI_DER_PREFIX)
            {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 spki_der_base64 public key must be 91-byte RFC 5480 SPKI DER",
                ));
            }
            let raw = &decoded_bytes[ECDSA_P256_SPKI_DER_PREFIX.len()..];
            if raw[0] != 0x04 {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 SPKI DER public key must contain uncompressed SEC1 point",
                ));
            }
            Ok(raw)
        }
        (_, other) => Err(PluginReleaseVerificationError::new(
            "PLUGIN_PUBLIC_KEY_ENCODING_INVALID",
            format!(
                "unsupported public_key_encoding `{other}`; expected `raw_base64` or `spki_der_base64`"
            ),
        )),
    }
}

/// Strictly offline, fail-closed verification of a signed plugin release provenance bundle.
pub fn verify_plugin_release_provenance(
    envelope: &PluginReleaseEnvelope,
    trust_root: &PluginPlatformTrustRoot,
    request: &PluginReleaseVerificationRequest,
) -> Result<VerifiedPluginRelease, PluginReleaseVerificationError> {
    // 1. Schema validation.
    if envelope.schema != PLUGIN_RELEASE_ENVELOPE_SCHEMA {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_INVALID_ENVELOPE_SCHEMA",
            format!(
                "expected envelope schema `{PLUGIN_RELEASE_ENVELOPE_SCHEMA}`, got `{}`",
                envelope.schema
            ),
        ));
    }
    let payload = &envelope.payload;
    if payload.schema != PLUGIN_RELEASE_PROVENANCE_SCHEMA {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_INVALID_PAYLOAD_SCHEMA",
            format!(
                "expected payload schema `{PLUGIN_RELEASE_PROVENANCE_SCHEMA}`, got `{}`",
                payload.schema
            ),
        ));
    }

    // 2. Reject test/ephemeral keys in production mode.
    if request.production_mode
        && (trust_root.is_test_key || looks_like_test_key_id(&trust_root.key_id))
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_TEST_KEY_REJECTED_IN_PRODUCTION",
            format!(
                "test/development trust root key `{}` is rejected in production mode",
                trust_root.key_id
            ),
        ));
    }

    // 3. Trust root lifecycle enforcement.
    match trust_root.lifecycle_state.as_str() {
        "active" => {}
        "revoked" => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_TRUST_ROOT_REVOKED",
                format!(
                    "pinned platform trust root `{}` is revoked",
                    trust_root.key_id
                ),
            ));
        }
        "superseded" => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_TRUST_ROOT_SUPERSEDED",
                format!(
                    "pinned platform trust root `{}` is superseded",
                    trust_root.key_id
                ),
            ));
        }
        "suspended" => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_TRUST_ROOT_SUSPENDED",
                format!(
                    "pinned platform trust root `{}` is suspended",
                    trust_root.key_id
                ),
            ));
        }
        other => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_TRUST_ROOT_INACTIVE",
                format!("pinned platform trust root lifecycle_state `{other}` is not active"),
            ));
        }
    }

    // 4. Key identity, epoch, and algorithm consistency.
    if trust_root.key_id.trim().is_empty()
        || payload.key_id != trust_root.key_id
        || envelope.key_id != payload.key_id
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_KEY_ID_MISMATCH",
            format!(
                "key_id mismatch across trust_root=`{}`, payload=`{}`, envelope=`{}`",
                trust_root.key_id, payload.key_id, envelope.key_id
            ),
        ));
    }
    if envelope.key_epoch != payload.key_epoch
        || payload.key_epoch != trust_root.key_epoch
        || payload.key_epoch < trust_root.min_accepted_epoch
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_STALE_KEY_EPOCH",
            format!(
                "provenance key_epoch ({}) does not satisfy trust_root key_epoch ({}) / min_accepted_epoch ({})",
                payload.key_epoch, trust_root.key_epoch, trust_root.min_accepted_epoch
            ),
        ));
    }
    if envelope.sig_alg != payload.sig_alg || payload.sig_alg != trust_root.sig_alg {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_SIG_ALG_MISMATCH",
            format!(
                "sig_alg mismatch across trust_root=`{}`, payload=`{}`, envelope=`{}`",
                trust_root.sig_alg, payload.sig_alg, envelope.sig_alg
            ),
        ));
    }
    let sig_alg = parse_plugin_sig_alg(&trust_root.sig_alg)?;

    // 5. Decode pinned public key and verify SHA-256 fingerprint against trust root & envelope.
    let pk_bytes = base64_std_decode(&trust_root.public_key_b64)?;
    let computed_pk_hash: [u8; 32] = Sha256::digest(&pk_bytes).into();
    if !matches_sha256_digest(&trust_root.public_key_fingerprint, &computed_pk_hash)
        || !matches_sha256_digest(&envelope.public_key_fingerprint, &computed_pk_hash)
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PUBLIC_KEY_FINGERPRINT_MISMATCH",
            "computed sha256(public_key_bytes) does not match pinned trust root / envelope fingerprint",
        ));
    }
    let raw_pk = extract_key_bytes(sig_alg, &trust_root.public_key_encoding, &pk_bytes)?;

    // 6. Verify canonical payload digest & cryptographic signature.
    let canonical_bytes = payload.canonical_payload_bytes()?;
    let computed_payload_hash: [u8; 32] = Sha256::digest(&canonical_bytes).into();
    if !matches_sha256_digest(&envelope.payload_sha256, &computed_payload_hash) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PAYLOAD_DIGEST_MISMATCH",
            "recomputed canonical provenance payload SHA-256 does not match envelope.payload_sha256",
        ));
    }

    let signing_input = build_plugin_signing_input(&canonical_bytes);
    let sig_bytes = decode_hex(&envelope.signature_hex).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_SIGNATURE_INVALID",
            format!("invalid hex signature: {err}"),
        )
    })?;
    match sig_alg {
        PluginSigAlg::Ed25519 => {
            if sig_bytes.len() != 64 {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_SIGNATURE_INVALID",
                    format!(
                        "Ed25519 signature must be 64 bytes, got {}",
                        sig_bytes.len()
                    ),
                ));
            }
            UnparsedPublicKey::new(&ED25519, raw_pk)
                .verify(&signing_input, &sig_bytes)
                .map_err(|_| {
                    PluginReleaseVerificationError::new(
                        "PLUGIN_SIGNATURE_INVALID",
                        "Ed25519 cryptographic signature verification failed",
                    )
                })?;
        }
        PluginSigAlg::EcdsaP256Sha256 => {
            let asn1_ok = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, raw_pk)
                .verify(&signing_input, &sig_bytes)
                .is_ok();
            let fixed_ok = !asn1_ok
                && sig_bytes.len() == 64
                && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, raw_pk)
                    .verify(&signing_input, &sig_bytes)
                    .is_ok();
            if !asn1_ok && !fixed_ok {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_SIGNATURE_INVALID",
                    "ECDSA P-256 SHA-256 cryptographic signature verification failed",
                ));
            }
        }
    }

    // 7. Reject cancelled, withdrawn, or failed builds.
    match payload.build_status {
        PluginBuildStatus::Succeeded => {}
        PluginBuildStatus::Cancelled => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_BUILD_CANCELLED",
                format!(
                    "plugin release `{}`@{} build was cancelled",
                    payload.plugin_id, payload.plugin_version
                ),
            ));
        }
        PluginBuildStatus::Withdrawn => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_BUILD_WITHDRAWN",
                format!(
                    "plugin release `{}`@{} has been withdrawn",
                    payload.plugin_id, payload.plugin_version
                ),
            ));
        }
        PluginBuildStatus::Failed => {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_BUILD_FAILED",
                format!(
                    "plugin release `{}`@{} build failed",
                    payload.plugin_id, payload.plugin_version
                ),
            ));
        }
    }

    // 8. Validity window / staleness check.
    if payload.issued_at_epoch > payload.expires_at_epoch {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PROVENANCE_STALE",
            "provenance issued_at_epoch exceeds expires_at_epoch",
        ));
    }
    if request.now_epoch > payload.expires_at_epoch {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PROVENANCE_STALE",
            format!(
                "provenance attestation expired at {} (now={})",
                payload.expires_at_epoch, request.now_epoch
            ),
        ));
    }
    if payload.issued_at_epoch
        > request
            .now_epoch
            .saturating_add(request.max_clock_skew_secs)
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_PROVENANCE_NOT_YET_VALID",
            format!(
                "provenance issued_at_epoch {} exceeds now {} + skew {}",
                payload.issued_at_epoch, request.now_epoch, request.max_clock_skew_secs
            ),
        ));
    }

    // 9. Full provenance tuple validation.
    for (field, val) in [
        ("plugin_id", payload.plugin_id.as_str()),
        ("plugin_version", payload.plugin_version.as_str()),
        ("workflow_rev", payload.workflow_rev.as_str()),
        ("source_commit", payload.source_commit.as_str()),
        ("builder_identity", payload.builder_identity.as_str()),
        ("target_triple", payload.target_triple.as_str()),
        ("inventory_ref", payload.inventory_ref.as_str()),
    ] {
        if val.trim().is_empty() {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_PROVENANCE_INCOMPLETE",
                format!("provenance field `{field}` must not be empty"),
            ));
        }
    }
    for (field, digest) in [
        ("dependencies_digest", payload.dependencies_digest.as_str()),
        ("artifact_digest", payload.artifact_digest.as_str()),
        ("manifest_digest", payload.manifest_digest.as_str()),
        ("conformance_digest", payload.conformance_digest.as_str()),
    ] {
        if !is_valid_sha256_prefixed(digest) {
            return Err(PluginReleaseVerificationError::new(
                "PLUGIN_PROVENANCE_DIGEST_INVALID",
                format!("provenance field `{field}` must be `sha256:<64-lower-hex>`"),
            ));
        }
    }
    if !payload.conformance_passed {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_CONFORMANCE_FAILED",
            format!(
                "plugin `{}`@{} did not pass conformance suite",
                payload.plugin_id, payload.plugin_version
            ),
        ));
    }
    if !trust_root.allowed_builder_identities.is_empty()
        && !trust_root
            .allowed_builder_identities
            .iter()
            .any(|allowed| allowed == &payload.builder_identity)
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_BUILDER_IDENTITY_UNTRUSTED",
            format!(
                "builder identity `{}` is not in trust root allowlist",
                payload.builder_identity
            ),
        ));
    }
    if payload.plugin_id != request.expected_plugin_id {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_ID_MISMATCH",
            format!(
                "expected plugin_id `{}`, got `{}`",
                request.expected_plugin_id, payload.plugin_id
            ),
        ));
    }
    if payload.target_triple != request.expected_target_triple {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_TARGET_MISMATCH",
            format!(
                "expected target_triple `{}`, got `{}`",
                request.expected_target_triple, payload.target_triple
            ),
        ));
    }
    if !ct_eq(
        payload.artifact_digest.as_bytes(),
        request.expected_artifact_bytes_digest.as_bytes(),
    ) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_ARTIFACT_DIGEST_MISMATCH",
            "candidate plugin artifact bytes digest does not match signed provenance artifact_digest",
        ));
    }
    if !ct_eq(
        payload.manifest_digest.as_bytes(),
        request.expected_manifest_bytes_digest.as_bytes(),
    ) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_MANIFEST_DIGEST_MISMATCH",
            "candidate plugin manifest bytes digest does not match signed provenance manifest_digest",
        ));
    }
    if let Some(ref exp_inv) = request.expected_inventory_ref
        && payload.inventory_ref != *exp_inv
    {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_INVENTORY_REF_MISMATCH",
            format!(
                "expected inventory_ref `{exp_inv}`, got `{}`",
                payload.inventory_ref
            ),
        ));
    }
    if !request.allowed_capabilities.is_empty() {
        for cap in &payload.capabilities {
            if !request.allowed_capabilities.contains(cap) {
                return Err(PluginReleaseVerificationError::new(
                    "PLUGIN_CAPABILITY_NOT_ADMITTED",
                    format!("plugin requests unadmitted capability `{cap}`"),
                ));
            }
        }
    }

    Ok(VerifiedPluginRelease {
        plugin_id: payload.plugin_id.clone(),
        plugin_version: payload.plugin_version.clone(),
        workflow_rev: payload.workflow_rev.clone(),
        source_commit: payload.source_commit.clone(),
        builder_identity: payload.builder_identity.clone(),
        dependencies_digest: payload.dependencies_digest.clone(),
        target_triple: payload.target_triple.clone(),
        artifact_digest: payload.artifact_digest.clone(),
        manifest_digest: payload.manifest_digest.clone(),
        capabilities: payload.capabilities.clone(),
        inventory_ref: payload.inventory_ref.clone(),
        conformance_digest: payload.conformance_digest.clone(),
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        sig_alg: payload.sig_alg.clone(),
        payload_sha256: envelope.payload_sha256.clone(),
    })
}

/// Verify a candidate plugin release against actual artifact/manifest bytes and stage it
/// into `install_root` ONLY when verification succeeds.
///
/// If verification fails for any reason (mutated bytes, stale attestation, cancelled/withdrawn
/// build, test key in production mode, untrusted builder, etc.), `install_root` and any
/// `prior_accepted` installation remain completely untouched.
pub fn verify_and_stage_plugin_install(
    envelope: &PluginReleaseEnvelope,
    trust_root: &PluginPlatformTrustRoot,
    request: &PluginReleaseVerificationRequest,
    artifact_bytes: &[u8],
    manifest_bytes: &[u8],
    install_root: &Path,
    prior_accepted: Option<&InstalledPluginRecord>,
) -> Result<InstalledPluginRecord, PluginReleaseVerificationError> {
    let actual_artifact_digest = sha256_prefixed(artifact_bytes);
    if !ct_eq(
        actual_artifact_digest.as_bytes(),
        request.expected_artifact_bytes_digest.as_bytes(),
    ) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_ARTIFACT_DIGEST_MISMATCH",
            "actual artifact bytes SHA-256 does not match expected_artifact_bytes_digest",
        ));
    }
    let actual_manifest_digest = sha256_prefixed(manifest_bytes);
    if !ct_eq(
        actual_manifest_digest.as_bytes(),
        request.expected_manifest_bytes_digest.as_bytes(),
    ) {
        return Err(PluginReleaseVerificationError::new(
            "PLUGIN_MANIFEST_DIGEST_MISMATCH",
            "actual manifest bytes SHA-256 does not match expected_manifest_bytes_digest",
        ));
    }

    // Fail closed BEFORE touching the filesystem — prior_accepted stays 100% intact.
    let verified = verify_plugin_release_provenance(envelope, trust_root, request)?;

    // Stage into a content-addressed directory under `install_root/<plugin_id>/<digest_hex>/`.
    let digest_hex = verified
        .artifact_digest
        .strip_prefix("sha256:")
        .unwrap_or(&verified.artifact_digest);
    let safe_plugin = sanitize_path_component(&verified.plugin_id);
    let target_dir = install_root.join(&safe_plugin).join(digest_hex);
    fs::create_dir_all(&target_dir).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_INSTALL_IO_ERROR",
            format!("failed to create plugin install directory: {err}"),
        )
    })?;
    fs::write(target_dir.join("plugin.bin"), artifact_bytes).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_INSTALL_IO_ERROR",
            format!("failed to write plugin artifact: {err}"),
        )
    })?;
    fs::write(target_dir.join("manifest.json"), manifest_bytes).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_INSTALL_IO_ERROR",
            format!("failed to write plugin manifest: {err}"),
        )
    })?;
    let receipt_bytes = serde_json::to_vec_pretty(&verified).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_INSTALL_IO_ERROR",
            format!("failed to serialize verified release receipt: {err}"),
        )
    })?;
    fs::write(target_dir.join("verified_provenance.json"), receipt_bytes).map_err(|err| {
        PluginReleaseVerificationError::new(
            "PLUGIN_INSTALL_IO_ERROR",
            format!("failed to write verified provenance receipt: {err}"),
        )
    })?;

    // Explicitly preserve prior accepted path untouched (never delete prior version on install).
    let _ = prior_accepted;

    Ok(InstalledPluginRecord {
        plugin_id: verified.plugin_id,
        plugin_version: verified.plugin_version,
        artifact_digest: verified.artifact_digest,
        manifest_digest: verified.manifest_digest,
        source_commit: verified.source_commit,
        installed_path: target_dir,
    })
}

fn sanitize_path_component(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
