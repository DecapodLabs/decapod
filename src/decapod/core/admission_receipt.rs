//! Detached Cryptographic Admission Receipt & Offline Public Verification Contract
//! (`decapod.admission-receipt.v1`, `decapod.admission-receipt-envelope.v1`).
//!
//! Provides a strictly generic, offline, fail-closed verifier binding a candidate
//! Git commit/tree, accepted base commit/tree, target ref, project/tenant scope,
//! policy digest, specs manifest digest, release entrypoint fingerprints digest,
//! governance checkpoints digest, and evidence digests to a pinned public trust
//! root without modifying repository commits or requiring network access during
//! consumer verification.
//!
//! Supported signature algorithms (reusing `ring` 0.17 and `crypto_agility`):
//! - `"ed25519"` (raw 32-byte or RFC 8410 SPKI DER public keys)
//! - `"ecdsa_p256_sha256"` (uncompressed 65-byte SEC1 or RFC 5480 SPKI DER public keys;
//!   ASN.1 DER signature with 64-byte fixed-width fallback)
//! - `"ed25519+ml-dsa-65"` (hybrid classical Ed25519 + pluggable `PqSignatureBackend`)
//! - `"ecdsa_p256_sha256+ml-dsa-65"` (hybrid classical ECDSA P-256 + pluggable `PqSignatureBackend`)

use crate::core::crypto_agility::{
    CryptoAgilityDescriptor, HashAlgorithm, KemAlgorithm, PqSignatureBackend, SignatureAlgorithm,
    decode_hex, encode_hex_lower,
};
use crate::core::entrypoint_integrity::{ENTRYPOINT_FILES, expected_fingerprint};
use crate::core::error::DecapodError;
use crate::core::fs_permissions::ensure_private_dir;
use crate::core::project_specs::resolve_specs_manifest_path;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED, ED25519, UnparsedPublicKey,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub const ADMISSION_RECEIPT_SCHEMA: &str = "decapod.admission-receipt.v1";
pub const ADMISSION_RECEIPT_ENVELOPE_SCHEMA: &str = "decapod.admission-receipt-envelope.v1";
pub const ADMISSION_RECEIPT_DOMAIN_SEPARATOR: &str = "decapod.admission-receipt.v1\n";
pub const ADMISSION_RECEIPT_PATH_ENV: &str = "DECAPOD_ADMISSION_RECEIPT_PATH";
pub const DEFAULT_ADMISSION_CLOCK_SKEW_SECS: u64 = 300;

const MAX_RECEIPT_FILE_BYTES: u64 = 1024 * 1024;
const RELEASE_FINGERPRINTS_DOMAIN: &[u8] = b"decapod.release-fingerprints.v1\n";

/// RFC 8410 SubjectPublicKeyInfo DER header for 32-byte Ed25519 public keys.
pub const ED25519_SPKI_DER_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// RFC 5480 SubjectPublicKeyInfo DER header for 65-byte uncompressed P-256 public keys.
pub const ECDSA_P256_SPKI_DER_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// Canonical admission receipt payload (`decapod.admission-receipt.v1`).
///
/// Field ordering and deterministic serialization via [`canonical_payload_bytes`]
/// use strict lexicographical ASCII key sorting and compact JSON encoding so
/// digests and signatures are identical across Rust, Go, and JavaScript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionReceiptPayload {
    pub accepted_base_commit: String,
    pub accepted_base_tree: String,
    pub assurance_class: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub checkpoints_digest: String,
    pub evidence_digests: Vec<String>,
    pub expires_at_epoch: u64,
    pub fencing_generation: u64,
    pub intent_digest: String,
    pub issued_at_epoch: u64,
    pub key_epoch: u64,
    pub key_id: String,
    pub manifest_digest: String,
    pub operation_id: String,
    pub policy_digest: String,
    pub project_id: String,
    pub release_fingerprints_digest: String,
    pub remote_identity_digest: String,
    pub request_nonce: String,
    pub schema: String,
    pub scope_id: String,
    pub sig_alg: String,
    pub target_ref: String,
    pub task_id: String,
    pub task_revision: u64,
    pub tenant_id: String,
    pub validator_identity: String,
    pub verdict: String,
}

