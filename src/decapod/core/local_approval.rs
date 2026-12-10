//! Native local WebAuthn (`ES256`, `UV=1`, `UP=1`) operator-authorization workflow (#2294).
//!
//! Enables `basic`-trust agents in standalone, solo-maintainer, desktop, and headless
//! repositories to initiate a bounded approval ceremony (`decapod govern policy request`),
//! lets a human maintainer authorize the exact transition with a single Passkey / Touch ID /
//! Windows Hello / FIDO2 touch (zero human CLI execution, zero manual keygen or JSON receipt
//! crafting, zero mandatory Cloud dependency), verifies the hardware-backed WebAuthn assertion
//! fail-closed, and returns a cryptographically verifiable `decapod.repository-policy-approval.v2`
//! receipt for immediate consumption.
//!
//! Security invariants:
//! - Strict 5-way principal separation (requesting agent never self-authorizes).
//! - Mandatory hardware/OS user presence (`UP=1`) AND user verification (`UV=1`).
//! - Exact subject binding (`scope`, `transition_id`, `base_sha`, `head_sha`, `tree_oid`,
//!   single-use `challenge_nonce`, `issued_at`, `expires_at <= 24h`, `origin`).
//! - Repository-pinned `.decapod/repository-policy-signers.json` on the protected base commit
//!   always takes precedence and prohibits local first-run enrollment.
//! - Daemonless (`INV-DAEMONLESS`): ephemeral loopback listener binds `127.0.0.1` only, enforces
//!   strict `Host`/`Origin`/`Sec-Fetch-Site` + per-ceremony CSRF token checks, and shuts down
//!   immediately upon approval, denial, or bounded timeout.

#![allow(clippy::disallowed_types)]

use crate::core::cloud_dpop::{base64url_decode, base64url_encode};
use crate::core::error::DecapodError;
use crate::core::repository_profile::transition_approval::{
    ResolvedTransitionSubject, VerifiedReceiptDetails, has_repo_pinned_signers,
    load_trusted_signers, local_maintainer_signers_path, resolve_current_transition_subject,
};

/// Resolve the exact Git transition subject for a local approval ceremony.
pub fn resolve_subject(
    workspace: &Path,
    scope: &str,
    explicit_transition_id: Option<&str>,
) -> Result<ResolvedTransitionSubject, DecapodError> {
    resolve_current_transition_subject(workspace, scope, explicit_transition_id)
}
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const WEBAUTHN_APPROVAL_SCHEMA: &str = "decapod.repository-policy-approval.v2";
pub const WEBAUTHN_AUTHORITY_BASIS: &str = "webauthn_user_verified_receipt";
pub const SIGNERS_SCHEMA: &str = "decapod.repository-policy-signers.v1";
pub const DEFAULT_RP_ID: &str = "localhost";
const MAX_APPROVAL_SECONDS: i64 = 86_400;
const MAX_HTTP_REQUEST_BYTES: usize = 32 * 1024;
const MAX_SIGNERS_BYTES: usize = 32 * 1024;
const MAX_ENVELOPE_BYTES: usize = 16 * 1024;
const MAX_CBOR_DEPTH: usize = 8;

fn default_rp_id() -> String {
    DEFAULT_RP_ID.to_string()
}

/// Trusted WebAuthn (`ES256` P-256) maintainer credential stored under
/// `webauthn_keys` in `.decapod/repository-policy-signers.json` or
/// `~/.config/decapod/maintainer-signers.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WebAuthnSignerKey {
    /// Base64url-encoded raw WebAuthn credential ID.
    pub credential_id: String,
    /// Uncompressed 65-byte SEC1 P-256 public key (`0x04 || X(32) || Y(32)`) as 130 hex chars.
    pub public_key_hex: String,
    /// Relying Party ID (defaults to `"localhost"`).
    #[serde(default = "default_rp_id")]
    pub rp_id: String,
    /// Last verified authenticator signature counter (`signCount`).
    #[serde(default)]
    pub sign_count: u32,
    /// Enrollment timestamp (Unix epoch seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrolled_at: Option<i64>,
}

/// Extended signers trust store (100% backward compatible with `v1` Ed25519-only files).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PolicySignersStore {
    pub schema: String,
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub webauthn_keys: BTreeMap<String, WebAuthnSignerKey>,
}

/// Cryptographically signed WebAuthn (`ES256`, `UV=1`, `UP=1`) transition approval receipt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WebAuthnSignedApproval {
    pub schema: String,
    pub key_id: String,
    pub credential_id: String,
    pub transition_id: String,
    pub base_sha: String,
    pub head_sha: String,
    pub tree_oid: String,
    pub scope: String,
    pub challenge_nonce: String,
    pub origin: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub authenticator_data: String,
    pub client_data_json: String,
    pub signature: String,
}

#[derive(Debug, Deserialize)]
struct WebAuthnClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default, rename = "crossOrigin")]
    cross_origin: Option<bool>,
}

