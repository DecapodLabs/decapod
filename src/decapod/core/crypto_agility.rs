//! Post-Quantum Crypto-Agility (`decapod.crypto-agility.v1`), Dual-Hash Git
//! Commit Anchors, Hybrid Classical + Post-Quantum Custody Envelopes, and
//! Zero-Write Repository Cryptographic Bill of Materials (`decapod.cbom.v1`).
//!
//! Delivers the open-source cryptographic agility foundation for `#2454`:
//! - Explicit `(sig_alg, hash_alg, kem_alg)` algorithm descriptors across
//!   receipts, approvals, organization overlays, proof carriers, DPoP proofs,
//!   and extension manifests (zero hardcoded Ed25519 or SHA-1 assumptions).
//! - Native dual-hash Git commit anchors supporting both SHA-1 (40 lowercase
//!   hex) and SHA-256 (64 lowercase hex) revision bindings.
//! - Pure-Rust NIST FIPS 202 SHA3-256 alongside FIPS 180-4 SHA-256 / SHA-384.
//! - Hybrid Classical + Post-Quantum signing & key-encapsulation agility
//!   (Ed25519 + ML-DSA-65 / FIPS 204, optional SLH-DSA / FIPS 205 archival root
//!   seals, X25519 + ML-KEM-768 / FIPS 203) with truthful verification reporting
//!   and a pluggable `PqCryptoBackend` seam.
//! - Deterministic, read-only, zero-write repository CBOM scanner inventorying
//!   cryptographic algorithms, TLS versions, key lengths, and cipher suites.

use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha384};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

pub const CRYPTO_AGILITY_SCHEMA: &str = "decapod.crypto-agility.v1";
pub const HYBRID_CUSTODY_ENVELOPE_SCHEMA: &str = "decapod.hybrid-custody-envelope.v1";
pub const CBOM_SCHEMA: &str = "decapod.cbom.v1";

/// NIST FIPS 204 ML-DSA-65 canonical parameter sizes (bytes).
pub const ML_DSA_65_PUBLIC_KEY_BYTES: usize = 1952;
pub const ML_DSA_65_SIGNATURE_BYTES: usize = 3309;

/// NIST FIPS 205 SLH-DSA-SHA2-128s canonical parameter sizes (bytes).
pub const SLH_DSA_SHA2_128S_PUBLIC_KEY_BYTES: usize = 32;
pub const SLH_DSA_SHA2_128S_SIGNATURE_BYTES: usize = 7856;

/// NIST FIPS 203 ML-KEM-768 canonical parameter sizes (bytes).
pub const ML_KEM_768_ENCAPSULATION_KEY_BYTES: usize = 1184;
pub const ML_KEM_768_CIPHERTEXT_BYTES: usize = 1088;

/// Default bounded limits for zero-write static CBOM scanning.
pub const DEFAULT_CBOM_MAX_FILES: usize = 2048;
pub const DEFAULT_CBOM_MAX_FILE_BYTES: usize = 256 * 1024;

/// Signature algorithm identifier for crypto-agile custody envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureAlgorithm {
    Ed25519,
    EcdsaP256Sha256,
    MlDsa65,
    SlhDsaSha2_128s,
    HybridEd25519MlDsa65,
    HybridEd25519SlhDsa,
    HybridEcdsaP256MlDsa65,
}

impl SignatureAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ed25519 => "ed25519",
            Self::EcdsaP256Sha256 => "ecdsa_p256_sha256",
            Self::MlDsa65 => "ml_dsa_65",
            Self::SlhDsaSha2_128s => "slh_dsa_sha2_128s",
            Self::HybridEd25519MlDsa65 => "hybrid_ed25519_ml_dsa_65",
            Self::HybridEd25519SlhDsa => "hybrid_ed25519_slh_dsa",
            Self::HybridEcdsaP256MlDsa65 => "hybrid_ecdsa_p256_ml_dsa_65",
        }
    }

    pub const fn posture_tier(self) -> CryptoPostureTier {
        match self {
            Self::Ed25519 | Self::EcdsaP256Sha256 => CryptoPostureTier::Classical,
            Self::HybridEd25519MlDsa65
            | Self::HybridEd25519SlhDsa
            | Self::HybridEcdsaP256MlDsa65 => CryptoPostureTier::HybridPostQuantum,
            Self::MlDsa65 | Self::SlhDsaSha2_128s => CryptoPostureTier::PostQuantum,
        }
    }

    pub const fn has_classical_ed25519(self) -> bool {
        matches!(
            self,
            Self::Ed25519 | Self::HybridEd25519MlDsa65 | Self::HybridEd25519SlhDsa
        )
    }

    pub const fn pq_component_sizes(self) -> Option<(usize, usize)> {
        match self {
            Self::MlDsa65 | Self::HybridEd25519MlDsa65 | Self::HybridEcdsaP256MlDsa65 => {
                Some((ML_DSA_65_PUBLIC_KEY_BYTES, ML_DSA_65_SIGNATURE_BYTES))
            }
            Self::SlhDsaSha2_128s | Self::HybridEd25519SlhDsa => Some((
                SLH_DSA_SHA2_128S_PUBLIC_KEY_BYTES,
                SLH_DSA_SHA2_128S_SIGNATURE_BYTES,
            )),
            Self::Ed25519 | Self::EcdsaP256Sha256 => None,
        }
    }
}

/// Cryptographic hash algorithm identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HashAlgorithm {
    Sha256,
    Sha384,
    Sha3_256,
    /// Strictly restricted to legacy Git commit OID compatibility; refused for
    /// custody digests, Merkle trees, and new cryptographic seals.
    Sha1LegacyGitOnly,
}

impl HashAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha3_256 => "sha3_256",
            Self::Sha1LegacyGitOnly => "sha1_legacy_git_only",
        }
    }

    pub const fn posture_tier(self) -> CryptoPostureTier {
        match self {
            Self::Sha1LegacyGitOnly => CryptoPostureTier::WeakDeprecated,
            Self::Sha256 | Self::Sha384 | Self::Sha3_256 => CryptoPostureTier::PostQuantum,
        }
    }

    pub const fn permitted_for_custody_digests(self) -> bool {
        !matches!(self, Self::Sha1LegacyGitOnly)
    }
}

/// Key encapsulation mechanism (KEM) algorithm identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KemAlgorithm {
    None,
    X25519,
    MlKem768,
    HybridX25519MlKem768,
}

impl KemAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::X25519 => "x25519",
            Self::MlKem768 => "ml_kem_768",
            Self::HybridX25519MlKem768 => "hybrid_x25519_ml_kem_768",
        }
    }

    pub const fn is_hndl_resistant(self) -> bool {
        matches!(self, Self::MlKem768 | Self::HybridX25519MlKem768)
    }
}