impl AdmissionReceiptPayload {
    /// Produce deterministic, compact JSON bytes with lexicographically sorted keys.
    pub fn canonical_payload_bytes(&self) -> Result<Vec<u8>, AdmissionVerificationError> {
        let mut map = BTreeMap::<&'static str, serde_json::Value>::new();
        map.insert(
            "accepted_base_commit",
            serde_json::Value::String(self.accepted_base_commit.clone()),
        );
        map.insert(
            "accepted_base_tree",
            serde_json::Value::String(self.accepted_base_tree.clone()),
        );
        map.insert(
            "assurance_class",
            serde_json::Value::String(self.assurance_class.clone()),
        );
        map.insert(
            "candidate_commit",
            serde_json::Value::String(self.candidate_commit.clone()),
        );
        map.insert(
            "candidate_tree",
            serde_json::Value::String(self.candidate_tree.clone()),
        );
        map.insert(
            "checkpoints_digest",
            serde_json::Value::String(self.checkpoints_digest.clone()),
        );
        map.insert(
            "evidence_digests",
            serde_json::Value::Array(
                self.evidence_digests
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            ),
        );
        map.insert(
            "expires_at_epoch",
            serde_json::Value::from(self.expires_at_epoch),
        );
        map.insert(
            "fencing_generation",
            serde_json::Value::from(self.fencing_generation),
        );
        map.insert(
            "intent_digest",
            serde_json::Value::String(self.intent_digest.clone()),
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
            "operation_id",
            serde_json::Value::String(self.operation_id.clone()),
        );
        map.insert(
            "policy_digest",
            serde_json::Value::String(self.policy_digest.clone()),
        );
        map.insert(
            "project_id",
            serde_json::Value::String(self.project_id.clone()),
        );
        map.insert(
            "release_fingerprints_digest",
            serde_json::Value::String(self.release_fingerprints_digest.clone()),
        );
        map.insert(
            "remote_identity_digest",
            serde_json::Value::String(self.remote_identity_digest.clone()),
        );
        map.insert(
            "request_nonce",
            serde_json::Value::String(self.request_nonce.clone()),
        );
        map.insert("schema", serde_json::Value::String(self.schema.clone()));
        map.insert("scope_id", serde_json::Value::String(self.scope_id.clone()));
        map.insert("sig_alg", serde_json::Value::String(self.sig_alg.clone()));
        map.insert(
            "target_ref",
            serde_json::Value::String(self.target_ref.clone()),
        );
        map.insert("task_id", serde_json::Value::String(self.task_id.clone()));
        map.insert("task_revision", serde_json::Value::from(self.task_revision));
        map.insert(
            "tenant_id",
            serde_json::Value::String(self.tenant_id.clone()),
        );
        map.insert(
            "validator_identity",
            serde_json::Value::String(self.validator_identity.clone()),
        );
        map.insert("verdict", serde_json::Value::String(self.verdict.clone()));
        serde_json::to_vec(&map).map_err(|err| {
            AdmissionVerificationError::new(
                "ADMISSION_CANONICALIZATION_FAILED",
                format!("failed to serialize canonical admission receipt payload: {err}"),
            )
        })
    }

    /// Compute canonical `sha256:<64-lower-hex>` digest of the canonicalized payload bytes.
    pub fn payload_sha256(&self) -> Result<String, AdmissionVerificationError> {
        let bytes = self.canonical_payload_bytes()?;
        Ok(sha256_prefixed(&bytes))
    }

    /// Build the exact domain-separated signing transcript (`ADMISSION_RECEIPT_DOMAIN_SEPARATOR || canonical_bytes`).
    pub fn signing_input(&self) -> Result<Vec<u8>, AdmissionVerificationError> {
        let canonical = self.canonical_payload_bytes()?;
        Ok(build_signing_input(&canonical))
    }
}

/// Signed envelope wrapping [`AdmissionReceiptPayload`] (`decapod.admission-receipt-envelope.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionReceiptEnvelope {
    pub schema: String,
    pub payload: AdmissionReceiptPayload,
    pub payload_sha256: String,
    pub sig_alg: String,
    pub key_id: String,
    pub key_epoch: u64,
    pub public_key_fingerprint: String,
    pub signature_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_sig_alg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_signature_hex: Option<String>,
}

/// Pinned public trust root for offline cryptographic admission verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedTrustRoot {
    pub tenant_id: String,
    pub project_id: String,
    pub scope_id: String,
    pub key_id: String,
    pub active_epoch: u64,
    pub min_accepted_epoch: u64,
    pub lifecycle_state: String,
    pub sig_alg: String,
    pub public_key_encoding: String,
    pub public_key_b64: String,
    pub public_key_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_public_key_b64: Option<String>,
}

/// Expected candidate and governance digests that an admission receipt must match byte-for-byte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedAdmissionCandidate {
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub accepted_base_commit: String,
    pub accepted_base_tree: String,
    pub target_ref: String,
    pub project_id: String,
    pub tenant_id: String,
    pub policy_digest: String,
    pub manifest_digest: String,
    pub release_fingerprints_digest: String,
    pub checkpoints_digest: String,
}

/// Structured result emitted when offline cryptographic admission verification succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedAdmissionReceipt {
    pub schema: String,
    pub verified: bool,
    pub verdict: String,
    pub key_id: String,
    pub key_epoch: u64,
    pub sig_alg: String,
    pub public_key_fingerprint: String,
    pub payload_sha256: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    pub accepted_base_commit: String,
    pub accepted_base_tree: String,
    pub target_ref: String,
    pub project_id: String,
    pub tenant_id: String,
    pub scope_id: String,
    pub operation_id: String,
    pub task_id: String,
    pub task_revision: u64,
    pub fencing_generation: u64,
    pub assurance_class: String,
    pub evidence_count: usize,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
    pub pq_verified: bool,
    pub crypto_agility: CryptoAgilityDescriptor,
}

/// Typed, machine-actionable admission verification failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct AdmissionVerificationError {
    pub code: String,
    pub detail: String,
}

impl AdmissionVerificationError {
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

/// Build the domain-separated signing transcript `ADMISSION_RECEIPT_DOMAIN_SEPARATOR || canonical_bytes`.
pub fn build_signing_input(canonical_payload_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        ADMISSION_RECEIPT_DOMAIN_SEPARATOR.len() + canonical_payload_bytes.len(),
    );
    out.extend_from_slice(ADMISSION_RECEIPT_DOMAIN_SEPARATOR.as_bytes());
    out.extend_from_slice(canonical_payload_bytes);
    out
}

/// Compute `sha256:<64-lower-hex>` over arbitrary bytes.
pub fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{}", encode_hex_lower(&Sha256::digest(bytes)))
}

/// Compute `sha256:<64-lower-hex>` fingerprint of raw or SPKI-DER public key bytes.
pub fn compute_public_key_fingerprint(public_key_bytes: &[u8]) -> String {
    sha256_prefixed(public_key_bytes)
}