/// Deterministic SHA-256 challenge digest signed by the WebAuthn authenticator.
#[allow(clippy::too_many_arguments)]
pub fn webauthn_approval_challenge_digest(
    scope: &str,
    transition_id: &str,
    base_sha: &str,
    head_sha: &str,
    tree_oid: &str,
    challenge_nonce: &str,
    issued_at: i64,
    expires_at: i64,
) -> Result<[u8; 32], DecapodError> {
    let payload = serde_json::to_vec(&(
        WEBAUTHN_APPROVAL_SCHEMA,
        scope,
        transition_id,
        base_sha,
        head_sha,
        tree_oid,
        challenge_nonce,
        issued_at,
        expires_at,
    ))
    .map_err(|e| DecapodError::ValidationError(format!("POLICY_APPROVAL_SERIALIZE_ERROR: {e}")))?;
    let digest = Sha256::digest(&payload);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

/// Deterministic SHA-256 registration challenge digest for first-time solo-local enrollment.
pub fn webauthn_registration_challenge_digest(
    request_id: &str,
    transition_id: &str,
    registration_nonce: &str,
) -> Result<[u8; 32], DecapodError> {
    let payload = serde_json::to_vec(&(
        "decapod.repository-policy-webauthn-enroll.v1",
        request_id,
        transition_id,
        registration_nonce,
    ))
    .map_err(|e| DecapodError::ValidationError(format!("POLICY_APPROVAL_SERIALIZE_ERROR: {e}")))?;
    let digest = Sha256::digest(&payload);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn decode_hex_fixed<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != N * 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0u8; N];
    for (idx, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[idx * 2..idx * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn is_valid_key_id(key_id: &str) -> bool {
    !key_id.is_empty()
        && key_id.len() <= 64
        && key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Strict localhost origin check: only `http://localhost[:port]` or `https://localhost[:port]`.
pub fn is_valid_localhost_origin(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://localhost")
        .or_else(|| origin.strip_prefix("https://localhost"));
    let Some(rest) = rest else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let Some(port_str) = rest.strip_prefix(':') else {
        return false;
    };
    !port_str.is_empty()
        && port_str.bytes().all(|b| b.is_ascii_digit())
        && port_str.parse::<u16>().is_ok_and(|p| p > 0)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_hex_32() -> Result<String, DecapodError> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes).map_err(|_| {
        DecapodError::ValidationError("POLICY_APPROVAL_RNG_FAILED: OS entropy unavailable".into())
    })?;
    Ok(encode_hex_lower(&bytes))
}

/// Verify a `decapod.repository-policy-approval.v2` WebAuthn receipt fail-closed against
/// the provided signers store bytes. Returns `(approval, observed_sign_count)` on success.
pub fn verify_webauthn_approval_record(
    signers_bytes: &[u8],
    envelope_bytes: &[u8],
    expected_transition_id: &str,
    expected_subject: Option<(&str, &str, &str, &str)>, // (scope, base_sha, head_sha, tree_oid)
    now: i64,
) -> Option<(WebAuthnSignedApproval, u32)> {
    if signers_bytes.len() > MAX_SIGNERS_BYTES || envelope_bytes.len() > MAX_ENVELOPE_BYTES {
        return None;
    }
    let signers = serde_json::from_slice::<PolicySignersStore>(signers_bytes).ok()?;
    let approval = serde_json::from_slice::<WebAuthnSignedApproval>(envelope_bytes).ok()?;
    if signers.schema != SIGNERS_SCHEMA
        || approval.schema != WEBAUTHN_APPROVAL_SCHEMA
        || !is_valid_key_id(&approval.key_id)
        || !approval
            .transition_id
            .eq_ignore_ascii_case(expected_transition_id)
        || decode_hex_fixed::<32>(&approval.transition_id).is_none()
        || decode_hex_fixed::<20>(&approval.base_sha).is_none()
        || decode_hex_fixed::<20>(&approval.head_sha).is_none()
        || decode_hex_fixed::<20>(&approval.tree_oid).is_none()
        || decode_hex_fixed::<32>(&approval.challenge_nonce).is_none()
        || !is_valid_localhost_origin(&approval.origin)
        || approval.issued_at > now
        || approval.expires_at <= now
        || approval.expires_at.saturating_sub(approval.issued_at) > MAX_APPROVAL_SECONDS
    {
        return None;
    }
    if let Some((scope, base_sha, head_sha, tree_oid)) = expected_subject
        && (approval.scope != scope
            || !approval.base_sha.eq_ignore_ascii_case(base_sha)
            || !approval.head_sha.eq_ignore_ascii_case(head_sha)
            || !approval.tree_oid.eq_ignore_ascii_case(tree_oid))
    {
        return None;
    }

    let signer = signers.webauthn_keys.get(&approval.key_id)?;
    if signer.credential_id.is_empty() || signer.credential_id != approval.credential_id {
        return None;
    }
    let pubkey = decode_hex_fixed::<65>(&signer.public_key_hex)?;
    if pubkey[0] != 0x04 {
        return None;
    }

    // 1. Verify clientDataJSON
    let client_data_raw = base64url_decode(&approval.client_data_json).ok()?;
    if client_data_raw.len() > 4096 {
        return None;
    }
    let client_data = serde_json::from_slice::<WebAuthnClientData>(&client_data_raw).ok()?;
    if client_data.kind != "webauthn.get"
        || client_data.origin != approval.origin
        || client_data.cross_origin == Some(true)
    {
        return None;
    }
    let expected_challenge_bytes = webauthn_approval_challenge_digest(
        &approval.scope,
        &approval.transition_id,
        &approval.base_sha,
        &approval.head_sha,
        &approval.tree_oid,
        &approval.challenge_nonce,
        approval.issued_at,
        approval.expires_at,
    )
    .ok()?;
    let expected_challenge_b64 = base64url_encode(&expected_challenge_bytes);
    if client_data.challenge != expected_challenge_b64 {
        return None;
    }

    // 2. Verify authenticatorData (rpIdHash, UP=1, UV=1, signCount)
    let auth_data = base64url_decode(&approval.authenticator_data).ok()?;
    if auth_data.len() < 37 || auth_data.len() > 4096 {
        return None;
    }
    let expected_rp_hash = Sha256::digest(signer.rp_id.as_bytes());
    if !constant_time_eq(&auth_data[0..32], expected_rp_hash.as_slice()) {
        return None;
    }
    let flags = auth_data[32];
    // Bit 0 = UP (User Present), Bit 2 = UV (User Verified) — BOTH required!
    if (flags & 0x05) != 0x05 {
        return None;
    }
    let sign_count =
        u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    // Note: during re-verification on `decapod validate`, `signer.sign_count` may already equal
    // `sign_count` (updated when the receipt was consumed). Strict monotonic increase (`>`) is
    // enforced at live ceremony acceptance time; re-verification requires `sign_count >= signer.sign_count`
    // when both are non-zero (preventing rollback to older counter values).
    if signer.sign_count > 0 && sign_count > 0 && sign_count < signer.sign_count {
        return None;
    }

    // 3. Verify ECDSA P-256 ASN.1 DER signature over `authData || SHA-256(clientDataJSON)`
    let signature = base64url_decode(&approval.signature).ok()?;
    if signature.is_empty() || signature.len() > 128 {
        return None;
    }
    let client_data_hash = Sha256::digest(&client_data_raw);
    let mut signed_payload = Vec::with_capacity(auth_data.len() + 32);
    signed_payload.extend_from_slice(&auth_data);
    signed_payload.extend_from_slice(client_data_hash.as_slice());

    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &pubkey)
        .verify(&signed_payload, &signature)
        .ok()?;

    Some((approval, sign_count))
}

/// Check if an envelope JSON looks like a `decapod.repository-policy-approval.v2` WebAuthn receipt.
pub fn is_webauthn_approval_envelope(envelope_bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct SchemaProbe {
        schema: Option<String>,
    }
    serde_json::from_slice::<SchemaProbe>(envelope_bytes)
        .ok()
        .and_then(|p| p.schema)
        .is_some_and(|s| s == WEBAUTHN_APPROVAL_SCHEMA)
}

/// Convert a verified WebAuthn approval record into `VerifiedReceiptDetails`.
pub fn verified_receipt_from_webauthn(
    subject: &ResolvedTransitionSubject,
    scope: &str,
    approval: &WebAuthnSignedApproval,
    envelope_bytes: &[u8],
) -> Result<VerifiedReceiptDetails, DecapodError> {
    let envelope_str = String::from_utf8(envelope_bytes.to_vec()).map_err(|_| {
        DecapodError::ValidationError(
            "POLICY_APPROVAL_ENVELOPE_INVALID: WebAuthn receipt must be valid UTF-8 JSON".into(),
        )
    })?;
    let receipt_digest = format!("sha256:{:x}", Sha256::digest(envelope_bytes));
    Ok(VerifiedReceiptDetails {
        human_decision_maker: format!("webauthn:{}", approval.key_id),
        authority_basis: WEBAUTHN_AUTHORITY_BASIS.to_string(),
        repo: subject.repo.clone(),
        base_sha: subject.base_sha.clone(),
        head_sha: subject.head_sha.clone(),
        tree_oid: subject.tree_oid.clone(),
        transition_id: subject.transition_id.clone(),
        scope: scope.to_string(),
        issued_at_epoch: approval.issued_at,
        expires_at_epoch: approval.expires_at,
        receipt_digest,
        signed_envelope_json: Some(envelope_str),
        cloud_decision_id: None,
        github_pr_number: None,
        github_review_id: None,
    })
}

// ---------------------------------------------------------------------------
// Bounded Pure-Rust CBOR Decoder for WebAuthn `attestationObject` & COSE_Key
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum CborValue {
    Uint(u64),
    NegInt(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array,
    Map(Vec<(CborValue, CborValue)>),
    Simple,
}

struct CborCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CborCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_byte(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_slice(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn read_arg(&mut self, addl: u8) -> Option<u64> {
        match addl {
            0..=23 => Some(u64::from(addl)),
            24 => Some(u64::from(self.read_byte()?)),
            25 => {
                let s = self.read_slice(2)?;
                Some(u64::from(u16::from_be_bytes([s[0], s[1]])))
            }
            26 => {
                let s = self.read_slice(4)?;
                Some(u64::from(u32::from_be_bytes([s[0], s[1], s[2], s[3]])))
            }
            27 => {
                let s = self.read_slice(8)?;
                Some(u64::from_be_bytes([
                    s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
                ]))
            }
            _ => None, // indefinite-length rejected fail-closed
        }
    }

    fn read_value(&mut self, depth: usize) -> Option<CborValue> {
        if depth > MAX_CBOR_DEPTH {
            return None;
        }
        let initial = self.read_byte()?;
        let major = initial >> 5;
        let addl = initial & 0x1f;
        match major {
            0 => Some(CborValue::Uint(self.read_arg(addl)?)),
            1 => {
                let n = self.read_arg(addl)?;
                Some(CborValue::NegInt(-1i128 - i128::from(n)))
            }
            2 => {
                let len = usize::try_from(self.read_arg(addl)?).ok()?;
                if len > MAX_ENVELOPE_BYTES {
                    return None;
                }
                Some(CborValue::Bytes(self.read_slice(len)?.to_vec()))
            }
            3 => {
                let len = usize::try_from(self.read_arg(addl)?).ok()?;
                if len > MAX_ENVELOPE_BYTES {
                    return None;
                }
                let s = std::str::from_utf8(self.read_slice(len)?).ok()?;
                Some(CborValue::Text(s.to_string()))
            }
            4 => {
                let count = usize::try_from(self.read_arg(addl)?).ok()?;
                if count > 256 {
                    return None;
                }
                for _ in 0..count {
                    let _ = self.read_value(depth + 1)?;
                }
                Some(CborValue::Array)
            }
            5 => {
                let count = usize::try_from(self.read_arg(addl)?).ok()?;
                if count > 256 {
                    return None;
                }
                let mut pairs = Vec::with_capacity(count);
                for _ in 0..count {
                    let k = self.read_value(depth + 1)?;
                    let v = self.read_value(depth + 1)?;
                    pairs.push((k, v));
                }
                Some(CborValue::Map(pairs))
            }
            6 => {
                let _tag = self.read_arg(addl)?;
                self.read_value(depth + 1)
            }
            7 => {
                match addl {
                    0..=23 => {}
                    24 => {
                        self.read_byte()?;
                    }
                    25 => {
                        self.read_slice(2)?;
                    }
                    26 => {
                        self.read_slice(4)?;
                    }
                    27 => {
                        self.read_slice(8)?;
                    }
                    _ => return None,
                }
                Some(CborValue::Simple)
            }
            _ => None,
        }
    }
}

/// Extract `(credential_id_bytes, uncompressed_p256_pubkey_65_bytes, sign_count)` from a
/// WebAuthn `attestationObject` CBOR payload, enforcing `rpIdHash`, `UP=1`, `UV=1`, and `AT=1`.
pub fn parse_webauthn_attestation_p256(
    attestation_object: &[u8],
    expected_rp_id: &str,
) -> Result<(Vec<u8>, [u8; 65], u32), DecapodError> {
    let mut cursor = CborCursor::new(attestation_object);
    let root = cursor.read_value(0).ok_or_else(|| {
        DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: malformed CBOR attestationObject".into(),
        )
    })?;
    let CborValue::Map(entries) = root else {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: attestationObject must be a CBOR map".into(),
        ));
    };
    let auth_data = entries
        .into_iter()
        .find_map(|(k, v)| match (k, v) {
            (CborValue::Text(name), CborValue::Bytes(bytes)) if name == "authData" => Some(bytes),
            _ => None,
        })
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "WEBAUTHN_ENROLL_INVALID: missing authData in attestationObject".into(),
            )
        })?;

    if auth_data.len() < 55 {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: authData too short for attested credential data".into(),
        ));
    }
    let expected_rp_hash = Sha256::digest(expected_rp_id.as_bytes());
    if !constant_time_eq(&auth_data[0..32], expected_rp_hash.as_slice()) {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: rpIdHash mismatch".into(),
        ));
    }
    let flags = auth_data[32];
    // Require UP (0x01) + UV (0x04) + AT (0x40)
    if (flags & 0x45) != 0x45 {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_UV_REQUIRED: registration requires user presence (UP), user verification (UV), and attested credential data (AT)".into(),
        ));
    }
    let sign_count =
        u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    let cred_id_len = usize::from(u16::from_be_bytes([auth_data[53], auth_data[54]]));
    if cred_id_len == 0 || cred_id_len > 1024 || auth_data.len() < 55 + cred_id_len + 1 {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: invalid credentialId length".into(),
        ));
    }
    let cred_id = auth_data[55..55 + cred_id_len].to_vec();
    let cose_bytes = &auth_data[55 + cred_id_len..];
    let mut cose_cursor = CborCursor::new(cose_bytes);
    let cose = cose_cursor.read_value(0).ok_or_else(|| {
        DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: malformed COSE credentialPublicKey".into(),
        )
    })?;
    let CborValue::Map(cose_map) = cose else {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: COSE public key must be a CBOR map".into(),
        ));
    };

    let mut kty = None;
    let mut alg = None;
    let mut crv = None;
    let mut x_coord: Option<Vec<u8>> = None;
    let mut y_coord: Option<Vec<u8>> = None;

    for (k, v) in cose_map {
        match (k, v) {
            (CborValue::Uint(1), CborValue::Uint(val)) => kty = Some(val),
            (CborValue::Uint(3), CborValue::NegInt(val)) => alg = Some(val),
            (CborValue::NegInt(-1), CborValue::Uint(val)) => crv = Some(val),
            (CborValue::NegInt(-2), CborValue::Bytes(b)) => x_coord = Some(b),
            (CborValue::NegInt(-3), CborValue::Bytes(b)) => y_coord = Some(b),
            _ => {}
        }
    }

    if kty != Some(2) || alg != Some(-7) || crv != Some(1) {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_UNSUPPORTED_ALG: only COSE ES256 (EC2 P-256, alg=-7) credentials are supported".into(),
        ));
    }
    let (Some(x), Some(y)) = (x_coord, y_coord) else {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: COSE P-256 public key missing X/Y coordinates".into(),
        ));
    };
    if x.len() != 32 || y.len() != 32 {
        return Err(DecapodError::ValidationError(
            "WEBAUTHN_ENROLL_INVALID: COSE P-256 X/Y coordinates must be 32 bytes each".into(),
        ));
    }
    let mut pubkey = [0u8; 65];
    pubkey[0] = 0x04;
    pubkey[1..33].copy_from_slice(&x);
    pubkey[33..65].copy_from_slice(&y);
    Ok((cred_id, pubkey, sign_count))
}