/// Classification tier for crypto-agility posture and CBOM inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CryptoPostureTier {
    WeakDeprecated,
    Classical,
    HybridPostQuantum,
    PostQuantum,
}

impl CryptoPostureTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WeakDeprecated => "weak_deprecated",
            Self::Classical => "classical",
            Self::HybridPostQuantum => "hybrid_post_quantum",
            Self::PostQuantum => "post_quantum",
        }
    }
}

/// Versioned cryptographic agility descriptor (`decapod.crypto-agility.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CryptoAgilityDescriptor {
    pub schema: String,
    pub sig_alg: SignatureAlgorithm,
    pub hash_alg: HashAlgorithm,
    pub kem_alg: KemAlgorithm,
    pub posture_tier: CryptoPostureTier,
    pub hndl_resistant: bool,
}

impl CryptoAgilityDescriptor {
    pub fn new(
        sig_alg: SignatureAlgorithm,
        hash_alg: HashAlgorithm,
        kem_alg: KemAlgorithm,
    ) -> Result<Self, String> {
        if !hash_alg.permitted_for_custody_digests() {
            return Err(
                "CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN: sha1_legacy_git_only cannot be used for custody envelopes"
                    .to_string(),
            );
        }
        let posture_tier = match (sig_alg.posture_tier(), kem_alg) {
            (CryptoPostureTier::WeakDeprecated, _) => CryptoPostureTier::WeakDeprecated,
            (CryptoPostureTier::PostQuantum, KemAlgorithm::None | KemAlgorithm::MlKem768) => {
                CryptoPostureTier::PostQuantum
            }
            (CryptoPostureTier::HybridPostQuantum, _)
            | (_, KemAlgorithm::HybridX25519MlKem768)
            | (CryptoPostureTier::PostQuantum, KemAlgorithm::X25519)
            | (CryptoPostureTier::Classical, KemAlgorithm::MlKem768) => {
                CryptoPostureTier::HybridPostQuantum
            }
            (CryptoPostureTier::Classical, KemAlgorithm::None | KemAlgorithm::X25519) => {
                CryptoPostureTier::Classical
            }
        };
        let hndl_resistant = match kem_alg {
            KemAlgorithm::None => matches!(
                sig_alg.posture_tier(),
                CryptoPostureTier::HybridPostQuantum | CryptoPostureTier::PostQuantum
            ),
            other => other.is_hndl_resistant(),
        };
        Ok(Self {
            schema: CRYPTO_AGILITY_SCHEMA.to_string(),
            sig_alg,
            hash_alg,
            kem_alg,
            posture_tier,
            hndl_resistant,
        })
    }

    pub fn classical_ed25519_sha256() -> Self {
        Self::new(
            SignatureAlgorithm::Ed25519,
            HashAlgorithm::Sha256,
            KemAlgorithm::None,
        )
        .expect("static descriptor is valid")
    }

    pub fn hybrid_ed25519_mldsa65_sha3_256() -> Self {
        Self::new(
            SignatureAlgorithm::HybridEd25519MlDsa65,
            HashAlgorithm::Sha3_256,
            KemAlgorithm::HybridX25519MlKem768,
        )
        .expect("static descriptor is valid")
    }

    pub fn archival_hybrid_slh_dsa_sha3_256() -> Self {
        Self::new(
            SignatureAlgorithm::HybridEd25519SlhDsa,
            HashAlgorithm::Sha3_256,
            KemAlgorithm::None,
        )
        .expect("static descriptor is valid")
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CRYPTO_AGILITY_SCHEMA {
            return Err(format!(
                "CRYPTO_AGILITY_INVALID_SCHEMA: expected `{CRYPTO_AGILITY_SCHEMA}`, got `{}`",
                self.schema
            ));
        }
        let expected = Self::new(self.sig_alg, self.hash_alg, self.kem_alg)?;
        if self.posture_tier != expected.posture_tier
            || self.hndl_resistant != expected.hndl_resistant
        {
            return Err(
                "CRYPTO_AGILITY_DESCRIPTOR_MISMATCH: posture_tier or hndl_resistant does not match declared algorithms"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Supported Git object hash algorithms for dual-hash commit anchoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHashAlgorithm {
    Sha1,
    Sha256,
}

impl GitHashAlgorithm {
    pub const fn expected_hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 => 64,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
        }
    }
}

/// Validate a Git commit OID for a specific hash algorithm (lowercase hex, exact
/// length, non-all-zero).
pub fn validate_git_oid(oid: &str, alg: GitHashAlgorithm) -> Result<(), String> {
    let expected_len = alg.expected_hex_len();
    if oid.len() != expected_len {
        return Err(format!(
            "GIT_OID_INVALID_LENGTH: `{}` hash requires {} lowercase hex chars, got {}",
            alg.as_str(),
            expected_len,
            oid.len()
        ));
    }
    if !oid
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(format!(
            "GIT_OID_INVALID_HEX: `{}` hash must be lowercase hexadecimal",
            alg.as_str()
        ));
    }
    if oid.bytes().all(|b| b == b'0') {
        return Err("GIT_OID_ALL_ZERO: all-zero commit OID is forbidden".to_string());
    }
    Ok(())
}

/// Dual-hash Git commit anchor supporting native SHA-1 (40-hex) AND SHA-256
/// (64-hex) revision bindings without assuming SHA-1 exclusively.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DualGitCommitAnchor {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

impl DualGitCommitAnchor {
    pub fn from_commit(
        repo_id: impl Into<String>,
        commit_sha: &str,
        hash_alg: GitHashAlgorithm,
        branch: Option<String>,
        tag: Option<String>,
    ) -> Result<Self, String> {
        validate_git_oid(commit_sha, hash_alg)?;
        let anchor = Self {
            repo_id: repo_id.into(),
            sha1: if hash_alg == GitHashAlgorithm::Sha1 {
                Some(commit_sha.to_string())
            } else {
                None
            },
            sha256: if hash_alg == GitHashAlgorithm::Sha256 {
                Some(commit_sha.to_string())
            } else {
                None
            },
            branch,
            tag,
        };
        anchor.validate()?;
        Ok(anchor)
    }

    pub fn dual(
        repo_id: impl Into<String>,
        sha1: impl Into<String>,
        sha256: impl Into<String>,
        branch: Option<String>,
        tag: Option<String>,
    ) -> Result<Self, String> {
        let anchor = Self {
            repo_id: repo_id.into(),
            sha1: Some(sha1.into()),
            sha256: Some(sha256.into()),
            branch,
            tag,
        };
        anchor.validate()?;
        Ok(anchor)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.repo_id.trim().is_empty() || self.repo_id.len() > 256 {
            return Err("GIT_ANCHOR_INVALID_REPO_ID: repo_id must be 1..=256 chars".to_string());
        }
        if self.sha1.is_none() && self.sha256.is_none() {
            return Err(
                "GIT_ANCHOR_MISSING_OID: at least one of sha1 or sha256 must be present"
                    .to_string(),
            );
        }
        if let Some(ref s1) = self.sha1 {
            validate_git_oid(s1, GitHashAlgorithm::Sha1)?;
        }
        if let Some(ref s256) = self.sha256 {
            validate_git_oid(s256, GitHashAlgorithm::Sha256)?;
        }
        Ok(())
    }