/// Wrap a raw 32-byte Ed25519 public key into canonical RFC 8410 SPKI DER bytes.
pub fn wrap_ed25519_spki_der(raw_pk: &[u8]) -> Result<Vec<u8>, AdmissionVerificationError> {
    if raw_pk.len() != 32 {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
            format!(
                "Ed25519 raw public key must be 32 bytes, got {}",
                raw_pk.len()
            ),
        ));
    }
    let mut out = Vec::with_capacity(ED25519_SPKI_DER_PREFIX.len() + 32);
    out.extend_from_slice(&ED25519_SPKI_DER_PREFIX);
    out.extend_from_slice(raw_pk);
    Ok(out)
}

/// Wrap a 65-byte uncompressed SEC1 P-256 public key into canonical RFC 5480 SPKI DER bytes.
pub fn wrap_p256_spki_der(
    raw_uncompressed_pk: &[u8],
) -> Result<Vec<u8>, AdmissionVerificationError> {
    if raw_uncompressed_pk.len() != 65 || raw_uncompressed_pk[0] != 0x04 {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
            "ECDSA P-256 raw public key must be a 65-byte uncompressed SEC1 point (0x04 prefix)",
        ));
    }
    let mut out = Vec::with_capacity(ECDSA_P256_SPKI_DER_PREFIX.len() + 65);
    out.extend_from_slice(&ECDSA_P256_SPKI_DER_PREFIX);
    out.extend_from_slice(raw_uncompressed_pk);
    Ok(out)
}

/// Map a declared admission `sig_alg` identifier to a [`CryptoAgilityDescriptor`].
pub fn admission_crypto_agility_descriptor(
    sig_alg: &str,
) -> Result<CryptoAgilityDescriptor, AdmissionVerificationError> {
    let parsed = match sig_alg {
        "ed25519" => SignatureAlgorithm::Ed25519,
        "ecdsa_p256_sha256" => SignatureAlgorithm::EcdsaP256Sha256,
        "ed25519+ml-dsa-65" => SignatureAlgorithm::HybridEd25519MlDsa65,
        "ecdsa_p256_sha256+ml-dsa-65" => SignatureAlgorithm::HybridEcdsaP256MlDsa65,
        other => {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_UNSUPPORTED_SIGNATURE_ALGORITHM",
                format!("unsupported admission signature algorithm `{other}`"),
            ));
        }
    };
    CryptoAgilityDescriptor::new(parsed, HashAlgorithm::Sha256, KemAlgorithm::None).map_err(|err| {
        AdmissionVerificationError::new("ADMISSION_UNSUPPORTED_SIGNATURE_ALGORITHM", err)
    })
}

/// Strictly validate `sha256:<64 lowercase hex>` digest syntax.
pub fn is_valid_sha256_prefixed(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    is_valid_lower_hex_64(hex)
}

fn is_valid_lower_hex_64(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn matches_sha256_digest(observed: &str, expected_digest: &[u8; 32]) -> bool {
    let expected_hex = encode_hex_lower(expected_digest);
    if let Some(stripped) = observed.strip_prefix("sha256:") {
        is_valid_lower_hex_64(stripped) && ct_eq(stripped.as_bytes(), expected_hex.as_bytes())
    } else {
        is_valid_lower_hex_64(observed) && ct_eq(observed.as_bytes(), expected_hex.as_bytes())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassicalAlg {
    Ed25519,
    EcdsaP256Sha256,
}

fn parse_sig_alg(sig_alg: &str) -> Result<(ClassicalAlg, bool), AdmissionVerificationError> {
    match sig_alg {
        "ed25519" => Ok((ClassicalAlg::Ed25519, false)),
        "ecdsa_p256_sha256" => Ok((ClassicalAlg::EcdsaP256Sha256, false)),
        "ed25519+ml-dsa-65" => Ok((ClassicalAlg::Ed25519, true)),
        "ecdsa_p256_sha256+ml-dsa-65" => Ok((ClassicalAlg::EcdsaP256Sha256, true)),
        other => Err(AdmissionVerificationError::new(
            "ADMISSION_UNSUPPORTED_SIGNATURE_ALGORITHM",
            format!("unsupported admission signature algorithm `{other}`"),
        )),
    }
}

fn extract_classical_key_bytes<'a>(
    classical: ClassicalAlg,
    encoding: &str,
    decoded_bytes: &'a [u8],
) -> Result<&'a [u8], AdmissionVerificationError> {
    match (classical, encoding) {
        (ClassicalAlg::Ed25519, "raw_base64") => {
            if decoded_bytes.len() != 32 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    format!(
                        "Ed25519 raw_base64 public key must be 32 bytes, got {}",
                        decoded_bytes.len()
                    ),
                ));
            }
            Ok(decoded_bytes)
        }
        (ClassicalAlg::Ed25519, "spki_der_base64") => {
            if decoded_bytes.len() != ED25519_SPKI_DER_PREFIX.len() + 32
                || !decoded_bytes.starts_with(&ED25519_SPKI_DER_PREFIX)
            {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "Ed25519 spki_der_base64 public key must be 44-byte RFC 8410 SPKI DER",
                ));
            }
            Ok(&decoded_bytes[ED25519_SPKI_DER_PREFIX.len()..])
        }
        (ClassicalAlg::EcdsaP256Sha256, "raw_base64") => {
            if decoded_bytes.len() != 65 || decoded_bytes[0] != 0x04 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 raw_base64 public key must be 65-byte uncompressed SEC1 point",
                ));
            }
            Ok(decoded_bytes)
        }
        (ClassicalAlg::EcdsaP256Sha256, "spki_der_base64") => {
            if decoded_bytes.len() != ECDSA_P256_SPKI_DER_PREFIX.len() + 65
                || !decoded_bytes.starts_with(&ECDSA_P256_SPKI_DER_PREFIX)
            {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 spki_der_base64 public key must be 91-byte RFC 5480 SPKI DER",
                ));
            }
            let raw = &decoded_bytes[ECDSA_P256_SPKI_DER_PREFIX.len()..];
            if raw[0] != 0x04 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "ECDSA P-256 SPKI DER public key must contain uncompressed SEC1 point",
                ));
            }
            Ok(raw)
        }
        (_, other) => Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
            format!(
                "unsupported public_key_encoding `{other}`; expected `raw_base64` or `spki_der_base64`"
            ),
        )),
    }
}