/// Build a canonical CBOR `attestationObject` containing an ES256 P-256 key (used by tests).
pub fn encode_cose_p256_auth_data(
    rp_id: &str,
    flags: u8,
    sign_count: u32,
    cred_id: &[u8],
    uncompressed_pubkey_65: &[u8; 65],
) -> Vec<u8> {
    let mut auth_data = Vec::new();
    auth_data.extend_from_slice(Sha256::digest(rp_id.as_bytes()).as_slice());
    auth_data.push(flags);
    auth_data.extend_from_slice(&sign_count.to_be_bytes());
    auth_data.extend_from_slice(&[0u8; 16]); // AAGUID
    auth_data.extend_from_slice(&(cred_id.len() as u16).to_be_bytes());
    auth_data.extend_from_slice(cred_id);
    // CBOR map(5): { 1: 2, 3: -7, -1: 1, -2: bstr(32), -3: bstr(32) }
    auth_data.push(0xa5);
    auth_data.extend_from_slice(&[0x01, 0x02]); // 1: 2 (EC2)
    auth_data.extend_from_slice(&[0x03, 0x26]); // 3: -7 (ES256)
    auth_data.extend_from_slice(&[0x20, 0x01]); // -1: 1 (P-256)
    auth_data.extend_from_slice(&[0x21, 0x58, 0x20]); // -2: bstr(32)
    auth_data.extend_from_slice(&uncompressed_pubkey_65[1..33]);
    auth_data.extend_from_slice(&[0x22, 0x58, 0x20]); // -3: bstr(32)
    auth_data.extend_from_slice(&uncompressed_pubkey_65[33..65]);
    auth_data
}