    pub fn primary_oid(&self) -> Option<(GitHashAlgorithm, &str)> {
        if let Some(ref s256) = self.sha256 {
            Some((GitHashAlgorithm::Sha256, s256.as_str()))
        } else {
            self.sha1.as_deref().map(|s1| (GitHashAlgorithm::Sha1, s1))
        }
    }

    pub fn matches_commit(&self, commit_sha: &str, alg: GitHashAlgorithm) -> bool {
        match alg {
            GitHashAlgorithm::Sha1 => self.sha1.as_deref() == Some(commit_sha),
            GitHashAlgorithm::Sha256 => self.sha256.as_deref() == Some(commit_sha),
        }
    }
}

/// Pure-Rust NIST FIPS 202 SHA3-256 digest (Keccak-f[1600], rate 136 bytes,
/// domain separation byte `0x06`). Zero external dependencies.
pub fn sha3_256(input: &[u8]) -> [u8; 32] {
    const RATE: usize = 136;
    const RC: [u64; 24] = [
        0x0000_0000_0000_0001,
        0x0000_0000_0000_8082,
        0x8000_0000_0000_808a,
        0x8000_0000_8000_8000,
        0x0000_0000_0000_808b,
        0x0000_0000_8000_0001,
        0x8000_0000_8000_8081,
        0x8000_0000_0000_8009,
        0x0000_0000_0000_008a,
        0x0000_0000_0000_0088,
        0x0000_0000_8000_8009,
        0x0000_0000_8000_000a,
        0x0000_0000_8000_808b,
        0x8000_0000_0000_008b,
        0x8000_0000_0000_8089,
        0x8000_0000_0000_8003,
        0x8000_0000_0000_8002,
        0x8000_0000_0000_0080,
        0x0000_0000_0000_800a,
        0x8000_0000_8000_000a,
        0x8000_0000_8000_8081,
        0x8000_0000_0000_8080,
        0x0000_0000_8000_0001,
        0x8000_0000_8000_8008,
    ];
    const RHO: [u32; 25] = [
        0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56,
        14,
    ];

    fn keccak_f1600(state: &mut [u64; 25]) {
        for &rc in &RC {
            let mut c = [0u64; 5];
            for x in 0..5 {
                c[x] = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20];
            }
            let mut d = [0u64; 5];
            for x in 0..5 {
                d[x] = c[(x + 4) % 5] ^ c[(x + 1) % 5].rotate_left(1);
            }
            for y in 0..5 {
                for x in 0..5 {
                    state[x + 5 * y] ^= d[x];
                }
            }

            let mut b = [0u64; 25];
            for y in 0..5 {
                for x in 0..5 {
                    let idx = x + 5 * y;
                    let nx = y;
                    let ny = (2 * x + 3 * y) % 5;
                    b[nx + 5 * ny] = state[idx].rotate_left(RHO[idx]);
                }
            }

            for y in 0..5 {
                for x in 0..5 {
                    state[x + 5 * y] =
                        b[x + 5 * y] ^ ((!b[(x + 1) % 5 + 5 * y]) & b[(x + 2) % 5 + 5 * y]);
                }
            }

            state[0] ^= rc;
        }
    }

    let mut state = [0u64; 25];
    let mut chunks = input.chunks_exact(RATE);
    for chunk in chunks.by_ref() {
        for (i, lane) in chunk.chunks_exact(8).enumerate() {
            state[i] ^= u64::from_le_bytes(lane.try_into().expect("8 bytes"));
        }
        keccak_f1600(&mut state);
    }

    let mut block = [0u8; RATE];
    let rem = chunks.remainder();
    block[..rem.len()].copy_from_slice(rem);
    block[rem.len()] ^= 0x06;
    block[RATE - 1] ^= 0x80;
    for (i, lane) in block.chunks_exact(8).enumerate() {
        state[i] ^= u64::from_le_bytes(lane.try_into().expect("8 bytes"));
    }
    keccak_f1600(&mut state);

    let mut out = [0u8; 32];
    for (i, chunk) in out.chunks_exact_mut(8).enumerate() {
        chunk.copy_from_slice(&state[i].to_le_bytes());
    }
    out
}

/// Compute a hex-encoded digest using the declared custody-permitted `HashAlgorithm`.
pub fn hash_bytes_hex(alg: HashAlgorithm, input: &[u8]) -> Result<String, String> {
    match alg {
        HashAlgorithm::Sha256 => Ok(encode_hex_lower(&Sha256::digest(input))),
        HashAlgorithm::Sha384 => Ok(encode_hex_lower(&Sha384::digest(input))),
        HashAlgorithm::Sha3_256 => Ok(encode_hex_lower(&sha3_256(input))),
        HashAlgorithm::Sha1LegacyGitOnly => Err(
            "CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN: sha1_legacy_git_only cannot hash custody payloads"
                .to_string(),
        ),
    }
}

pub fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
    if !input.len().is_multiple_of(2) {
        return Err("HEX_INVALID_LENGTH: hex string must have even length".to_string());
    }
    let mut out = Vec::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("HEX_INVALID_CHAR: unexpected byte 0x{b:02x}")),
    }
}

/// Optional KEM encapsulation header for HNDL-resistant encrypted custody bundles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KemEncapsulationDescriptor {
    pub kem_alg: KemAlgorithm,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x25519_ephemeral_pk_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ml_kem_768_ciphertext_hex: Option<String>,
    pub key_id: String,
}