/// Pure offline, zero-egress cryptographic verification of a detached admission receipt.
///
/// Fails closed on any schema violation, non-`allow` verdict, inactive/revoked trust root,
/// stale key epoch, substituted public key, payload tamper, signature mismatch, missing
/// post-quantum signature/backend in hybrid mode, candidate/base/policy/manifest/release/checkpoint
/// mismatch, malformed evidence digest, or expired/future validity window.
pub fn verify_admission_receipt(
    envelope: &AdmissionReceiptEnvelope,
    trust_root: &PinnedTrustRoot,
    expected: &ExpectedAdmissionCandidate,
    now_epoch: u64,
    max_clock_skew_secs: u64,
    pq_backend: Option<&dyn PqSignatureBackend>,
) -> Result<VerifiedAdmissionReceipt, AdmissionVerificationError> {
    // 1. Schema and verdict enforcement.
    if envelope.schema != ADMISSION_RECEIPT_ENVELOPE_SCHEMA {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_INVALID_ENVELOPE_SCHEMA",
            format!(
                "expected envelope schema `{ADMISSION_RECEIPT_ENVELOPE_SCHEMA}`, got `{}`",
                envelope.schema
            ),
        ));
    }
    let payload = &envelope.payload;
    if payload.schema != ADMISSION_RECEIPT_SCHEMA {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_INVALID_PAYLOAD_SCHEMA",
            format!(
                "expected payload schema `{ADMISSION_RECEIPT_SCHEMA}`, got `{}`",
                payload.schema
            ),
        ));
    }
    if payload.verdict != "allow" {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_VERDICT_DENIED",
            format!(
                "admission receipt verdict must be `allow`, got `{}`",
                payload.verdict
            ),
        ));
    }

    // 2. Trust root lifecycle state enforcement.
    match trust_root.lifecycle_state.as_str() {
        "active" => {}
        "revoked" => {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_KEY_REVOKED",
                format!("pinned trust root key `{}` is revoked", trust_root.key_id),
            ));
        }
        "superseded" => {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_KEY_SUPERSEDED",
                format!(
                    "pinned trust root key `{}` is superseded",
                    trust_root.key_id
                ),
            ));
        }
        "suspended" => {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_KEY_SUSPENDED",
                format!("pinned trust root key `{}` is suspended", trust_root.key_id),
            ));
        }
        other => {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_TRUST_ROOT_INACTIVE",
                format!("pinned trust root lifecycle_state `{other}` is not active"),
            ));
        }
    }

    // 3. Key identity, epoch, and algorithm consistency across envelope, payload, and trust root.
    if trust_root.key_id.trim().is_empty()
        || payload.key_id != trust_root.key_id
        || envelope.key_id != payload.key_id
    {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_KEY_ID_MISMATCH",
            format!(
                "key_id mismatch across trust_root=`{}`, payload=`{}`, envelope=`{}`",
                trust_root.key_id, payload.key_id, envelope.key_id
            ),
        ));
    }
    if envelope.key_epoch != payload.key_epoch {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_STALE_KEY_EPOCH",
            format!(
                "envelope key_epoch ({}) does not match payload key_epoch ({})",
                envelope.key_epoch, payload.key_epoch
            ),
        ));
    }
    if payload.key_epoch != trust_root.active_epoch
        || payload.key_epoch < trust_root.min_accepted_epoch
    {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_STALE_KEY_EPOCH",
            format!(
                "receipt key_epoch ({}) does not satisfy trust root active_epoch ({}) and min_accepted_epoch ({})",
                payload.key_epoch, trust_root.active_epoch, trust_root.min_accepted_epoch
            ),
        ));
    }
    if envelope.sig_alg != payload.sig_alg || payload.sig_alg != trust_root.sig_alg {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_SIG_ALG_MISMATCH",
            format!(
                "sig_alg mismatch across trust_root=`{}`, payload=`{}`, envelope=`{}`",
                trust_root.sig_alg, payload.sig_alg, envelope.sig_alg
            ),
        ));
    }
    let (classical_alg, requires_pq) = parse_sig_alg(&trust_root.sig_alg)?;
    let crypto_agility = admission_crypto_agility_descriptor(&trust_root.sig_alg)?;

    // 4. Decode pinned public key and verify SHA-256 fingerprint against BOTH trust_root and envelope.
    let public_key_bytes = base64_std_decode(&trust_root.public_key_b64)?;
    let computed_pk_hash: [u8; 32] = Sha256::digest(&public_key_bytes).into();
    if !matches_sha256_digest(&trust_root.public_key_fingerprint, &computed_pk_hash) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_FINGERPRINT_MISMATCH",
            "computed sha256(public_key_bytes) does not match trust_root.public_key_fingerprint",
        ));
    }
    if !matches_sha256_digest(&envelope.public_key_fingerprint, &computed_pk_hash) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_FINGERPRINT_MISMATCH",
            "computed sha256(public_key_bytes) does not match envelope.public_key_fingerprint",
        ));
    }
    let raw_classical_pk = extract_classical_key_bytes(
        classical_alg,
        &trust_root.public_key_encoding,
        &public_key_bytes,
    )?;

    // 5. Recompute canonical payload bytes and verify envelope.payload_sha256.
    let canonical_bytes = payload.canonical_payload_bytes()?;
    let computed_payload_hash: [u8; 32] = Sha256::digest(&canonical_bytes).into();
    if !matches_sha256_digest(&envelope.payload_sha256, &computed_payload_hash) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PAYLOAD_DIGEST_MISMATCH",
            "recomputed canonical payload SHA-256 does not match envelope.payload_sha256",
        ));
    }

    // 6. Verify classical signature over domain-separated canonical payload bytes via ring::signature.
    let signing_input = build_signing_input(&canonical_bytes);
    let sig_bytes = decode_hex(&envelope.signature_hex).map_err(|err| {
        AdmissionVerificationError::new(
            "ADMISSION_SIGNATURE_INVALID",
            format!("invalid hex signature: {err}"),
        )
    })?;
    match classical_alg {
        ClassicalAlg::Ed25519 => {
            if sig_bytes.len() != 64 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_SIGNATURE_INVALID",
                    format!(
                        "Ed25519 signature must be 64 bytes, got {}",
                        sig_bytes.len()
                    ),
                ));
            }
            UnparsedPublicKey::new(&ED25519, raw_classical_pk)
                .verify(&signing_input, &sig_bytes)
                .map_err(|_| {
                    AdmissionVerificationError::new(
                        "ADMISSION_SIGNATURE_INVALID",
                        "Ed25519 cryptographic signature verification failed",
                    )
                })?;
        }
        ClassicalAlg::EcdsaP256Sha256 => {
            let asn1_ok = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, raw_classical_pk)
                .verify(&signing_input, &sig_bytes)
                .is_ok();
            let fixed_ok = !asn1_ok
                && sig_bytes.len() == 64
                && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, raw_classical_pk)
                    .verify(&signing_input, &sig_bytes)
                    .is_ok();
            if !asn1_ok && !fixed_ok {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_SIGNATURE_INVALID",
                    "ECDSA P-256 SHA-256 cryptographic signature verification failed",
                ));
            }
        }
    }

    // 7. Hybrid post-quantum signature enforcement (fail-closed if required and missing/unsupported).
    let pq_verified = if requires_pq {
        let pq_alg = envelope
            .pq_sig_alg
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                AdmissionVerificationError::new(
                    "ADMISSION_PQ_SIGNATURE_MISSING",
                    "hybrid signature algorithm requires envelope.pq_sig_alg",
                )
            })?;
        if !matches!(pq_alg, "ml-dsa-65" | "ml_dsa_65") {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_UNSUPPORTED_SIGNATURE_ALGORITHM",
                format!("unsupported pq_sig_alg `{pq_alg}`; expected `ml-dsa-65`"),
            ));
        }
        let pq_sig_hex = envelope
            .pq_signature_hex
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                AdmissionVerificationError::new(
                    "ADMISSION_PQ_SIGNATURE_MISSING",
                    "hybrid signature algorithm requires envelope.pq_signature_hex",
                )
            })?;
        let pq_sig_bytes = decode_hex(pq_sig_hex).map_err(|err| {
            AdmissionVerificationError::new(
                "ADMISSION_PQ_SIGNATURE_INVALID",
                format!("invalid hex pq_signature_hex: {err}"),
            )
        })?;
        let backend = pq_backend.ok_or_else(|| {
            AdmissionVerificationError::new(
                "ADMISSION_PQ_BACKEND_UNAVAILABLE",
                "hybrid post-quantum admission receipt requires a PqSignatureBackend for verification",
            )
        })?;
        let backend_matches = match classical_alg {
            ClassicalAlg::Ed25519 => matches!(
                backend.algorithm(),
                SignatureAlgorithm::MlDsa65 | SignatureAlgorithm::HybridEd25519MlDsa65
            ),
            ClassicalAlg::EcdsaP256Sha256 => matches!(
                backend.algorithm(),
                SignatureAlgorithm::MlDsa65 | SignatureAlgorithm::HybridEcdsaP256MlDsa65
            ),
        };
        if !backend_matches {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_PQ_BACKEND_UNAVAILABLE",
                format!(
                    "supplied PqSignatureBackend algorithm `{}` does not match `{}`",
                    backend.algorithm().as_str(),
                    trust_root.sig_alg
                ),
            ));
        }
        let pq_pk_b64 = trust_root
            .pq_public_key_b64
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                AdmissionVerificationError::new(
                    "ADMISSION_PQ_PUBLIC_KEY_MISSING",
                    "hybrid post-quantum verification requires pinned trust_root.pq_public_key_b64",
                )
            })?;
        let pq_pk_bytes = base64_std_decode(pq_pk_b64)?;
        backend
            .verify_transcript(&pq_pk_bytes, &signing_input, &pq_sig_bytes)
            .map_err(|err| {
                AdmissionVerificationError::new(
                    "ADMISSION_PQ_SIGNATURE_INVALID",
                    format!("post-quantum signature verification failed: {err}"),
                )
            })?;
        true
    } else {
        false
    };

    // 8. Exact scope & candidate binding verification (byte-for-byte equality).
    if trust_root.tenant_id != expected.tenant_id || payload.tenant_id != expected.tenant_id {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_TENANT_ID_MISMATCH",
            format!(
                "tenant_id mismatch: expected `{}`, trust_root=`{}`, payload=`{}`",
                expected.tenant_id, trust_root.tenant_id, payload.tenant_id
            ),
        ));
    }
    if trust_root.project_id != expected.project_id || payload.project_id != expected.project_id {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PROJECT_ID_MISMATCH",
            format!(
                "project_id mismatch: expected `{}`, trust_root=`{}`, payload=`{}`",
                expected.project_id, trust_root.project_id, payload.project_id
            ),
        ));
    }
    if trust_root.scope_id.trim().is_empty() || payload.scope_id != trust_root.scope_id {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_SCOPE_ID_MISMATCH",
            format!(
                "scope_id mismatch: trust_root=`{}`, payload=`{}`",
                trust_root.scope_id, payload.scope_id
            ),
        ));
    }
    if let Some(ref pinned_policy) = trust_root.policy_digest
        && pinned_policy != &expected.policy_digest
    {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_POLICY_DIGEST_MISMATCH",
            format!(
                "trust_root policy_digest `{pinned_policy}` differs from expected `{}`",
                expected.policy_digest
            ),
        ));
    }
    if payload.candidate_commit != expected.candidate_commit {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_CANDIDATE_COMMIT_MISMATCH",
            format!(
                "candidate_commit mismatch: expected `{}`, got `{}`",
                expected.candidate_commit, payload.candidate_commit
            ),
        ));
    }
    if payload.candidate_tree != expected.candidate_tree {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_CANDIDATE_TREE_MISMATCH",
            format!(
                "candidate_tree mismatch: expected `{}`, got `{}`",
                expected.candidate_tree, payload.candidate_tree
            ),
        ));
    }
    if payload.accepted_base_commit != expected.accepted_base_commit {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_ACCEPTED_BASE_COMMIT_MISMATCH",
            format!(
                "accepted_base_commit mismatch: expected `{}`, got `{}`",
                expected.accepted_base_commit, payload.accepted_base_commit
            ),
        ));
    }
    if payload.accepted_base_tree != expected.accepted_base_tree {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_ACCEPTED_BASE_TREE_MISMATCH",
            format!(
                "accepted_base_tree mismatch: expected `{}`, got `{}`",
                expected.accepted_base_tree, payload.accepted_base_tree
            ),
        ));
    }
    if payload.target_ref != expected.target_ref {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_TARGET_REF_MISMATCH",
            format!(
                "target_ref mismatch: expected `{}`, got `{}`",
                expected.target_ref, payload.target_ref
            ),
        ));
    }
    if payload.policy_digest != expected.policy_digest {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_POLICY_DIGEST_MISMATCH",
            format!(
                "policy_digest mismatch: expected `{}`, got `{}`",
                expected.policy_digest, payload.policy_digest
            ),
        ));
    }
    if payload.manifest_digest != expected.manifest_digest {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_MANIFEST_DIGEST_MISMATCH",
            format!(
                "manifest_digest mismatch: expected `{}`, got `{}`",
                expected.manifest_digest, payload.manifest_digest
            ),
        ));
    }
    if payload.release_fingerprints_digest != expected.release_fingerprints_digest {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_RELEASE_FINGERPRINTS_MISMATCH",
            format!(
                "release_fingerprints_digest mismatch: expected `{}`, got `{}`",
                expected.release_fingerprints_digest, payload.release_fingerprints_digest
            ),
        ));
    }
    if payload.checkpoints_digest != expected.checkpoints_digest {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_CHECKPOINTS_DIGEST_MISMATCH",
            format!(
                "checkpoints_digest mismatch: expected `{}`, got `{}`",
                expected.checkpoints_digest, payload.checkpoints_digest
            ),
        ));
    }

    // 9. Evidence digests non-empty and strictly `sha256:<64 lower hex>`.
    if payload.evidence_digests.is_empty() {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_EVIDENCE_DIGESTS_EMPTY",
            "admission receipt must contain at least one evidence digest",
        ));
    }
    for digest in &payload.evidence_digests {
        if !is_valid_sha256_prefixed(digest) {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_EVIDENCE_DIGEST_MALFORMED",
                format!(
                    "malformed evidence digest `{digest}`; expected canonical `sha256:<64 lowercase hex>`"
                ),
            ));
        }
    }

    // 10. Validity window & bounded clock-skew enforcement.
    if payload.issued_at_epoch > payload.expires_at_epoch {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_VALIDITY_WINDOW_INVALID",
            format!(
                "issued_at_epoch ({}) exceeds expires_at_epoch ({})",
                payload.issued_at_epoch, payload.expires_at_epoch
            ),
        ));
    }
    if payload.issued_at_epoch > now_epoch.saturating_add(max_clock_skew_secs) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_RECEIPT_NOT_YET_VALID",
            format!(
                "issued_at_epoch ({}) is in the future relative to now_epoch ({now_epoch}) + skew ({max_clock_skew_secs}s)",
                payload.issued_at_epoch
            ),
        ));
    }
    if now_epoch > payload.expires_at_epoch.saturating_add(max_clock_skew_secs) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_RECEIPT_EXPIRED",
            format!(
                "receipt expired at {} (now_epoch={now_epoch}, skew={max_clock_skew_secs}s)",
                payload.expires_at_epoch
            ),
        ));
    }

    Ok(VerifiedAdmissionReceipt {
        schema: ADMISSION_RECEIPT_SCHEMA.to_string(),
        verified: true,
        verdict: payload.verdict.clone(),
        key_id: payload.key_id.clone(),
        key_epoch: payload.key_epoch,
        sig_alg: payload.sig_alg.clone(),
        public_key_fingerprint: compute_public_key_fingerprint(&public_key_bytes),
        payload_sha256: sha256_prefixed(&canonical_bytes),
        candidate_commit: payload.candidate_commit.clone(),
        candidate_tree: payload.candidate_tree.clone(),
        accepted_base_commit: payload.accepted_base_commit.clone(),
        accepted_base_tree: payload.accepted_base_tree.clone(),
        target_ref: payload.target_ref.clone(),
        project_id: payload.project_id.clone(),
        tenant_id: payload.tenant_id.clone(),
        scope_id: payload.scope_id.clone(),
        operation_id: payload.operation_id.clone(),
        task_id: payload.task_id.clone(),
        task_revision: payload.task_revision,
        fencing_generation: payload.fencing_generation,
        assurance_class: payload.assurance_class.clone(),
        evidence_count: payload.evidence_digests.len(),
        issued_at_epoch: payload.issued_at_epoch,
        expires_at_epoch: payload.expires_at_epoch,
        pq_verified,
        crypto_agility,
    })
}