/// Wrap raw `authData` bytes inside a minimal CBOR `attestationObject` (`{"fmt":"none","authData":...}`).
pub fn encode_none_attestation_object(auth_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(auth_data.len() + 32);
    out.push(0xa2); // map(2)
    out.push(0x63); // tstr(3) "fmt"
    out.extend_from_slice(b"fmt");
    out.push(0x64); // tstr(4) "none"
    out.extend_from_slice(b"none");
    out.push(0x68); // tstr(8) "authData"
    out.extend_from_slice(b"authData");
    if auth_data.len() < 24 {
        out.push(0x40 | (auth_data.len() as u8));
    } else if auth_data.len() <= u8::MAX as usize {
        out.push(0x58);
        out.push(auth_data.len() as u8);
    } else {
        out.push(0x59);
        out.extend_from_slice(&(auth_data.len() as u16).to_be_bytes());
    }
    out.extend_from_slice(auth_data);
    out
}

// ---------------------------------------------------------------------------
// Local Maintainer Signer Store Persistence (mode 0600, atomic write)
// ---------------------------------------------------------------------------

fn write_private_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), DecapodError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension(format!("json.tmp.{}", crate::core::ulid::new_ulid()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).map_err(DecapodError::IoError)?;
        file.write_all(bytes).map_err(DecapodError::IoError)?;
        file.sync_all().map_err(DecapodError::IoError)?;
    }
    std::fs::rename(&tmp, path).map_err(DecapodError::IoError)?;
    Ok(())
}

fn load_or_empty_local_signers(path: &Path) -> Result<PolicySignersStore, DecapodError> {
    if !path.exists() {
        return Ok(PolicySignersStore {
            schema: SIGNERS_SCHEMA.to_string(),
            keys: BTreeMap::new(),
            webauthn_keys: BTreeMap::new(),
        });
    }
    let meta = std::fs::symlink_metadata(path).map_err(DecapodError::IoError)?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_SIGNERS_BYTES as u64 {
        return Err(DecapodError::ValidationError(
            "POLICY_APPROVAL_SIGNERS_INVALID: local maintainer-signers.json is unsafe or oversized"
                .into(),
        ));
    }
    let bytes = std::fs::read(path).map_err(DecapodError::IoError)?;
    let store = serde_json::from_slice::<PolicySignersStore>(&bytes).map_err(|e| {
        DecapodError::ValidationError(format!(
            "POLICY_APPROVAL_SIGNERS_INVALID: failed parsing local maintainer-signers.json: {e}"
        ))
    })?;
    if store.schema != SIGNERS_SCHEMA {
        return Err(DecapodError::ValidationError(
            "POLICY_APPROVAL_SIGNERS_INVALID: unexpected schema in maintainer-signers.json".into(),
        ));
    }
    Ok(store)
}

fn save_local_webauthn_key(
    path: &Path,
    key_id: &str,
    signer: WebAuthnSignerKey,
) -> Result<PolicySignersStore, DecapodError> {
    let mut store = load_or_empty_local_signers(path)?;
    store.webauthn_keys.insert(key_id.to_string(), signer);
    let encoded = serde_json::to_vec_pretty(&store).map_err(|e| {
        DecapodError::ValidationError(format!("POLICY_APPROVAL_SERIALIZE_ERROR: {e}"))
    })?;
    write_private_file_atomic(path, &encoded)?;
    Ok(store)
}

fn update_local_sign_count(path: &Path, key_id: &str, new_sign_count: u32) {
    if new_sign_count == 0 || !path.exists() {
        return;
    }
    if let Ok(mut store) = load_or_empty_local_signers(path)
        && let Some(entry) = store.webauthn_keys.get_mut(key_id)
        && new_sign_count > entry.sign_count
    {
        entry.sign_count = new_sign_count;
        if let Ok(encoded) = serde_json::to_vec_pretty(&store) {
            let _ = write_private_file_atomic(path, &encoded);
        }
    }
}

// ---------------------------------------------------------------------------
// Daemonless Hardened Loopback Approval Ceremony Server
// ---------------------------------------------------------------------------

/// Configuration for a local WebAuthn operator-authorization ceremony.
#[derive(Debug, Clone)]
pub struct LocalApprovalConfig {
    pub requesting_agent: String,
    pub scope: String,
    pub rationale: String,
    pub consequences: String,
    pub proof_relevant_changed_paths: Vec<String>,
    pub expires_in_seconds: u64,
    pub timeout_seconds: u64,
    pub bind_port: u16,
    pub no_browser: bool,
}

/// Active ephemeral loopback approval session (closes immediately when `wait_for_decision` returns).
pub struct LocalApprovalSession {
    listener: TcpListener,
    workspace: PathBuf,
    subject: ResolvedTransitionSubject,
    config: LocalApprovalConfig,
    request_id: String,
    port: u16,
    origin: String,
    approval_url: String,
    page_token: String,
    challenge_nonce: String,
    registration_nonce: String,
    issued_at: i64,
    expires_at: i64,
    repo_signers_pinned: bool,
}

impl LocalApprovalSession {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn approval_url(&self) -> &str {
        &self.approval_url
    }

    pub fn page_token(&self) -> &str {
        &self.page_token
    }

    pub fn challenge_nonce(&self) -> &str {
        &self.challenge_nonce
    }

    pub fn registration_nonce(&self) -> &str {
        &self.registration_nonce
    }

    pub fn issued_at(&self) -> i64 {
        self.issued_at
    }

    pub fn expires_at(&self) -> i64 {
        self.expires_at
    }

    pub fn repo_signers_pinned(&self) -> bool {
        self.repo_signers_pinned
    }