impl KemEncapsulationDescriptor {
    pub fn validate(&self) -> Result<(), String> {
        if self.key_id.trim().is_empty() {
            return Err("KEM_INVALID_KEY_ID: key_id is required".to_string());
        }
        match self.kem_alg {
            KemAlgorithm::None => Ok(()),
            KemAlgorithm::X25519 => {
                let pk = self
                    .x25519_ephemeral_pk_hex
                    .as_deref()
                    .ok_or("KEM_MISSING_X25519_PK")?;
                if decode_hex(pk)?.len() != 32 {
                    return Err("KEM_INVALID_X25519_PK_LEN: expected 32 bytes".to_string());
                }
                Ok(())
            }
            KemAlgorithm::MlKem768 => {
                let ct = self
                    .ml_kem_768_ciphertext_hex
                    .as_deref()
                    .ok_or("KEM_MISSING_ML_KEM_768_CT")?;
                if decode_hex(ct)?.len() != ML_KEM_768_CIPHERTEXT_BYTES {
                    return Err(format!(
                        "KEM_INVALID_ML_KEM_768_CT_LEN: expected {ML_KEM_768_CIPHERTEXT_BYTES} bytes"
                    ));
                }
                Ok(())
            }
            KemAlgorithm::HybridX25519MlKem768 => {
                let pk = self
                    .x25519_ephemeral_pk_hex
                    .as_deref()
                    .ok_or("KEM_MISSING_X25519_PK")?;
                if decode_hex(pk)?.len() != 32 {
                    return Err("KEM_INVALID_X25519_PK_LEN: expected 32 bytes".to_string());
                }
                let ct = self
                    .ml_kem_768_ciphertext_hex
                    .as_deref()
                    .ok_or("KEM_MISSING_ML_KEM_768_CT")?;
                if decode_hex(ct)?.len() != ML_KEM_768_CIPHERTEXT_BYTES {
                    return Err(format!(
                        "KEM_INVALID_ML_KEM_768_CT_LEN: expected {ML_KEM_768_CIPHERTEXT_BYTES} bytes"
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Pluggable post-quantum signature backend trait (NIST FIPS 204 / FIPS 205).
///
/// Decapod ships zero hardcoded lattice/hash-sig dependencies in its core binary;
/// callers supply a verified FIPS 204/205 backend for full hybrid cryptographic
/// verification while the built-in verifier truthfully distinguishes classical
/// cryptographic verification + PQ structural binding from full PQ verification.
pub trait PqSignatureBackend: Send + Sync {
    fn algorithm(&self) -> SignatureAlgorithm;
    fn sign_transcript(&self, transcript: &[u8]) -> Result<Vec<u8>, String>;
    fn verify_transcript(
        &self,
        public_key: &[u8],
        transcript: &[u8],
        signature: &[u8],
    ) -> Result<(), String>;
}

/// Truthful verification level emitted when verifying a `HybridCustodyEnvelope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HybridVerificationLevel {
    /// Classical Ed25519 signature cryptographically verified via `ring`.
    ClassicalEd25519Verified,
    /// Classical Ed25519 cryptographically verified AND PQ component verified
    /// by an explicit `PqSignatureBackend` (FIPS 204/205).
    FullHybridCryptoVerified,
    /// Classical Ed25519 cryptographically verified AND PQ public-key/signature
    /// parameter lengths + domain transcript structurally validated, with native
    /// PQ backend verification pending an external FIPS 204/205 provider.
    ClassicalVerifiedPqStructurallyBound,
    /// Pure post-quantum signature verified via an explicit `PqSignatureBackend`.
    PostQuantumCryptoVerified,
}

/// Crypto-agile signed custody envelope (`decapod.hybrid-custody-envelope.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HybridCustodyEnvelope {
    pub schema: String,
    pub descriptor: CryptoAgilityDescriptor,
    pub domain: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_anchor: Option<DualGitCommitAnchor>,
    pub payload_digest_hex: String,
    pub signer_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classical_public_key_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classical_signature_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_public_key_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_signature_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kem_encapsulation: Option<KemEncapsulationDescriptor>,
}

/// Deterministic signing transcript binding domain, agility descriptor, optional
/// dual-hash Git anchor, and payload digest so algorithm downgrade/substitution
/// attacks fail closed.
pub fn build_custody_transcript(
    domain: &str,
    descriptor: &CryptoAgilityDescriptor,
    git_anchor: Option<&DualGitCommitAnchor>,
    payload_digest_hex: &str,
) -> Result<Vec<u8>, String> {
    descriptor.validate()?;
    if let Some(anchor) = git_anchor {
        anchor.validate()?;
    }
    let material = serde_json::json!({
        "schema": HYBRID_CUSTODY_ENVELOPE_SCHEMA,
        "domain": domain,
        "sig_alg": descriptor.sig_alg.as_str(),
        "hash_alg": descriptor.hash_alg.as_str(),
        "kem_alg": descriptor.kem_alg.as_str(),
        "git_anchor": git_anchor,
        "payload_digest_hex": payload_digest_hex,
    });
    let canonical =
        serde_json::to_vec(&material).map_err(|e| format!("CUSTODY_TRANSCRIPT_SERIALIZE: {e}"))?;
    let hashed = hash_bytes_hex(descriptor.hash_alg, &canonical)?;
    Ok(format!("decapod-custody-v1:{domain}:{hashed}").into_bytes())
}

impl HybridCustodyEnvelope {
    /// Sign payload bytes using classical Ed25519 and optional PQ backend.
    #[allow(clippy::too_many_arguments)]
    pub fn sign(
        domain: impl Into<String>,
        descriptor: CryptoAgilityDescriptor,
        git_anchor: Option<DualGitCommitAnchor>,
        payload_bytes: &[u8],
        signer_key_id: impl Into<String>,
        ed25519_pkcs8: Option<&[u8]>,
        pq_public_key: Option<&[u8]>,
        pq_backend: Option<&dyn PqSignatureBackend>,
        kem_encapsulation: Option<KemEncapsulationDescriptor>,
    ) -> Result<Self, String> {
        descriptor.validate()?;
        let domain = domain.into();
        if domain.trim().is_empty() {
            return Err("CUSTODY_ENVELOPE_EMPTY_DOMAIN: domain is required".to_string());
        }
        let signer_key_id = signer_key_id.into();
        if signer_key_id.trim().is_empty() {
            return Err("CUSTODY_ENVELOPE_EMPTY_KEY_ID: signer_key_id is required".to_string());
        }
        if let Some(ref kem) = kem_encapsulation {
            kem.validate()?;
            if kem.kem_alg != descriptor.kem_alg {
                return Err(
                    "CUSTODY_ENVELOPE_KEM_MISMATCH: kem_encapsulation.kem_alg != descriptor.kem_alg"
                        .to_string(),
                );
            }
        }
        let payload_digest_hex = hash_bytes_hex(descriptor.hash_alg, payload_bytes)?;
        let transcript = build_custody_transcript(
            &domain,
            &descriptor,
            git_anchor.as_ref(),
            &payload_digest_hex,
        )?;

        let (classical_public_key_hex, classical_signature_hex) =
            if descriptor.sig_alg.has_classical_ed25519() {
                let pkcs8 = ed25519_pkcs8
                    .ok_or("CUSTODY_ENVELOPE_MISSING_ED25519_KEY: Ed25519 private key required")?;
                let kp = Ed25519KeyPair::from_pkcs8(pkcs8).map_err(|_| {
                    "CUSTODY_ENVELOPE_INVALID_ED25519_KEY: invalid PKCS#8 bytes".to_string()
                })?;
                let sig = kp.sign(&transcript);
                (
                    Some(encode_hex_lower(kp.public_key().as_ref())),
                    Some(encode_hex_lower(sig.as_ref())),
                )
            } else {
                (None, None)
            };

        let (pq_public_key_hex, pq_signature_hex) = if let Some((expected_pk, expected_sig)) =
            descriptor.sig_alg.pq_component_sizes()
        {
            let pk = pq_public_key.ok_or(
                    "CUSTODY_ENVELOPE_MISSING_PQ_PK: post-quantum public key required for hybrid/PQ descriptor",
                )?;
            if pk.len() != expected_pk {
                return Err(format!(
                    "CUSTODY_ENVELOPE_INVALID_PQ_PK_LEN: expected {expected_pk} bytes, got {}",
                    pk.len()
                ));
            }
            let backend = pq_backend.ok_or(
                    "CUSTODY_ENVELOPE_MISSING_PQ_BACKEND: PQ signing backend required to sign PQ component",
                )?;
            if backend.algorithm() != descriptor.sig_alg {
                return Err(
                        "CUSTODY_ENVELOPE_PQ_BACKEND_MISMATCH: backend algorithm differs from descriptor"
                            .to_string(),
                    );
            }
            let sig = backend.sign_transcript(&transcript)?;
            if sig.len() != expected_sig {
                return Err(format!(
                    "CUSTODY_ENVELOPE_INVALID_PQ_SIG_LEN: expected {expected_sig} bytes, got {}",
                    sig.len()
                ));
            }
            (Some(encode_hex_lower(pk)), Some(encode_hex_lower(&sig)))
        } else {
            (None, None)
        };

        Ok(Self {
            schema: HYBRID_CUSTODY_ENVELOPE_SCHEMA.to_string(),
            descriptor,
            domain,
            git_anchor,
            payload_digest_hex,
            signer_key_id,
            classical_public_key_hex,
            classical_signature_hex,
            pq_public_key_hex,
            pq_signature_hex,
            kem_encapsulation,
        })
    }

    /// Verify payload digest, descriptor integrity, classical Ed25519 signature,
    /// and PQ component (either cryptographically via `pq_backend` or structurally
    /// with truthful verification level reporting).
    pub fn verify(
        &self,
        payload_bytes: &[u8],
        expected_classical_pk: Option<&[u8]>,
        pq_backend: Option<&dyn PqSignatureBackend>,
    ) -> Result<HybridVerificationLevel, String> {
        if self.schema != HYBRID_CUSTODY_ENVELOPE_SCHEMA {
            return Err(format!(
                "CUSTODY_ENVELOPE_INVALID_SCHEMA: expected `{HYBRID_CUSTODY_ENVELOPE_SCHEMA}`, got `{}`",
                self.schema
            ));
        }
        self.descriptor.validate()?;
        if let Some(ref anchor) = self.git_anchor {
            anchor.validate()?;
        }
        if let Some(ref kem) = self.kem_encapsulation {
            kem.validate()?;
            if kem.kem_alg != self.descriptor.kem_alg {
                return Err("CUSTODY_ENVELOPE_KEM_MISMATCH".to_string());
            }
        }

        let recomputed = hash_bytes_hex(self.descriptor.hash_alg, payload_bytes)?;
        if recomputed != self.payload_digest_hex {
            return Err("CUSTODY_ENVELOPE_PAYLOAD_TAMPERED: payload digest mismatch".to_string());
        }

        let transcript = build_custody_transcript(
            &self.domain,
            &self.descriptor,
            self.git_anchor.as_ref(),
            &self.payload_digest_hex,
        )?;

        let mut classical_verified = false;
        if self.descriptor.sig_alg.has_classical_ed25519() {
            let pk_hex = self
                .classical_public_key_hex
                .as_deref()
                .ok_or("CUSTODY_ENVELOPE_MISSING_CLASSICAL_PK")?;
            let sig_hex = self
                .classical_signature_hex
                .as_deref()
                .ok_or("CUSTODY_ENVELOPE_MISSING_CLASSICAL_SIG")?;
            let pk_bytes = decode_hex(pk_hex)?;
            let sig_bytes = decode_hex(sig_hex)?;
            if let Some(expected) = expected_classical_pk
                && pk_bytes.as_slice() != expected
            {
                return Err("CUSTODY_ENVELOPE_CLASSICAL_PK_MISMATCH".to_string());
            }
            if pk_bytes.len() != 32 || sig_bytes.len() != 64 {
                return Err("CUSTODY_ENVELOPE_INVALID_ED25519_LENGTH".to_string());
            }
            UnparsedPublicKey::new(&ED25519, &pk_bytes)
                .verify(&transcript, &sig_bytes)
                .map_err(|_| "CUSTODY_ENVELOPE_ED25519_SIGNATURE_INVALID".to_string())?;
            classical_verified = true;
        }

        if let Some((expected_pk, expected_sig)) = self.descriptor.sig_alg.pq_component_sizes() {
            let pk_hex = self
                .pq_public_key_hex
                .as_deref()
                .ok_or("CUSTODY_ENVELOPE_MISSING_PQ_PK")?;
            let sig_hex = self
                .pq_signature_hex
                .as_deref()
                .ok_or("CUSTODY_ENVELOPE_MISSING_PQ_SIG")?;
            let pk_bytes = decode_hex(pk_hex)?;
            let sig_bytes = decode_hex(sig_hex)?;
            if pk_bytes.len() != expected_pk {
                return Err(format!(
                    "CUSTODY_ENVELOPE_INVALID_PQ_PK_LEN: expected {expected_pk}, got {}",
                    pk_bytes.len()
                ));
            }
            if sig_bytes.len() != expected_sig {
                return Err(format!(
                    "CUSTODY_ENVELOPE_INVALID_PQ_SIG_LEN: expected {expected_sig}, got {}",
                    sig_bytes.len()
                ));
            }
            if let Some(backend) = pq_backend {
                if backend.algorithm() != self.descriptor.sig_alg {
                    return Err("CUSTODY_ENVELOPE_PQ_BACKEND_MISMATCH".to_string());
                }
                backend.verify_transcript(&pk_bytes, &transcript, &sig_bytes)?;
                return Ok(if classical_verified {
                    HybridVerificationLevel::FullHybridCryptoVerified
                } else {
                    HybridVerificationLevel::PostQuantumCryptoVerified
                });
            }
            if classical_verified {
                return Ok(HybridVerificationLevel::ClassicalVerifiedPqStructurallyBound);
            }
            return Err(
                "CUSTODY_ENVELOPE_PQ_BACKEND_REQUIRED: pure PQ envelope requires an explicit PqSignatureBackend"
                    .to_string(),
            );
        }

        if classical_verified {
            Ok(HybridVerificationLevel::ClassicalEd25519Verified)
        } else {
            Err("CUSTODY_ENVELOPE_UNSUPPORTED_SIGNATURE_ALGORITHM".to_string())
        }
    }
}

/// Asset category discovered by the zero-write CBOM repository scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CbomAssetKind {
    SymmetricCipher,
    AsymmetricSignature,
    KeyExchangeKem,
    HashFunction,
    TlsProtocol,
    CryptoLibraryDependency,
}

/// One deterministic inventory entry in `decapod.cbom.v1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CbomAsset {
    pub algorithm: String,
    pub kind: CbomAssetKind,
    pub posture_tier: CryptoPostureTier,
    pub key_bits_or_level: Option<u32>,
    pub file_path: String,
    pub line_number: usize,
    pub pqc_recommendation: String,
}

/// Overall repository PQC migration readiness derived strictly from CBOM observations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PqcMigrationReadiness {
    Ready,
    InProgress,
    ClassicalOnly,
    RemediationRequired,
    NoCryptoAssetsObserved,
}

/// Summary breakdown of a CBOM scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CbomSummary {
    pub files_scanned: usize,
    pub files_skipped_budget: usize,
    pub total_assets: usize,
    pub weak_deprecated_count: usize,
    pub classical_count: usize,
    pub hybrid_post_quantum_count: usize,
    pub post_quantum_count: usize,
    pub pqc_migration_readiness: PqcMigrationReadiness,
}

/// Deterministic repo-local Cryptographic Bill of Materials (`decapod.cbom.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CbomReport {
    pub schema: String,
    pub root_label: String,
    pub read_only: bool,
    pub zero_writes: bool,
    pub summary: CbomSummary,
    pub assets: Vec<CbomAsset>,
    pub cbom_digest_sha256: String,
}