/// Compute a deterministic SHA-256 digest over canonical sorted `(path, file_sha256_or_expected)`
/// entries for the governed release entrypoint files (`ENTRYPOINT_FILES`) without modifying any
/// entrypoint format.
///
/// Present regular files are hashed by exact file bytes (`sha256:<hex>`) so any file tamper
/// immediately alters the digest; symlinks fail closed; absent files bind to their expected
/// release fingerprint (`absent:<expected_fingerprint>`).
pub fn compute_release_fingerprints_digest(repo_root: &Path) -> Result<String, DecapodError> {
    let mut sorted_files = ENTRYPOINT_FILES.to_vec();
    sorted_files.sort_unstable();

    let mut entries = BTreeMap::<String, String>::new();
    for surface in sorted_files {
        let path = repo_root.join(surface);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(DecapodError::ValidationError(format!(
                        "ADMISSION_RELEASE_FINGERPRINTS_INVALID: entrypoint `{surface}` must be a regular non-symlink file"
                    )));
                }
                let bytes = fs::read(&path).map_err(DecapodError::IoError)?;
                entries.insert(surface.to_string(), sha256_prefixed(&bytes));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let fallback = expected_fingerprint(surface).unwrap_or("none");
                entries.insert(surface.to_string(), format!("absent:{fallback}"));
            }
            Err(err) => return Err(DecapodError::IoError(err)),
        }
    }

    let encoded = serde_json::to_vec(&entries).map_err(|err| {
        DecapodError::ValidationError(format!(
            "failed to serialize release fingerprint entries: {err}"
        ))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(RELEASE_FINGERPRINTS_DOMAIN);
    hasher.update(&encoded);
    Ok(format!("sha256:{}", encode_hex_lower(&hasher.finalize())))
}

/// Compute `sha256:<64-lower-hex>` digest of `.decapod/managed/.manifest.json` (or legacy path).
pub fn compute_manifest_digest(repo_root: &Path) -> Result<String, DecapodError> {
    let Some(path) = resolve_specs_manifest_path(repo_root) else {
        return Ok(sha256_prefixed(b""));
    };
    let meta = fs::symlink_metadata(&path).map_err(DecapodError::IoError)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(DecapodError::ValidationError(
            "ADMISSION_MANIFEST_INVALID: specs manifest must be a regular non-symlink file".into(),
        ));
    }
    let bytes = fs::read(&path).map_err(DecapodError::IoError)?;
    Ok(sha256_prefixed(&bytes))
}