    /// Start the ephemeral loopback approval session bound to `127.0.0.1:<bind_port>`.
    pub fn start(
        workspace: &Path,
        subject: ResolvedTransitionSubject,
        config: LocalApprovalConfig,
    ) -> Result<Self, DecapodError> {
        if config.expires_in_seconds == 0 || config.expires_in_seconds > MAX_APPROVAL_SECONDS as u64
        {
            return Err(DecapodError::ValidationError(format!(
                "POLICY_APPROVAL_EXPIRY_INVALID: --expires-in-seconds must be between 1 and {MAX_APPROVAL_SECONDS}"
            )));
        }
        if config.timeout_seconds == 0 || config.timeout_seconds > 600 {
            return Err(DecapodError::ValidationError(
                "POLICY_APPROVAL_TIMEOUT_INVALID: --timeout-seconds must be between 1 and 600"
                    .into(),
            ));
        }

        let listener = TcpListener::bind(("127.0.0.1", config.bind_port)).map_err(|e| {
            DecapodError::ValidationError(format!(
                "LOCAL_APPROVAL_BIND_FAILED: failed binding 127.0.0.1:{}: {e}",
                config.bind_port
            ))
        })?;
        listener
            .set_nonblocking(true)
            .map_err(DecapodError::IoError)?;
        let port = listener.local_addr().map_err(DecapodError::IoError)?.port();
        let request_id = crate::core::ulid::new_ulid();
        let origin = format!("http://localhost:{port}");
        let approval_url = format!("{origin}/approve/{request_id}");
        let page_token = random_hex_32()?;
        let challenge_nonce = random_hex_32()?;
        let registration_nonce = random_hex_32()?;
        let issued_at = time::OffsetDateTime::now_utc().unix_timestamp();
        let expires_at = issued_at.saturating_add(config.expires_in_seconds as i64);
        let repo_signers_pinned = has_repo_pinned_signers(workspace, &subject.base_sha);

        Ok(Self {
            listener,
            workspace: workspace.to_path_buf(),
            subject,
            config,
            request_id,
            port,
            origin,
            approval_url,
            page_token,
            challenge_nonce,
            registration_nonce,
            issued_at,
            expires_at,
            repo_signers_pinned,
        })
    }

    fn current_signers_store(&self) -> Option<PolicySignersStore> {
        let bytes = load_trusted_signers(&self.workspace, &self.subject.base_sha, false).ok()?;
        serde_json::from_slice::<PolicySignersStore>(&bytes).ok()
    }