struct CbomSignaturePattern {
    needle: &'static str,
    algorithm: &'static str,
    kind: CbomAssetKind,
    tier: CryptoPostureTier,
    key_bits: Option<u32>,
    recommendation: &'static str,
}

const CBOM_PATTERNS: &[CbomSignaturePattern] = &[
    // Weak / deprecated primitives
    CbomSignaturePattern {
        needle: "MD5",
        algorithm: "MD5",
        kind: CbomAssetKind::HashFunction,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: Some(128),
        recommendation: "Replace MD5 with SHA-256 or SHA3-256 immediately.",
    },
    CbomSignaturePattern {
        needle: "TLSv1.0",
        algorithm: "TLS 1.0",
        kind: CbomAssetKind::TlsProtocol,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: None,
        recommendation: "Upgrade to TLS 1.3 with X25519MLKEM768 hybrid key exchange.",
    },
    CbomSignaturePattern {
        needle: "TLSv1.1",
        algorithm: "TLS 1.1",
        kind: CbomAssetKind::TlsProtocol,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: None,
        recommendation: "Upgrade to TLS 1.3 with X25519MLKEM768 hybrid key exchange.",
    },
    CbomSignaturePattern {
        needle: "RSA-1024",
        algorithm: "RSA-1024",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: Some(1024),
        recommendation: "Migrate off RSA-1024 to Hybrid Ed25519 + ML-DSA-65 (FIPS 204).",
    },
    CbomSignaturePattern {
        needle: "RC4",
        algorithm: "RC4",
        kind: CbomAssetKind::SymmetricCipher,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: Some(128),
        recommendation: "Replace RC4 with AES-256-GCM or ChaCha20-Poly1305.",
    },
    CbomSignaturePattern {
        needle: "3DES",
        algorithm: "3DES",
        kind: CbomAssetKind::SymmetricCipher,
        tier: CryptoPostureTier::WeakDeprecated,
        key_bits: Some(168),
        recommendation: "Replace 3DES with AES-256-GCM.",
    },
    // Classical primitives
    CbomSignaturePattern {
        needle: "Ed25519",
        algorithm: "Ed25519",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(255),
        recommendation: "Pair with ML-DSA-65 (FIPS 204) in decapod.crypto-agility.v1 hybrid envelopes.",
    },
    CbomSignaturePattern {
        needle: "ECDSA_P256",
        algorithm: "ECDSA-P256",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(256),
        recommendation: "Plan crypto-agile transition to Hybrid ML-DSA-65 (FIPS 204).",
    },
    CbomSignaturePattern {
        needle: "X25519",
        algorithm: "X25519",
        kind: CbomAssetKind::KeyExchangeKem,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(255),
        recommendation: "Upgrade key exchange to Hybrid X25519 + ML-KEM-768 (FIPS 203) for HNDL resistance.",
    },
    CbomSignaturePattern {
        needle: "RSA-2048",
        algorithm: "RSA-2048",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(2048),
        recommendation: "Migrate long-lived signatures to Hybrid Ed25519 + ML-DSA-65.",
    },
    CbomSignaturePattern {
        needle: "AES-256-GCM",
        algorithm: "AES-256-GCM",
        kind: CbomAssetKind::SymmetricCipher,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(256),
        recommendation: "Retain 256-bit symmetric AEAD (Grover-resilient); ensure KEM is PQ-hybrid.",
    },
    CbomSignaturePattern {
        needle: "ChaCha20-Poly1305",
        algorithm: "ChaCha20-Poly1305",
        kind: CbomAssetKind::SymmetricCipher,
        tier: CryptoPostureTier::Classical,
        key_bits: Some(256),
        recommendation: "Retain 256-bit symmetric AEAD (Grover-resilient); ensure KEM is PQ-hybrid.",
    },
    CbomSignaturePattern {
        needle: "TLSv1.2",
        algorithm: "TLS 1.2",
        kind: CbomAssetKind::TlsProtocol,
        tier: CryptoPostureTier::Classical,
        key_bits: None,
        recommendation: "Upgrade to TLS 1.3 with hybrid X25519MLKEM768 key share.",
    },
    CbomSignaturePattern {
        needle: "TLSv1.3",
        algorithm: "TLS 1.3",
        kind: CbomAssetKind::TlsProtocol,
        tier: CryptoPostureTier::Classical,
        key_bits: None,
        recommendation: "Enable X25519MLKEM768 key exchange group for HNDL protection.",
    },
    CbomSignaturePattern {
        needle: "Sha256",
        algorithm: "SHA-256",
        kind: CbomAssetKind::HashFunction,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(256),
        recommendation: "Acceptable post-quantum collision resistance; SHA3-256 also supported.",
    },
    CbomSignaturePattern {
        needle: "SHA-256",
        algorithm: "SHA-256",
        kind: CbomAssetKind::HashFunction,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(256),
        recommendation: "Acceptable post-quantum collision resistance; SHA3-256 also supported.",
    },
    CbomSignaturePattern {
        needle: "SHA3-256",
        algorithm: "SHA3-256",
        kind: CbomAssetKind::HashFunction,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(256),
        recommendation: "NIST FIPS 202 compliant.",
    },
    // Hybrid & Post-Quantum primitives (NIST FIPS 203 / 204 / 205)
    CbomSignaturePattern {
        needle: "X25519MLKEM768",
        algorithm: "Hybrid-X25519-ML-KEM-768",
        kind: CbomAssetKind::KeyExchangeKem,
        tier: CryptoPostureTier::HybridPostQuantum,
        key_bits: Some(768),
        recommendation: "HNDL-resistant NIST FIPS 203 hybrid KEM active.",
    },
    CbomSignaturePattern {
        needle: "HybridEd25519MlDsa65",
        algorithm: "Hybrid-Ed25519-ML-DSA-65",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::HybridPostQuantum,
        key_bits: Some(192),
        recommendation: "NIST FIPS 204 hybrid signature custody active.",
    },
    CbomSignaturePattern {
        needle: "ML-KEM-768",
        algorithm: "ML-KEM-768",
        kind: CbomAssetKind::KeyExchangeKem,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(768),
        recommendation: "NIST FIPS 203 post-quantum KEM.",
    },
    CbomSignaturePattern {
        needle: "ML-DSA-65",
        algorithm: "ML-DSA-65",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(192),
        recommendation: "NIST FIPS 204 post-quantum digital signature.",
    },
    CbomSignaturePattern {
        needle: "SLH-DSA",
        algorithm: "SLH-DSA",
        kind: CbomAssetKind::AsymmetricSignature,
        tier: CryptoPostureTier::PostQuantum,
        key_bits: Some(128),
        recommendation: "NIST FIPS 205 stateless hash-based archival seal.",
    },
];