/// Compute `sha256:<64-lower-hex>` digest of the governance checkpoints array in `.decapod/governance.json`.
pub fn compute_checkpoints_digest(repo_root: &Path) -> Result<String, DecapodError> {
    let gov_path = repo_root.join(".decapod/governance.json");
    if !gov_path.exists() {
        return Ok(sha256_prefixed(b"[]"));
    }
    let meta = fs::symlink_metadata(&gov_path).map_err(DecapodError::IoError)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(DecapodError::ValidationError(
            "ADMISSION_CHECKPOINTS_INVALID: governance.json must be a regular non-symlink file"
                .into(),
        ));
    }
    let raw = fs::read(&gov_path).map_err(DecapodError::IoError)?;
    let parsed: serde_json::Value = serde_json::from_slice(&raw).map_err(|err| {
        DecapodError::ValidationError(format!(
            "ADMISSION_CHECKPOINTS_INVALID: unreadable governance.json: {err}"
        ))
    })?;
    let checkpoints = parsed
        .pointer("/sections/artifacts/checkpoints")
        .or_else(|| parsed.pointer("/artifacts/checkpoints"))
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let canonical = canonicalize_json_value(&checkpoints);
    let encoded = serde_json::to_vec(&canonical).map_err(|err| {
        DecapodError::ValidationError(format!(
            "ADMISSION_CHECKPOINTS_INVALID: failed serializing checkpoints: {err}"
        ))
    })?;
    Ok(sha256_prefixed(&encoded))
}