    /// Block until the human authorizes with WebAuthn `UV=1`, explicitly denies, or the bounded
    /// ceremony timeout elapses. Consumes `self` so the listener socket is always closed on return.
    pub fn wait_for_decision(self) -> Result<VerifiedReceiptDetails, DecapodError> {
        let deadline = Instant::now() + Duration::from_secs(self.config.timeout_seconds);
        let mut session = self;
        loop {
            if Instant::now() >= deadline {
                return Err(DecapodError::ValidationError(format!(
                    "POLICY_APPROVAL_TIMED_OUT: local approval ceremony timed out after {}s without human authorization (request_id={}, transition_id={})",
                    session.config.timeout_seconds,
                    session.request_id,
                    session.subject.transition_id
                )));
            }
            match session.listener.accept() {
                Ok((mut stream, _addr)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    match session.handle_connection(&mut stream) {
                        ConnectionOutcome::Continue => {}
                        ConnectionOutcome::Approved(verified) => return Ok(*verified),
                        ConnectionOutcome::Denied(reason) => {
                            return Err(DecapodError::ValidationError(format!(
                                "POLICY_APPROVAL_DENIED_BY_HUMAN: maintainer denied transition '{}' ({reason})",
                                session.subject.transition_id
                            )));
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) => {
                    return Err(DecapodError::IoError(err));
                }
            }
        }
    }

    fn handle_connection(&mut self, stream: &mut TcpStream) -> ConnectionOutcome {
        let Some(req) = read_bounded_http_request(stream) else {
            send_http_json(stream, 400, r#"{"error":"malformed_request"}"#);
            return ConnectionOutcome::Continue;
        };

        // Strict Host header validation (blocks DNS rebinding)
        let allowed_host_localhost = format!("localhost:{}", self.port);
        let allowed_host_loopback = format!("127.0.0.1:{}", self.port);
        let Some(host) = req.header("host") else {
            send_http_json(stream, 403, r#"{"error":"host_header_required"}"#);
            return ConnectionOutcome::Continue;
        };
        if !host.eq_ignore_ascii_case(&allowed_host_localhost)
            && !host.eq_ignore_ascii_case(&allowed_host_loopback)
        {
            send_http_json(stream, 403, r#"{"error":"invalid_host_header"}"#);
            return ConnectionOutcome::Continue;
        }

        let approve_page_path = format!("/approve/{}", self.request_id);
        let request_api_path = format!("/api/v1/request/{}", self.request_id);
        let enroll_api_path = format!("/api/v1/enroll/{}", self.request_id);
        let approve_api_path = format!("/api/v1/approve/{}", self.request_id);
        let deny_api_path = format!("/api/v1/deny/{}", self.request_id);

        // Redirect 127.0.0.1 -> localhost so WebAuthn rpId="localhost" always matches
        if req.method == "GET"
            && req.path == approve_page_path
            && host.eq_ignore_ascii_case(&allowed_host_loopback)
        {
            send_http_redirect(stream, &self.approval_url);
            return ConnectionOutcome::Continue;
        }

        if req.method == "GET" && req.path == approve_page_path {
            let html = render_approval_html(&self.request_id, &self.page_token);
            send_http_html(stream, 200, &html);
            return ConnectionOutcome::Continue;
        }

        if req.method == "GET" && req.path == request_api_path {
            if !self.verify_same_origin_get(&req) {
                send_http_json(stream, 403, r#"{"error":"origin_or_token_denied"}"#);
                return ConnectionOutcome::Continue;
            }
            let payload = self.build_request_metadata_json();
            send_http_json(stream, 200, &payload);
            return ConnectionOutcome::Continue;
        }

        if req.method == "POST"
            && (req.path == enroll_api_path
                || req.path == approve_api_path
                || req.path == deny_api_path)
        {
            if !self.verify_same_origin_post(&req) {
                send_http_json(stream, 403, r#"{"error":"csrf_or_origin_denied"}"#);
                return ConnectionOutcome::Continue;
            }
            if req.path == enroll_api_path {
                self.handle_enroll(stream, &req.body);
                return ConnectionOutcome::Continue;
            }
            if req.path == approve_api_path {
                return self.handle_approve(stream, &req.body);
            }
            if req.path == deny_api_path {
                #[derive(Deserialize, Default)]
                struct DenyBody {
                    #[serde(default)]
                    reason: String,
                }
                let reason = serde_json::from_slice::<DenyBody>(&req.body)
                    .ok()
                    .map(|b| b.reason.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "explicit maintainer denial".to_string());
                send_http_json(stream, 200, r#"{"status":"denied"}"#);
                return ConnectionOutcome::Denied(reason);
            }
        }

        send_http_json(stream, 404, r#"{"error":"not_found"}"#);
        ConnectionOutcome::Continue
    }

    fn verify_same_origin_get(&self, req: &HttpRequest) -> bool {
        let Some(token) = req.header("x-decapod-approval-token") else {
            return false;
        };
        if !constant_time_eq(token.as_bytes(), self.page_token.as_bytes()) {
            return false;
        }
        if let Some(sfs) = req.header("sec-fetch-site")
            && !matches!(sfs.to_ascii_lowercase().as_str(), "same-origin" | "none")
        {
            return false;
        }
        true
    }

    fn verify_same_origin_post(&self, req: &HttpRequest) -> bool {
        let Some(token) = req.header("x-decapod-approval-token") else {
            return false;
        };
        if !constant_time_eq(token.as_bytes(), self.page_token.as_bytes()) {
            return false;
        }
        let Some(origin) = req.header("origin") else {
            return false;
        };
        if origin != self.origin {
            return false;
        }
        if let Some(sfs) = req.header("sec-fetch-site")
            && !matches!(sfs.to_ascii_lowercase().as_str(), "same-origin" | "none")
        {
            return false;
        }
        true
    }

    fn build_request_metadata_json(&self) -> String {
        let store = self.current_signers_store();
        let allow_credentials: Vec<serde_json::Value> = store
            .as_ref()
            .map(|s| {
                s.webauthn_keys
                    .iter()
                    .map(|(key_id, k)| {
                        serde_json::json!({
                            "key_id": key_id,
                            "credential_id": k.credential_id,
                            "rp_id": k.rp_id,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let approval_challenge = webauthn_approval_challenge_digest(
            &self.config.scope,
            &self.subject.transition_id,
            &self.subject.base_sha,
            &self.subject.head_sha,
            &self.subject.tree_oid,
            &self.challenge_nonce,
            self.issued_at,
            self.expires_at,
        )
        .map(|d| base64url_encode(&d))
        .unwrap_or_default();

        let enrollment_challenge = webauthn_registration_challenge_digest(
            &self.request_id,
            &self.subject.transition_id,
            &self.registration_nonce,
        )
        .map(|d| base64url_encode(&d))
        .unwrap_or_default();

        let can_enroll_local = !self.repo_signers_pinned && allow_credentials.is_empty();

        serde_json::json!({
            "request_id": self.request_id,
            "repo": self.subject.repo,
            "scope": self.config.scope,
            "requesting_agent": self.config.requesting_agent,
            "transition_id": self.subject.transition_id,
            "base_sha": self.subject.base_sha,
            "head_sha": self.subject.head_sha,
            "tree_oid": self.subject.tree_oid,
            "rationale": self.config.rationale,
            "consequences": self.config.consequences,
            "proof_relevant_changed_paths": self.config.proof_relevant_changed_paths,
            "issued_at": self.issued_at,
            "expires_at": self.expires_at,
            "rp_id": DEFAULT_RP_ID,
            "origin": self.origin,
            "approval_challenge": approval_challenge,
            "enrollment_challenge": enrollment_challenge,
            "repo_signers_pinned": self.repo_signers_pinned,
            "can_enroll_local": can_enroll_local,
            "allow_credentials": allow_credentials,
        })
        .to_string()
    }

    fn handle_enroll(&mut self, stream: &mut TcpStream, body: &[u8]) {
        if self.repo_signers_pinned {
            send_http_json(
                stream,
                403,
                r#"{"error":"repo_signers_pinned","message":"Repository pins signers on protected base branch; local enrollment is disabled."}"#,
            );
            return;
        }
        #[derive(Deserialize)]
        struct EnrollPayload {
            key_id: Option<String>,
            client_data_json: String,
            attestation_object: String,
        }
        let Ok(payload) = serde_json::from_slice::<EnrollPayload>(body) else {
            send_http_json(stream, 400, r#"{"error":"invalid_enroll_payload"}"#);
            return;
        };
        let key_id = payload
            .key_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("maintainer-passkey")
            .to_string();
        if !is_valid_key_id(&key_id) {
            send_http_json(stream, 400, r#"{"error":"invalid_key_id"}"#);
            return;
        }

        // Verify registration clientDataJSON
        let Ok(client_data_raw) = base64url_decode(&payload.client_data_json) else {
            send_http_json(stream, 400, r#"{"error":"invalid_client_data_b64"}"#);
            return;
        };
        let Ok(client_data) = serde_json::from_slice::<WebAuthnClientData>(&client_data_raw) else {
            send_http_json(stream, 400, r#"{"error":"invalid_client_data_json"}"#);
            return;
        };
        let Ok(expected_challenge) = webauthn_registration_challenge_digest(
            &self.request_id,
            &self.subject.transition_id,
            &self.registration_nonce,
        ) else {
            send_http_json(stream, 500, r#"{"error":"challenge_error"}"#);
            return;
        };
        if client_data.kind != "webauthn.create"
            || client_data.origin != self.origin
            || client_data.cross_origin == Some(true)
            || client_data.challenge != base64url_encode(&expected_challenge)
        {
            send_http_json(
                stream,
                403,
                r#"{"error":"registration_challenge_mismatch"}"#,
            );
            return;
        }

        let Ok(att_bytes) = base64url_decode(&payload.attestation_object) else {
            send_http_json(stream, 400, r#"{"error":"invalid_attestation_b64"}"#);
            return;
        };
        let (cred_id, pubkey, sign_count) =
            match parse_webauthn_attestation_p256(&att_bytes, DEFAULT_RP_ID) {
                Ok(parsed) => parsed,
                Err(e) => {
                    let msg =
                        serde_json::json!({"error":"attestation_rejected","message":e.to_string()})
                            .to_string();
                    send_http_json(stream, 403, &msg);
                    return;
                }
            };

        let Some(local_path) = local_maintainer_signers_path() else {
            send_http_json(stream, 500, r#"{"error":"home_dir_unavailable"}"#);
            return;
        };
        let credential_id_b64 = base64url_encode(&cred_id);
        let signer = WebAuthnSignerKey {
            credential_id: credential_id_b64.clone(),
            public_key_hex: encode_hex_lower(&pubkey),
            rp_id: DEFAULT_RP_ID.to_string(),
            sign_count,
            enrolled_at: Some(time::OffsetDateTime::now_utc().unix_timestamp()),
        };
        if let Err(e) = save_local_webauthn_key(&local_path, &key_id, signer) {
            let msg =
                serde_json::json!({"error":"signer_store_write_failed","message":e.to_string()})
                    .to_string();
            send_http_json(stream, 500, &msg);
            return;
        }

        // Rotate registration_nonce so enrollment cannot be replayed
        if let Ok(next_nonce) = random_hex_32() {
            self.registration_nonce = next_nonce;
        }

        let resp = serde_json::json!({
            "status": "enrolled",
            "key_id": key_id,
            "credential_id": credential_id_b64,
        })
        .to_string();
        send_http_json(stream, 200, &resp);
    }

    fn handle_approve(&mut self, stream: &mut TcpStream, body: &[u8]) -> ConnectionOutcome {
        #[derive(Deserialize)]
        struct ApprovePayload {
            credential_id: String,
            authenticator_data: String,
            client_data_json: String,
            signature: String,
        }
        let Ok(payload) = serde_json::from_slice::<ApprovePayload>(body) else {
            send_http_json(stream, 400, r#"{"error":"invalid_approve_payload"}"#);
            return ConnectionOutcome::Continue;
        };

        let Ok(signers_bytes) =
            load_trusted_signers(&self.workspace, &self.subject.base_sha, false)
        else {
            send_http_json(
                stream,
                403,
                r#"{"error":"no_trusted_signers","message":"No trusted WebAuthn maintainer passkey is enrolled."}"#,
            );
            return ConnectionOutcome::Continue;
        };
        let Ok(signers) = serde_json::from_slice::<PolicySignersStore>(&signers_bytes) else {
            send_http_json(stream, 500, r#"{"error":"invalid_signers_store"}"#);
            return ConnectionOutcome::Continue;
        };
        let Some((key_id, signer_entry)) = signers
            .webauthn_keys
            .iter()
            .find(|(_, k)| k.credential_id == payload.credential_id)
        else {
            send_http_json(
                stream,
                403,
                r#"{"error":"unknown_credential","message":"Credential is not in trusted maintainer signers."}"#,
            );
            return ConnectionOutcome::Continue;
        };

        let envelope = WebAuthnSignedApproval {
            schema: WEBAUTHN_APPROVAL_SCHEMA.to_string(),
            key_id: key_id.clone(),
            credential_id: payload.credential_id,
            transition_id: self.subject.transition_id.clone(),
            base_sha: self.subject.base_sha.clone(),
            head_sha: self.subject.head_sha.clone(),
            tree_oid: self.subject.tree_oid.clone(),
            scope: self.config.scope.clone(),
            challenge_nonce: self.challenge_nonce.clone(),
            origin: self.origin.clone(),
            issued_at: self.issued_at,
            expires_at: self.expires_at,
            authenticator_data: payload.authenticator_data,
            client_data_json: payload.client_data_json,
            signature: payload.signature,
        };
        let Ok(envelope_bytes) = serde_json::to_vec(&envelope) else {
            send_http_json(stream, 500, r#"{"error":"envelope_serialize_failed"}"#);
            return ConnectionOutcome::Continue;
        };

        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let Some((verified_approval, observed_sign_count)) = verify_webauthn_approval_record(
            &signers_bytes,
            &envelope_bytes,
            &self.subject.transition_id,
            Some((
                &self.config.scope,
                &self.subject.base_sha,
                &self.subject.head_sha,
                &self.subject.tree_oid,
            )),
            now,
        ) else {
            send_http_json(
                stream,
                403,
                r#"{"error":"assertion_verification_failed","message":"WebAuthn UV=1/UP=1 cryptographic assertion verification failed."}"#,
            );
            return ConnectionOutcome::Continue;
        };

        // Strict monotonic signCount enforcement on live ceremony acceptance
        if signer_entry.sign_count > 0
            && observed_sign_count > 0
            && observed_sign_count <= signer_entry.sign_count
        {
            send_http_json(
                stream,
                403,
                r#"{"error":"sign_count_regression","message":"Authenticator signCount did not advance; possible cloned authenticator or replay."}"#,
            );
            return ConnectionOutcome::Continue;
        }

        if !self.repo_signers_pinned
            && let Some(local_path) = local_maintainer_signers_path()
        {
            update_local_sign_count(&local_path, key_id, observed_sign_count);
        }

        let Ok(verified) = verified_receipt_from_webauthn(
            &self.subject,
            &self.config.scope,
            &verified_approval,
            &envelope_bytes,
        ) else {
            send_http_json(stream, 500, r#"{"error":"receipt_build_failed"}"#);
            return ConnectionOutcome::Continue;
        };

        let resp = serde_json::json!({
            "status": "approved",
            "human_decision_maker": verified.human_decision_maker,
            "transition_id": verified.transition_id,
            "receipt_digest": verified.receipt_digest,
            "expires_at_epoch": verified.expires_at_epoch,
        })
        .to_string();
        send_http_json(stream, 200, &resp);
        ConnectionOutcome::Approved(Box::new(verified))
    }
}

enum ConnectionOutcome {
    Continue,
    Approved(Box<VerifiedReceiptDetails>),
    Denied(String),
}

/// Detect whether launching a local desktop browser is safe and expected.
pub fn should_auto_open_browser(no_browser_flag: bool) -> bool {
    if no_browser_flag
        || std::env::var("DECAPOD_TEST_MODE").as_deref() == Ok("1")
        || std::env::var("DECAPOD_NO_BROWSER")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        || std::env::var("DECAPOD_HEADLESS")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        || std::env::var_os("SSH_CONNECTION").is_some()
        || std::env::var_os("SSH_TTY").is_some()
    {
        return false;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return false;
        }
    }
    true
}

/// Attempt to open `url` in the user's desktop browser when not headless.
pub fn try_open_approval_browser(url: &str, no_browser_flag: bool) -> bool {
    if !should_auto_open_browser(no_browser_flag) {
        return false;
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

// ---------------------------------------------------------------------------
// Minimal Bounded HTTP/1.1 Loopback Parser & Responses
// ---------------------------------------------------------------------------

struct HttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn read_bounded_http_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_HTTP_REQUEST_BYTES {
            return None;
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };

    let header_text = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let raw_target = parts.next()?;
    let path = raw_target.split('?').next()?.to_string();

    let mut headers = Vec::new();
    let mut content_length: usize = 0;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':')?;
        let key = k.trim().to_string();
        let val = v.trim().to_string();
        if key.eq_ignore_ascii_case("content-length") {
            content_length = val.parse::<usize>().ok()?;
            if content_length > MAX_HTTP_REQUEST_BYTES {
                return None;
            }
        }
        headers.push((key, val));
    }

    let body_start = header_end + 4;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = stream.read(&mut chunk[..to_read]).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    Some(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Error",
    }
}

fn send_http_json(stream: &mut TcpStream, status: u16, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        status_reason(status),
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn send_http_redirect(stream: &mut TcpStream, location: &str) {
    let response = format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn send_http_html(stream: &mut TcpStream, status: u16, body: &str) {
    let csp = "default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";
    let response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: {csp}\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        status_reason(status),
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn render_approval_html(request_id: &str, page_token: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Decapod Policy Transition Authorization</title>
<style>
  :root {{ color-scheme: light dark; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; }}
  body {{ max-width: 720px; margin: 2rem auto; padding: 0 1.25rem; line-height: 1.5; }}
  .card {{ border: 1px solid rgba(128,128,128,.35); border-radius: 12px; padding: 1.5rem; }}
  h1 {{ margin-top: 0; font-size: 1.35rem; }}
  dl {{ display: grid; grid-template-columns: 165px 1fr; gap: .45rem .9rem; margin: 1rem 0; }}
  dt {{ font-weight: 600; opacity: .78; }}
  dd {{ margin: 0; word-break: break-all; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .88rem; }}
  ul {{ margin: .3rem 0 1rem; padding-left: 1.25rem; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .85rem; }}
  .actions {{ display: flex; gap: .75rem; margin-top: 1.25rem; flex-wrap: wrap; }}
  button {{ padding: .65rem 1.15rem; border-radius: 8px; border: 1px solid transparent; font-weight: 600; cursor: pointer; font-size: .95rem; }}
  #approve-btn {{ background: #146c43; color: #fff; }}
  #deny-btn {{ background: transparent; border-color: #b02a37; color: #dc3545; }}
  button:disabled {{ opacity: .55; cursor: not-allowed; }}
  #status {{ margin-top: 1rem; padding: .75rem; border-radius: 8px; display: none; white-space: pre-wrap; }}
  .ok {{ background: rgba(20,108,67,.16); border: 1px solid #146c43; }}
  .err {{ background: rgba(220,53,69,.14); border: 1px solid #dc3545; }}
</style>
</head>
<body>
<div class="card">
  <h1>Decapod Maintainer Authorization</h1>
  <p>An agent requested authorization for a bounded repository policy transition. Verification uses your local hardware/platform Passkey (Touch ID / Windows Hello / FIDO2) with mandatory user verification.</p>
  <dl id="details"></dl>
  <div id="paths-wrap" style="display:none"><strong>Proof-relevant changed paths:</strong><ul id="paths"></ul></div>
  <div class="actions">
    <button id="approve-btn" disabled>Loading…</button>
    <button id="deny-btn" disabled>Deny Transition</button>
  </div>
  <div id="status"></div>
</div>
<script>
const REQUEST_ID = {request_id_json};
const PAGE_TOKEN = {page_token_json};
const headers = {{ "X-Decapod-Approval-Token": PAGE_TOKEN, "Content-Type": "application/json" }};

function b64uToBytes(s) {{
  const pad = s.length % 4 ? '='.repeat(4 - (s.length % 4)) : '';
  const bin = atob(s.replace(/-/g, '+').replace(/_/g, '/') + pad);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}}
function bytesToB64u(buf) {{
  const bytes = new Uint8Array(buf);
  let bin = '';
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}}
function setStatus(msg, ok) {{
  const el = document.getElementById('status');
  el.textContent = msg;
  el.className = ok ? 'ok' : 'err';
  el.style.display = 'block';
}}
function addRow(dl, label, val) {{
  if (!val) return;
  const dt = document.createElement('dt'); dt.textContent = label;
  const dd = document.createElement('dd'); dd.textContent = val;
  dl.appendChild(dt); dl.appendChild(dd);
}}

let meta = null;
async function load() {{
  const res = await fetch('/api/v1/request/' + REQUEST_ID, {{ headers: {{ "X-Decapod-Approval-Token": PAGE_TOKEN }} }});
  meta = await res.json();
  const dl = document.getElementById('details');
  addRow(dl, 'Repository', meta.repo);
  addRow(dl, 'Scope', meta.scope);
  addRow(dl, 'Requesting Agent', meta.requesting_agent);
  addRow(dl, 'Transition ID', meta.transition_id);
  addRow(dl, 'Base SHA', meta.base_sha);
  addRow(dl, 'Candidate Head', meta.head_sha);
  addRow(dl, 'Tree OID', meta.tree_oid);
  addRow(dl, 'Expires', new Date(meta.expires_at * 1000).toISOString());
  addRow(dl, 'Rationale', meta.rationale);
  addRow(dl, 'Consequences', meta.consequences);
  if (meta.proof_relevant_changed_paths && meta.proof_relevant_changed_paths.length) {{
    document.getElementById('paths-wrap').style.display = 'block';
    const ul = document.getElementById('paths');
    for (const p of meta.proof_relevant_changed_paths) {{
      const li = document.createElement('li'); li.textContent = p; ul.appendChild(li);
    }}
  }}
  const approveBtn = document.getElementById('approve-btn');
  const denyBtn = document.getElementById('deny-btn');
  if (!window.PublicKeyCredential) {{
    setStatus('WebAuthn / Passkey is not available in this browser context.', false);
    denyBtn.disabled = false;
    return;
  }}
  approveBtn.textContent = meta.can_enroll_local
    ? 'Enroll Maintainer Passkey & Authorize'
    : 'Authorize with Passkey / Touch ID';
  approveBtn.disabled = false;
  denyBtn.disabled = false;
}}

async function enrollIfNeeded() {{
  if (!meta.can_enroll_local) return;
  const userId = new Uint8Array(16);
  crypto.getRandomValues(userId);
  const cred = await navigator.credentials.create({{
    publicKey: {{
      rp: {{ id: meta.rp_id, name: 'Decapod Local Governance' }},
      user: {{ id: userId, name: 'maintainer', displayName: 'Repository Maintainer' }},
      challenge: b64uToBytes(meta.enrollment_challenge),
      pubKeyCredParams: [{{ type: 'public-key', alg: -7 }}],
      authenticatorSelection: {{ userVerification: 'required', residentKey: 'preferred' }},
      attestation: 'none',
      timeout: 120000
    }}
  }});
  const res = await fetch('/api/v1/enroll/' + REQUEST_ID, {{
    method: 'POST',
    headers,
    body: JSON.stringify({{
      key_id: 'maintainer-passkey',
      client_data_json: bytesToB64u(cred.response.clientDataJSON),
      attestation_object: bytesToB64u(cred.response.attestationObject)
    }})
  }});
  const data = await res.json();
  if (!res.ok) throw new Error(data.message || data.error || 'Passkey enrollment failed');
  meta.allow_credentials = [{{ key_id: data.key_id, credential_id: data.credential_id, rp_id: meta.rp_id }}];
  meta.can_enroll_local = false;
}}

document.getElementById('approve-btn').addEventListener('click', async () => {{
  const approveBtn = document.getElementById('approve-btn');
  const denyBtn = document.getElementById('deny-btn');
  approveBtn.disabled = true; denyBtn.disabled = true;
  try {{
    await enrollIfNeeded();
    const allowCredentials = (meta.allow_credentials || []).map(c => ({{
      type: 'public-key',
      id: b64uToBytes(c.credential_id)
    }}));
    const assertion = await navigator.credentials.get({{
      publicKey: {{
        rpId: meta.rp_id,
        challenge: b64uToBytes(meta.approval_challenge),
        allowCredentials,
        userVerification: 'required',
        timeout: 120000
      }}
    }});
    const res = await fetch('/api/v1/approve/' + REQUEST_ID, {{
      method: 'POST',
      headers,
      body: JSON.stringify({{
        credential_id: bytesToB64u(assertion.rawId),
        authenticator_data: bytesToB64u(assertion.response.authenticatorData),
        client_data_json: bytesToB64u(assertion.response.clientDataJSON),
        signature: bytesToB64u(assertion.response.signature)
      }})
    }});
    const data = await res.json();
    if (!res.ok) throw new Error(data.message || data.error || 'Authorization rejected');
    setStatus('Authorized & consumed (' + data.human_decision_maker + '). You may close this tab; the agent is resuming automatically.', true);
  }} catch (err) {{
    setStatus('Authorization failed: ' + (err && err.message ? err.message : String(err)), false);
    approveBtn.disabled = false; denyBtn.disabled = false;
  }}
}});

document.getElementById('deny-btn').addEventListener('click', async () => {{
  document.getElementById('approve-btn').disabled = true;
  document.getElementById('deny-btn').disabled = true;
  try {{
    await fetch('/api/v1/deny/' + REQUEST_ID, {{
      method: 'POST',
      headers,
      body: JSON.stringify({{ reason: 'Maintainer clicked Deny in local approval ceremony' }})
    }});
    setStatus('Transition denied. You may close this tab.', false);
  }} catch (err) {{
    setStatus('Deny failed: ' + err, false);
  }}
}});

load().catch(err => setStatus('Failed loading authorization request: ' + err, false));
</script>
</body>
</html>"#,
        request_id_json = serde_json::to_string(request_id).unwrap_or_else(|_| "\"\"".to_string()),
        page_token_json = serde_json::to_string(page_token).unwrap_or_else(|_| "\"\"".to_string()),
    )
}