fn is_cbom_scannable_extension(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some(
            "rs" | "toml"
                | "json"
                | "yml"
                | "yaml"
                | "tf"
                | "hcl"
                | "conf"
                | "cfg"
                | "ts"
                | "js"
                | "py"
                | "go"
                | "md"
        )
    )
}

fn is_skipped_dir_name(name: &str) -> bool {
    matches!(
        name,
        ".git" | "target" | "node_modules" | "dist" | "workspaces" | ".decapod"
    )
}

fn is_sensitive_filename(name: &str) -> bool {
    let lc = name.to_ascii_lowercase();
    lc.starts_with(".env")
        || lc.ends_with(".pem")
        || lc.ends_with(".key")
        || lc.ends_with(".p12")
        || lc.ends_with(".pfx")
        || lc.contains("secret")
        || lc.contains("credential")
}

/// Perform a deterministic, strictly read-only, zero-write CBOM inventory scan
/// across source, dependency manifests, and IaC/TLS configuration files.
pub fn scan_repository_cbom(
    root: &Path,
    max_files: Option<usize>,
    max_file_bytes: Option<usize>,
) -> Result<CbomReport, String> {
    if !root.exists() || !root.is_dir() {
        return Err(format!(
            "CBOM_INVALID_ROOT: `{}` does not exist or is not a directory",
            root.display()
        ));
    }
    let file_limit = max_files.unwrap_or(DEFAULT_CBOM_MAX_FILES).clamp(1, 10_000);
    let byte_limit = max_file_bytes
        .unwrap_or(DEFAULT_CBOM_MAX_FILE_BYTES)
        .clamp(1024, 4 * 1024 * 1024);

    let mut candidate_paths = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_symlink() {
                return false;
            }
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() {
                return !is_skipped_dir_name(&name);
            }
            !is_sensitive_filename(&name)
        })
    {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        if !is_cbom_scannable_extension(entry.path()) {
            continue;
        }
        candidate_paths.push(entry.into_path());
    }

    // Deterministic lexical path order independent of filesystem directory order.
    candidate_paths.sort();

    let mut files_scanned = 0usize;
    let mut files_skipped_budget = 0usize;
    let mut seen_assets: BTreeSet<CbomAsset> = BTreeSet::new();

    for path in candidate_paths {
        if files_scanned >= file_limit {
            files_skipped_budget += 1;
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.len() as usize > byte_limit {
            files_skipped_budget += 1;
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        files_scanned += 1;

        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        // Record Cargo.toml / dependency manifests cryptographic crates explicitly.
        if rel.ends_with("Cargo.toml") {
            for (idx, line) in content.lines().enumerate() {
                for (crate_name, alg, tier) in [
                    (
                        "ring",
                        "ring (Ed25519/X25519/SHA-256)",
                        CryptoPostureTier::Classical,
                    ),
                    (
                        "sha2",
                        "sha2 (SHA-256/SHA-384/SHA-512)",
                        CryptoPostureTier::PostQuantum,
                    ),
                    (
                        "rustls",
                        "rustls (TLS 1.2/1.3)",
                        CryptoPostureTier::Classical,
                    ),
                    ("md5", "md5 crate (weak)", CryptoPostureTier::WeakDeprecated),
                ] {
                    let trimmed = line.trim();
                    if trimmed.starts_with(&format!("{crate_name} "))
                        || trimmed.starts_with(&format!("{crate_name}="))
                    {
                        seen_assets.insert(CbomAsset {
                            algorithm: alg.to_string(),
                            kind: CbomAssetKind::CryptoLibraryDependency,
                            posture_tier: tier,
                            key_bits_or_level: None,
                            file_path: rel.clone(),
                            line_number: idx + 1,
                            pqc_recommendation: if tier == CryptoPostureTier::WeakDeprecated {
                                "Remove deprecated cryptographic crate dependency.".to_string()
                            } else {
                                "Track dependency for FIPS 203/204/205 hybrid support.".to_string()
                            },
                        });
                    }
                }
            }
        }

        for (idx, line) in content.lines().enumerate() {
            for pat in CBOM_PATTERNS {
                if line.contains(pat.needle) {
                    seen_assets.insert(CbomAsset {
                        algorithm: pat.algorithm.to_string(),
                        kind: pat.kind,
                        posture_tier: pat.tier,
                        key_bits_or_level: pat.key_bits,
                        file_path: rel.clone(),
                        line_number: idx + 1,
                        pqc_recommendation: pat.recommendation.to_string(),
                    });
                }
            }
        }
    }

    let assets: Vec<CbomAsset> = seen_assets.into_iter().collect();
    let mut counts: BTreeMap<CryptoPostureTier, usize> = BTreeMap::new();
    for asset in &assets {
        *counts.entry(asset.posture_tier).or_insert(0) += 1;
    }

    let weak = *counts.get(&CryptoPostureTier::WeakDeprecated).unwrap_or(&0);
    let classical = *counts.get(&CryptoPostureTier::Classical).unwrap_or(&0);
    let hybrid = *counts
        .get(&CryptoPostureTier::HybridPostQuantum)
        .unwrap_or(&0);
    let pq = *counts.get(&CryptoPostureTier::PostQuantum).unwrap_or(&0);

    let pqc_migration_readiness = if assets.is_empty() {
        PqcMigrationReadiness::NoCryptoAssetsObserved
    } else if weak > 0 {
        PqcMigrationReadiness::RemediationRequired
    } else if classical == 0 && (hybrid > 0 || pq > 0) {
        PqcMigrationReadiness::Ready
    } else if hybrid > 0 || pq > 0 {
        PqcMigrationReadiness::InProgress
    } else {
        PqcMigrationReadiness::ClassicalOnly
    };

    let summary = CbomSummary {
        files_scanned,
        files_skipped_budget,
        total_assets: assets.len(),
        weak_deprecated_count: weak,
        classical_count: classical,
        hybrid_post_quantum_count: hybrid,
        post_quantum_count: pq,
        pqc_migration_readiness,
    };

    let root_label = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repository")
        .to_string();

    let digest_input = serde_json::to_vec(&(&root_label, &summary, &assets))
        .map_err(|e| format!("CBOM_SERIALIZE_ERROR: {e}"))?;
    let cbom_digest_sha256 = encode_hex_lower(&Sha256::digest(&digest_input));

    Ok(CbomReport {
        schema: CBOM_SCHEMA.to_string(),
        root_label,
        read_only: true,
        zero_writes: true,
        summary,
        assets,
        cbom_digest_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;

    struct DeterministicTestPqBackend {
        alg: SignatureAlgorithm,
    }

    impl PqSignatureBackend for DeterministicTestPqBackend {
        fn algorithm(&self) -> SignatureAlgorithm {
            self.alg
        }

        fn sign_transcript(&self, transcript: &[u8]) -> Result<Vec<u8>, String> {
            let (_, sig_len) = self.alg.pq_component_sizes().ok_or("not a PQ algorithm")?;
            let seed = sha3_256(transcript);
            let mut out = vec![0u8; sig_len];
            for (i, b) in out.iter_mut().enumerate() {
                *b = seed[i % 32] ^ ((i & 0xff) as u8);
            }
            Ok(out)
        }

        fn verify_transcript(
            &self,
            _public_key: &[u8],
            transcript: &[u8],
            signature: &[u8],
        ) -> Result<(), String> {
            let expected = self.sign_transcript(transcript)?;
            if signature == expected.as_slice() {
                Ok(())
            } else {
                Err("PQ_SIGNATURE_INVALID".to_string())
            }
        }
    }

    #[test]
    fn sha3_256_matches_nist_fips_202_vectors() {
        assert_eq!(
            encode_hex_lower(&sha3_256(b"")),
            "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
        );
        assert_eq!(
            encode_hex_lower(&sha3_256(b"abc")),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        let msg_200 = [0xa3u8; 200];
        assert_eq!(
            encode_hex_lower(&sha3_256(&msg_200)),
            "79f38adec5c20307a98ef76e8324afbfd46cfd81b22e3973c65fa1bd9de31787"
        );
    }

    #[test]
    fn dual_git_commit_anchor_validates_sha1_and_sha256() {
        let sha1 = "a".repeat(40);
        let sha256 = "b".repeat(64);
        let dual = DualGitCommitAnchor::dual("DecapodLabs/decapod", &sha1, &sha256, None, None)
            .expect("valid dual anchor");
        assert!(dual.matches_commit(&sha1, GitHashAlgorithm::Sha1));
        assert!(dual.matches_commit(&sha256, GitHashAlgorithm::Sha256));
        assert_eq!(
            dual.primary_oid(),
            Some((GitHashAlgorithm::Sha256, sha256.as_str()))
        );

        assert!(validate_git_oid(&"0".repeat(40), GitHashAlgorithm::Sha1).is_err());
        assert!(validate_git_oid(&"A".repeat(40), GitHashAlgorithm::Sha1).is_err());
        assert!(validate_git_oid("deadbeef", GitHashAlgorithm::Sha256).is_err());
    }

    #[test]
    fn hybrid_custody_envelope_roundtrip_and_tamper_detection() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let descriptor = CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256();
        let anchor = DualGitCommitAnchor::dual(
            "DecapodLabs/decapod",
            "1".repeat(40),
            "2".repeat(64),
            Some("master".to_string()),
            None,
        )
        .unwrap();
        let pq_pk = vec![0x42u8; ML_DSA_65_PUBLIC_KEY_BYTES];
        let kem = KemEncapsulationDescriptor {
            kem_alg: KemAlgorithm::HybridX25519MlKem768,
            x25519_ephemeral_pk_hex: Some(encode_hex_lower(&[0x11u8; 32])),
            ml_kem_768_ciphertext_hex: Some(encode_hex_lower(
                &[0x22u8; ML_KEM_768_CIPHERTEXT_BYTES],
            )),
            key_id: "kem-key-1".to_string(),
        };
        let backend = DeterministicTestPqBackend {
            alg: SignatureAlgorithm::HybridEd25519MlDsa65,
        };

        let envelope = HybridCustodyEnvelope::sign(
            "compliance_pack",
            descriptor,
            Some(anchor),
            b"canonical-payload",
            "signer-1",
            Some(pkcs8.as_ref()),
            Some(&pq_pk),
            Some(&backend),
            Some(kem),
        )
        .expect("sign hybrid");

        assert_eq!(
            envelope
                .verify(
                    b"canonical-payload",
                    Some(kp.public_key().as_ref()),
                    Some(&backend)
                )
                .expect("full hybrid verify"),
            HybridVerificationLevel::FullHybridCryptoVerified
        );
        assert_eq!(
            envelope
                .verify(b"canonical-payload", Some(kp.public_key().as_ref()), None)
                .expect("structural PQ + classical verify"),
            HybridVerificationLevel::ClassicalVerifiedPqStructurallyBound
        );
        assert!(
            envelope
                .verify(
                    b"tampered-payload",
                    Some(kp.public_key().as_ref()),
                    Some(&backend)
                )
                .is_err()
        );
    }

    #[test]
    fn weak_sha1_hash_rejected_for_custody_descriptor() {
        let err = CryptoAgilityDescriptor::new(
            SignatureAlgorithm::Ed25519,
            HashAlgorithm::Sha1LegacyGitOnly,
            KemAlgorithm::None,
        )
        .unwrap_err();
        assert!(err.contains("CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN"));
    }

    #[test]
    fn zero_write_cbom_scan_classifies_posture_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("tls.conf"),
            "ssl_protocols TLSv1.0 TLSv1.3;\nssl_ciphers AES-256-GCM;\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("crypto.rs"),
            "// Uses Ed25519, ML-DSA-65, X25519MLKEM768, SHA3-256\n",
        )
        .unwrap();

        let report1 = scan_repository_cbom(dir.path(), None, None).unwrap();
        let report2 = scan_repository_cbom(dir.path(), None, None).unwrap();
        assert_eq!(report1, report2);
        assert!(report1.read_only && report1.zero_writes);
        assert_eq!(
            report1.summary.pqc_migration_readiness,
            PqcMigrationReadiness::RemediationRequired
        );
        assert!(report1.summary.weak_deprecated_count >= 1);
        assert!(report1.summary.hybrid_post_quantum_count >= 1);
        assert!(report1.summary.post_quantum_count >= 1);
    }
}