/// Compute `sha256:<64-lower-hex>` digest of accepted `.decapod/config.toml` bytes.
pub fn compute_policy_digest(config_bytes: &[u8]) -> String {
    sha256_prefixed(config_bytes)
}

fn canonicalize_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_json_value(v));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(canonicalize_json_value).collect())
        }
        other => other.clone(),
    }
}

fn is_valid_commit_oid(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && !commit.bytes().all(|b| b == b'0')
}

/// Canonical detached admission receipt path outside the worktree:
/// `<data_root>/admission-receipts/<candidate_commit>.json`.
///
/// Keeping receipts strictly outside the Git worktree prevents circular commit hashing.
pub fn detached_receipt_path(data_root: &Path, candidate_commit: &str) -> PathBuf {
    let sanitized = if is_valid_commit_oid(candidate_commit) {
        candidate_commit.to_string()
    } else {
        // Fallback hashes non-OID identifiers safely so path traversal is impossible.
        encode_hex_lower(&Sha256::digest(candidate_commit.as_bytes()))
    };
    data_root
        .join("admission-receipts")
        .join(format!("{sanitized}.json"))
}

/// Atomically persist a detached admission receipt with `0600` permissions outside the worktree.
pub fn write_detached_receipt(
    data_root: &Path,
    candidate_commit: &str,
    envelope: &AdmissionReceiptEnvelope,
) -> Result<PathBuf, DecapodError> {
    if !is_valid_commit_oid(candidate_commit) {
        return Err(DecapodError::ValidationError(format!(
            "ADMISSION_INVALID_COMMIT_OID: expected 40- or 64-char lowercase hex commit OID, got `{candidate_commit}`"
        )));
    }
    let path = detached_receipt_path(data_root, candidate_commit);
    let parent = path
        .parent()
        .ok_or_else(|| DecapodError::PathError("invalid detached admission receipt path".into()))?;
    ensure_private_dir(parent).map_err(DecapodError::IoError)?;
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_symlink()
    {
        return Err(DecapodError::ValidationError(
            "ADMISSION_RECEIPT_SYMLINK_REJECTED: refusing to overwrite symlinked receipt file"
                .into(),
        ));
    }
    let bytes = serde_json::to_vec_pretty(envelope).map_err(|err| {
        DecapodError::ValidationError(format!("failed serializing admission receipt: {err}"))
    })?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(".receipt.tmp-{}-{nonce}", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let result = (|| -> Result<(), DecapodError> {
        let mut file = options.open(&temp_path).map_err(DecapodError::IoError)?;
        file.write_all(&bytes).map_err(DecapodError::IoError)?;
        file.sync_all().map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
            .map_err(DecapodError::IoError)?;
        drop(file);
        fs::rename(&temp_path, &path).map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(DecapodError::IoError)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;
    Ok(path)
}

/// Read and parse a detached admission receipt from disk, refusing symlinks and oversized files.
pub fn read_detached_receipt(path: &Path) -> Result<AdmissionReceiptEnvelope, DecapodError> {
    let bytes = read_bounded_regular_file(path, "ADMISSION_RECEIPT")?;
    serde_json::from_slice(&bytes).map_err(|err| {
        DecapodError::ValidationError(format!(
            "ADMISSION_RECEIPT_PARSE_ERROR: failed parsing `{}`: {err}",
            path.display()
        ))
    })
}

/// Read and parse a pinned trust root JSON file from disk, refusing symlinks and oversized files.
pub fn read_pinned_trust_root(path: &Path) -> Result<PinnedTrustRoot, DecapodError> {
    let bytes = read_bounded_regular_file(path, "ADMISSION_TRUST_ROOT")?;
    serde_json::from_slice(&bytes).map_err(|err| {
        DecapodError::ValidationError(format!(
            "ADMISSION_TRUST_ROOT_PARSE_ERROR: failed parsing `{}`: {err}",
            path.display()
        ))
    })
}

fn read_bounded_regular_file(path: &Path, prefix: &str) -> Result<Vec<u8>, DecapodError> {
    let meta = fs::symlink_metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            DecapodError::ValidationError(format!(
                "{prefix}_MISSING: file not found at `{}`",
                path.display()
            ))
        } else {
            DecapodError::IoError(err)
        }
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(DecapodError::ValidationError(format!(
            "{prefix}_SYMLINK_REJECTED: `{}` must be a regular non-symlink file",
            path.display()
        )));
    }
    if meta.len() > MAX_RECEIPT_FILE_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "{prefix}_TOO_LARGE: `{}` exceeds {MAX_RECEIPT_FILE_BYTES} bytes",
            path.display()
        )));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(DecapodError::IoError)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_RECEIPT_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(DecapodError::IoError)?;
    if bytes.len() as u64 > MAX_RECEIPT_FILE_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "{prefix}_TOO_LARGE: `{}` exceeded size bound while reading",
            path.display()
        )));
    }
    Ok(bytes)
}

/// RFC 4648 standard Base64 encoder (with `=` padding, zero external dependencies).
pub fn base64_std_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Strict RFC 4648 standard Base64 decoder rejecting non-alphabet bytes, invalid padding,
/// and non-zero canonical trailing bits.
pub fn base64_std_decode(input: &str) -> Result<Vec<u8>, AdmissionVerificationError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
            "invalid base64 length",
        ));
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let total_chunks = bytes.len() / 4;
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if (pad2 || pad3) && !is_last {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                "unexpected base64 padding before final quantum",
            ));
        }
        if pad2 && !pad3 {
            return Err(AdmissionVerificationError::new(
                "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                "malformed base64 padding",
            ));
        }
        if pad2 && pad3 {
            if (v1 & 0x0f) != 0 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "non-canonical trailing base64 bits",
                ));
            }
            out.push((v0 << 2) | (v1 >> 4));
        } else if pad3 {
            let v2 = b64_val(chunk[2])?;
            if (v2 & 0x03) != 0 {
                return Err(AdmissionVerificationError::new(
                    "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
                    "non-canonical trailing base64 bits",
                ));
            }
            out.push((v0 << 2) | (v1 >> 4));
            out.push(((v1 & 0x0f) << 4) | (v2 >> 2));
        } else {
            let v2 = b64_val(chunk[2])?;
            let v3 = b64_val(chunk[3])?;
            out.push((v0 << 2) | (v1 >> 4));
            out.push(((v1 & 0x0f) << 4) | (v2 >> 2));
            out.push(((v2 & 0x03) << 6) | v3);
        }
    }
    Ok(out)
}

fn b64_val(b: u8) -> Result<u8, AdmissionVerificationError> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(AdmissionVerificationError::new(
            "ADMISSION_PUBLIC_KEY_ENCODING_INVALID",
            format!("invalid base64 byte 0x{b:02x}"),
        )),
    }
}

/// Current UTC Unix timestamp in seconds.
pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
