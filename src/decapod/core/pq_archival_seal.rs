//! Federated post-quantum attestation exchange protocol and 30-year archival custody
//! sealing (`decapod.federated-attestation.v1`, `decapod.archival-seal.v1`, #2463).
//!
//! Enables organizations and open-source maintainers to publish and deterministically verify
//! engineering custody attestations (proof receipts, SBOM/CBOM digests, formal proof IDs,
//! compliance summaries) completely offline across repository and organizational boundaries
//! without disclosing private source code or internal execution trajectories.
//!
//! Cryptographic & archival custody guarantees:
//! - **Hybrid classical + NIST FIPS 203/204/205 post-quantum descriptors**:
//!   - Classical signature verified natively offline with `ring::signature::ED25519`.
//!   - Post-quantum signature and KEM suite bindings for NIST FIPS 203 (`ML-KEM-768`,
//!     `ML-KEM-1024`), FIPS 204 (`ML-DSA-65`, `ML-DSA-87`), and FIPS 205 (`SLH-DSA-SHA2-128s`,
//!     `SLH-DSA-SHAKE-256f`) using deterministic domain-separated transcript digests.
//! - **Dual Git SHA-1 / SHA-256 commit anchors**: Supports single or dual SHA-1 + SHA-256
//!   commit anchors for smooth multi-decade Git hash transition.
//! - **Selective disclosure Merkle commitments**: Disclosed public claims and SHA-256
//!   commitments of redacted private fields fold into one canonical Merkle root, refusing
//!   leaked private source or trajectory fields fail-closed.
//! - **Tamper-evident 30-year archival renewal chain**: Append-only hash-chained rollover
//!   and algorithm-migration links (`ArchivalRenewalLink`) allow key rotation and post-quantum
//!   algorithm upgrades across 10–30+ year retention horizons WITHOUT rewriting historical
//!   payload digests (`preserved_genesis_payload_sha256 == genesis_payload_sha256`).

use crate::core::error::DecapodError;
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Canonical schema for selective-disclosure federated attestations (#2463).
pub const FEDERATED_ATTESTATION_SCHEMA: &str = "decapod.federated-attestation.v1";
/// Canonical schema for 30-year archival custody seals with hash-chained renewals (#2463).
pub const ARCHIVAL_SEAL_SCHEMA: &str = "decapod.archival-seal.v1";
/// Canonical schema for offline verification verdicts.
pub const ARCHIVAL_VERIFY_VERDICT_SCHEMA: &str = "decapod.archival-verify-verdict.v1";
/// Canonical schema for R0-rooted authorized succession certificates (#2145).
pub const ARCHIVAL_SUCCESSION_SCHEMA: &str = "decapod.archival-succession.v1";
/// Canonical schema for preserved dissent/challenge/authorized-correction records (#2145).
pub const ARCHIVAL_GOVERNANCE_RECORD_SCHEMA: &str = "decapod.archival-governance-record.v1";
/// Canonical schema for order-independent conflicting-issuer adjudication (#2145).
pub const CONFLICT_ADJUDICATION_SCHEMA: &str = "decapod.conflict-adjudication.v1";
/// Canonical schema for freshness-dependent active vs historical replay adjudication (#2145).
pub const FRESHNESS_ADJUDICATION_SCHEMA: &str = "decapod.freshness-adjudication.v1";
/// Canonical schema for residual trust assumptions (#2145).
pub const ARCHIVAL_RESIDUAL_TRUST_SCHEMA: &str = "decapod.residual-trust-assumptions.v1";
/// Seconds per canonical 365-day year for retention horizon checks.
pub const SECONDS_PER_YEAR: u64 = 365 * 24 * 60 * 60;
/// Default 30-year archival retention horizon in years.
pub const DEFAULT_RETENTION_HORIZON_YEARS: u32 = 30;
/// Minimum archival retention horizon in years (10-30+ year horizon).
pub const MIN_RETENTION_HORIZON_YEARS: u32 = 10;

/// Disallowed claim keys that must never appear in disclosed federated attestations.
const FORBIDDEN_PRIVATE_CLAIM_KEYS: &[&str] = &[
    "private_source",
    "raw_trajectory",
    "secret_plaintext",
    "session_password",
    "private_key_pem",
];

/// Classical signature algorithm natively verified offline via `ring`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ClassicalSignatureAlg {
    Ed25519,
}

impl ClassicalSignatureAlg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ed25519 => "ed25519",
        }
    }
}

/// NIST FIPS 204 / FIPS 205 post-quantum digital signature parameter sets.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PostQuantumSignatureAlg {
    /// NIST FIPS 204 ML-DSA-65 (Category 3 lattice signature).
    MlDsa65,
    /// NIST FIPS 204 ML-DSA-87 (Category 5 lattice signature).
    MlDsa87,
    /// NIST FIPS 205 SLH-DSA-SHA2-128s (conservative stateless hash-based archival signature).
    SlhDsaSha2_128s,
    /// NIST FIPS 205 SLH-DSA-SHAKE-256f (Category 5 stateless hash-based archival signature).
    SlhDsaShake256f,
}

impl PostQuantumSignatureAlg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MlDsa65 => "ml_dsa_65",
            Self::MlDsa87 => "ml_dsa_87",
            Self::SlhDsaSha2_128s => "slh_dsa_sha2_128s",
            Self::SlhDsaShake256f => "slh_dsa_shake_256f",
        }
    }

    pub const fn fips_standard(self) -> &'static str {
        match self {
            Self::MlDsa65 | Self::MlDsa87 => "FIPS-204",
            Self::SlhDsaSha2_128s | Self::SlhDsaShake256f => "FIPS-205",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "ml_dsa_65" => Ok(Self::MlDsa65),
            "ml_dsa_87" => Ok(Self::MlDsa87),
            "slh_dsa_sha2_128s" => Ok(Self::SlhDsaSha2_128s),
            "slh_dsa_shake_256f" => Ok(Self::SlhDsaShake256f),
            other => Err(DecapodError::ValidationError(format!(
                "PQ_UNSUPPORTED_SIGNATURE_ALG: unknown PQ signature algorithm '{other}'"
            ))),
        }
    }
}

/// NIST FIPS 203 post-quantum key encapsulation parameter sets for confidential exchange.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PostQuantumKemAlg {
    /// NIST FIPS 203 ML-KEM-768.
    MlKem768,
    /// NIST FIPS 203 ML-KEM-1024.
    MlKem1024,
}

impl PostQuantumKemAlg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MlKem768 => "ml_kem_768",
            Self::MlKem1024 => "ml_kem_1024",
        }
    }

    pub const fn fips_standard(self) -> &'static str {
        "FIPS-203"
    }
}

/// Hybrid classical + post-quantum custody descriptor (FIPS 203/204/205).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridCustodySuite {
    pub classical_alg: ClassicalSignatureAlg,
    pub pq_signature_alg: PostQuantumSignatureAlg,
    /// Optional conservative hash-based archival backup signature (e.g. SLH-DSA / FIPS 205).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_archival_backup_alg: Option<PostQuantumSignatureAlg>,
    /// Optional NIST FIPS 203 KEM suite for confidential selective-disclosure transport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_kem_alg: Option<PostQuantumKemAlg>,
    pub fips_references: Vec<String>,
}

impl HybridCustodySuite {
    /// Standard 30-year hybrid archival suite: Ed25519 + ML-DSA-65 + SLH-DSA-SHA2-128s + ML-KEM-768.
    pub fn default_archival_suite() -> Self {
        Self {
            classical_alg: ClassicalSignatureAlg::Ed25519,
            pq_signature_alg: PostQuantumSignatureAlg::MlDsa65,
            pq_archival_backup_alg: Some(PostQuantumSignatureAlg::SlhDsaSha2_128s),
            pq_kem_alg: Some(PostQuantumKemAlg::MlKem768),
            fips_references: vec![
                "FIPS-203".to_string(),
                "FIPS-204".to_string(),
                "FIPS-205".to_string(),
            ],
        }
    }
}

/// Dual Git SHA-1 / SHA-256 commit anchor supporting multi-decade hash migration (#2463).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DualGitCommitAnchor {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256_commit: Option<String>,
    /// Canonical SHA-256 digest of the committed Git tree (`sha256:<64-hex>`).
    pub tree_sha256: String,
}

/// Classical Ed25519 signature block verified cryptographically offline via `ring`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClassicalSignatureBlock {
    pub algorithm: ClassicalSignatureAlg,
    pub key_id: String,
    /// 32-byte Ed25519 public key encoded as 64 lowercase hex characters.
    pub public_key_hex: String,
    /// 64-byte Ed25519 signature encoded as 128 lowercase hex characters.
    pub signature_hex: String,
}

/// Honest verification scope for a post-quantum signature descriptor.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PqDescriptorVerificationMode {
    /// Cryptographic transcript digest and key pin bound offline; native PQ lattice/hash
    /// signature verification is delegated to an external FIPS-204/205 verifier if required.
    DescriptorTranscriptPinned,
    /// Verified by an independently pinned FIPS-204/205 external cryptographic verifier.
    ExternalFipsVerifierAttested,
}

/// Post-quantum signature custody descriptor binding algorithm, key pin, and transcript digest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PqSignatureDescriptor {
    pub algorithm: PostQuantumSignatureAlg,
    pub fips_standard: String,
    pub key_id: String,
    /// SHA-256 digest of the serialized post-quantum public key (`sha256:<64-hex>`).
    pub public_key_sha256: String,
    /// Domain-separated SHA-256 transcript binding (`sha256:<64-hex>`).
    pub signature_binding_sha256: String,
    pub verification_mode: PqDescriptorVerificationMode,
}

/// Selective-disclosure federated attestation envelope (`decapod.federated-attestation.v1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederatedAttestationEnvelope {
    pub schema: String,
    pub attestation_id: String,
    pub issuer_org_id: String,
    pub subject: DualGitCommitAnchor,
    pub issued_at_unix: u64,
    /// Selectively disclosed public claims (SBOM/CBOM digests, formal proof IDs, summaries).
    pub disclosed_claims: BTreeMap<String, serde_json::Value>,
    /// SHA-256 commitments (`sha256:<64-hex>`) for undisclosed private claims.
    #[serde(default)]
    pub redacted_claim_digests: BTreeMap<String, String>,
    /// Deterministic SHA-256 Merkle root over all disclosed and redacted claim leaves.
    pub merkle_claims_root: String,
    /// Canonical immutable payload digest (`sha256:<64-hex>`).
    pub payload_sha256: String,
    pub hybrid_suite: HybridCustodySuite,
    pub classical_signature: ClassicalSignatureBlock,
    pub pq_signature_descriptors: Vec<PqSignatureDescriptor>,
}

/// Reason for appending an archival custody renewal link.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArchivalRenewalReason {
    ScheduledRollover,
    AlgorithmMigration,
    KeyRotation,
    HashTransition,
}

impl ArchivalRenewalReason {
    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "scheduled_rollover" => Ok(Self::ScheduledRollover),
            "algorithm_migration" => Ok(Self::AlgorithmMigration),
            "key_rotation" => Ok(Self::KeyRotation),
            "hash_transition" => Ok(Self::HashTransition),
            other => Err(DecapodError::ValidationError(format!(
                "ARCHIVAL_INVALID_RENEWAL_REASON: unknown renewal reason '{other}'"
            ))),
        }
    }
}

/// Kind of preserved governance record attached to an archival renewal link (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum GovernanceRecordKind {
    Dissent,
    Challenge,
    AuthorizedCorrection,
}

/// Preserved dissent, challenge, or forward-only authorized correction with effective time (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalGovernanceRecord {
    pub schema: String,
    pub record_id: String,
    pub kind: GovernanceRecordKind,
    pub issuer_key_id: String,
    pub target_seal_digest: String,
    pub scope: String,
    pub effective_at_unix: u64,
    pub statement: String,
    /// Must remain false; corrections append forward with `effective_at_unix` and
    /// successor keys (e.g. R1) can never rewrite R0 history.
    #[serde(default)]
    pub attempts_history_rewrite: bool,
    pub signature: ClassicalSignatureBlock,
}

/// Explicit authorized succession certificate admitting a successor key under previously
/// accepted amendment rules without preloading the successor in `OfflineTrustPolicy` (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthoritySuccessionCertificate {
    pub schema: String,
    pub certificate_id: String,
    pub predecessor_key_id: String,
    pub successor_key_id: String,
    pub successor_public_key_hex: String,
    /// Must match a previously accepted amendment rule ID in `OfflineTrustPolicy::accepted_amendment_rules`.
    pub accepted_amendment_rule_id: String,
    pub effective_at_unix: u64,
    /// Canonicalized deduplicated scopes granted to the successor (subset of predecessor scopes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_scopes: Vec<String>,
    /// Whether the successor is permitted to authorize further succession links.
    #[serde(default)]
    pub can_delegate_succession: bool,
    /// If present, indicates a proposed amendment attempting to authorize itself under its own
    /// newly proposed rule; rejected fail-closed with `ARCHIVAL_SELF_AUTHORIZING_AMENDMENT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_amendment_rule_override: Option<String>,
    /// Ed25519 signature by `predecessor_key_id` over canonical certificate digest.
    pub authorizing_signature: ClassicalSignatureBlock,
}

/// Per-layer pass/fail state for the explicit 5-layer verification breakdown (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerificationLayerState {
    Passed,
    Failed,
    NotEvaluated,
}

/// Layer 5 (observed enforcement) state kept strictly distinct from cryptographic/policy layers (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservedEnforcementLayerState {
    ObservedVerified,
    ObservedDeniedNonEffect,
    NotProvidedByArchiveSeal,
    ObservedBreach,
}

/// Explicit 5-layer verification separation (#2145):
/// (i) seal_integrity, (ii) issuer_eligibility, (iii) scoped_delegation,
/// (iv) policy_adjudication, (v) observed_enforcement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalVerificationLayers {
    pub seal_integrity: VerificationLayerState,
    pub issuer_eligibility: VerificationLayerState,
    pub scoped_delegation: VerificationLayerState,
    pub policy_adjudication: VerificationLayerState,
    pub observed_enforcement: ObservedEnforcementLayerState,
}

/// Explicit residual trust assumptions and capture limits (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalResidualTrustAssumptions {
    pub schema: String,
    pub accepted_authority_collusion_limit: String,
    pub lost_recovery_trust_limit: String,
    pub quorum_signatures_audit_prevent_capture: bool,
    pub universal_operator_root_installed: bool,
    pub assumptions: Vec<String>,
}

/// Construct the canonical residual trust assumptions block for archival and policy verdicts (#2145).
pub fn default_archival_residual_trust_assumptions() -> ArchivalResidualTrustAssumptions {
    ArchivalResidualTrustAssumptions {
        schema: ARCHIVAL_RESIDUAL_TRUST_SCHEMA.to_string(),
        accepted_authority_collusion_limit: "If the complete accepted authority set colludes, cryptographic signatures, quorums, and audit trails cannot prevent capture or self-consistent malicious issuance; offline verification exposes unilateral bypass and preserves tamper-evident dissent/history rather than guaranteeing immunity to total capture."
            .to_string(),
        lost_recovery_trust_limit: "If the initial recovery root (R0) or all accepted recovery trust anchors are lost or compromised, automated succession cannot recover trust; out-of-band human re-anchoring is required and Decapod never installs another operator as a universal root."
            .to_string(),
        quorum_signatures_audit_prevent_capture: false,
        universal_operator_root_installed: false,
        assumptions: vec![
            "Initial root R0 custody is established out-of-band before offline verification."
                .to_string(),
            "Quorum thresholds, Ed25519/PQ signatures, and append-only audit trails do not guarantee against complete accepted-authority collusion."
                .to_string(),
            "Archive seal verification alone never establishes Layer 5 observed runtime enforcement."
                .to_string(),
            "No secondary operator or external service is installed as a universal root."
                .to_string(),
        ],
    }
}

/// Signed policy statement from a named source/issuer for order-independent conflict adjudication (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssuerPolicyStatement {
    pub statement_id: String,
    pub issuer_key_id: String,
    pub source_name: String,
    pub scope: String,
    pub rule_id: String,
    /// Canonical digest of rule semantics; identical semantics from an unauthorized source name
    /// or untrusted key supplies zero grant (#2145).
    pub rule_semantics_digest: String,
    pub decision: String,
    pub effective_at_unix: u64,
    pub signature: ClassicalSignatureBlock,
}

/// Per-scope adjudication status when reconciling potentially conflicting valid issuers (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScopeConflictStatus {
    Unanimous,
    ResolvedByAcceptedPrecedence,
    UnresolvedScopedConflict,
}

/// Deterministic per-scope conflict adjudication outcome (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeAdjudicationResult {
    pub scope: String,
    pub status: ScopeConflictStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winning_issuer_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winning_source_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winning_decision: Option<String>,
    #[serde(default)]
    pub participating_statement_ids: Vec<String>,
    #[serde(default)]
    pub dissenting_statement_ids: Vec<String>,
    pub reason: String,
}

/// Order-independent adjudication verdict across conflicting valid issuers (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConflictAdjudicationVerdict {
    pub schema: String,
    pub order_independent_digest: String,
    pub scope_results: Vec<ScopeAdjudicationResult>,
    pub blocked_scopes: Vec<String>,
    pub available_unrelated_scopes: Vec<String>,
    pub unrelated_local_work_available: bool,
    pub rejected_statements: Vec<String>,
    pub residual_trust_assumptions: ArchivalResidualTrustAssumptions,
}

/// Freshness-dependent authority observation snapshot (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FreshnessObservation {
    pub observation_id: String,
    pub observed_at_unix: u64,
    pub valid_until_unix: u64,
    pub authority_key_id: String,
    pub observation_digest: String,
    pub authority_signature_verified: bool,
}

/// Historical replay portability status kept separate from active enforceability (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoricalPortabilityStatus {
    ReproducibleOffline,
    HistoricalVerificationFailed,
}

/// Current active enforceability status for a freshness-dependent operation (#2145).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CurrentEnforceabilityStatus {
    Admissible,
    ExpiredOffline,
    StaleOrOutOfOrderReconnect,
    MissingCapabilityOrAuthority,
}

/// Adjudication separating historical portability from current enforceability (#2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FreshnessAdjudicationVerdict {
    pub schema: String,
    pub historical_portability: HistoricalPortabilityStatus,
    pub current_enforceability: CurrentEnforceabilityStatus,
    pub active_authority_renewed: bool,
    pub evaluated_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest_seen_observation_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incoming_observation_unix: Option<u64>,
    #[serde(default)]
    pub missing_capabilities: Vec<String>,
    pub reason: String,
    pub corrective_next_action: String,
    pub residual_trust_assumptions: ArchivalResidualTrustAssumptions,
}

/// One append-only hash-chained archival renewal / re-sealing record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalRenewalLink {
    /// Strictly contiguous 1-based sequence number (`1, 2, 3, ...`).
    pub sequence: u64,
    /// Seal digest of the preceding link (or `genesis_seal_digest` when `sequence == 1`).
    pub previous_seal_digest: String,
    /// Monotonic Unix epoch timestamp of this renewal (`>= previous_timestamp`).
    pub renewed_at_unix: u64,
    pub reason: ArchivalRenewalReason,
    /// Must always equal `ArchivalCustodySeal::genesis_payload_sha256` without alteration.
    pub preserved_genesis_payload_sha256: String,
    pub new_suite: HybridCustodySuite,
    pub new_classical_signature: ClassicalSignatureBlock,
    pub new_pq_descriptors: Vec<PqSignatureDescriptor>,
    /// Canonical SHA-256 digest of this renewal link (`sha256:<64-hex>`).
    pub link_seal_digest: String,
    /// Optional R0-rooted succession certificate admitting a successor key without preloading it (#2145).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub succession_certificate: Option<AuthoritySuccessionCertificate>,
    /// Optional canonical scopes exercised by this renewal link (#2145).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claimed_scopes: Vec<String>,
    /// Optional preserved dissent, challenge, and forward-only authorized correction records (#2145).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub governance_records: Vec<ArchivalGovernanceRecord>,
}

/// 30-year archival custody seal wrapping a federated attestation and hash-chained renewals
/// (`decapod.archival-seal.v1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalCustodySeal {
    pub schema: String,
    pub seal_id: String,
    pub retention_horizon_years: u32,
    pub created_at_unix: u64,
    pub target_expiry_unix: u64,
    /// Immutable digest of the original attested payload; preserved untouched across renewals.
    pub genesis_payload_sha256: String,
    pub attestation: FederatedAttestationEnvelope,
    pub genesis_seal_digest: String,
    #[serde(default)]
    pub renewal_chain: Vec<ArchivalRenewalLink>,
    pub current_head_seal_digest: String,
}

/// Offline verification policy for upstream attestation / archival seal verification.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OfflineTrustPolicy {
    /// Optional map of `key_id -> expected Ed25519 64-hex public key` (root-only R0 supported).
    #[serde(default)]
    pub trusted_ed25519_keys: BTreeMap<String, String>,
    /// Optional expected upstream repository ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    /// Optional expected commit SHA (matched against either SHA-1 or SHA-256 anchor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_commit_sha: Option<String>,
    /// Require at least one conservative FIPS 205 hash-based backup descriptor (`SLH-DSA`).
    #[serde(default)]
    pub require_fips205_archival_backup: bool,
    /// Previously accepted amendment rule IDs governing authorized key succession under R0 (#2145).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_amendment_rules: Vec<String>,
    /// Optional per-key canonical scope grants (`key_id -> allowed scopes`) (#2145).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_scopes: BTreeMap<String, Vec<String>>,
    /// Optional required scope that issuers/renewals must cover (#2145).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_scope: Option<String>,
    /// Optional authorized source name bindings (`key_id -> canonical source_name`) (#2145).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub authorized_source_names: BTreeMap<String, String>,
    /// Optional pre-existing issuer precedence order (`highest priority first`) for conflict adjudication (#2145).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issuer_precedence: Vec<String>,
    /// Optional independently observed enforcement state for Layer 5 (#2145).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_enforcement_status: Option<ObservedEnforcementLayerState>,
}

/// Deterministic offline verification verdict for a federated attestation or archival seal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivalVerificationVerdict {
    pub schema: String,
    pub target_schema: String,
    pub valid: bool,
    pub offline_verified: bool,
    pub classical_ed25519_verified: bool,
    pub pq_descriptors_verified: bool,
    pub merkle_selective_disclosure_verified: bool,
    pub renewal_chain_length: usize,
    pub genesis_payload_preserved: bool,
    pub head_seal_digest: String,
    pub violations: Vec<String>,
    /// Explicit 5-layer separation: seal_integrity, issuer_eligibility, scoped_delegation,
    /// policy_adjudication, and observed_enforcement (#2145).
    pub layers: ArchivalVerificationLayers,
    /// Keys admitted during verification (initial trusted roots plus any verified R0-rooted successors).
    #[serde(default)]
    pub admitted_keys: Vec<String>,
    /// Preserved dissent, challenge, and forward-only authorized correction records with effective times (#2145).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_governance_records: Vec<ArchivalGovernanceRecord>,
    /// Explicit residual trust assumptions and capture limits (#2145).
    pub residual_trust_assumptions: ArchivalResidualTrustAssumptions,
}

/// Ephemeral or loaded Ed25519 signing identity for sealing federated attestations and renewals.
pub struct CustodySigningKey {
    key_id: String,
    keypair: Ed25519KeyPair,
}

impl CustodySigningKey {
    /// Generate a fresh Ed25519 signing key using OS CSPRNG.
    pub fn generate(key_id: impl Into<String>) -> Result<Self, DecapodError> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| {
            DecapodError::ValidationError("ATTESTATION_KEYGEN_FAILED: Ed25519 keygen error".into())
        })?;
        let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| {
            DecapodError::ValidationError(
                "ATTESTATION_KEYGEN_FAILED: Ed25519 pkcs8 load error".into(),
            )
        })?;
        Ok(Self {
            key_id: key_id.into(),
            keypair,
        })
    }

    /// Deterministically derive a signing key from a 32-byte seed (useful for reproducible test vectors).
    pub fn from_seed(key_id: impl Into<String>, seed: &[u8; 32]) -> Result<Self, DecapodError> {
        let keypair = Ed25519KeyPair::from_seed_unchecked(seed).map_err(|_| {
            DecapodError::ValidationError(
                "ATTESTATION_KEY_SEED_FAILED: invalid Ed25519 seed".into(),
            )
        })?;
        Ok(Self {
            key_id: key_id.into(),
            keypair,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn public_key_hex(&self) -> String {
        hex_encode(self.keypair.public_key().as_ref())
    }

    /// Sign a domain-separated payload digest with Ed25519.
    pub fn sign_domain_message(&self, domain: &str, message: &str) -> ClassicalSignatureBlock {
        let signing_input = format!("{domain}:{message}");
        let sig = self.keypair.sign(signing_input.as_bytes());
        ClassicalSignatureBlock {
            algorithm: ClassicalSignatureAlg::Ed25519,
            key_id: self.key_id.clone(),
            public_key_hex: self.public_key_hex(),
            signature_hex: hex_encode(sig.as_ref()),
        }
    }
}

/// Input parameters for publishing a selective-disclosure federated attestation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublishAttestationInput {
    pub attestation_id: String,
    pub issuer_org_id: String,
    pub subject: DualGitCommitAnchor,
    pub issued_at_unix: u64,
    pub disclosed_claims: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub redacted_claim_digests: BTreeMap<String, String>,
    pub hybrid_suite: HybridCustodySuite,
    pub pq_key_id: String,
    pub pq_public_key_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_backup_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pq_backup_public_key_sha256: Option<String>,
}

/// Compute the deterministic SHA-256 Merkle root over all disclosed and redacted claim leaves.
pub fn compute_claims_merkle_root(
    disclosed: &BTreeMap<String, serde_json::Value>,
    redacted: &BTreeMap<String, String>,
) -> Result<String, DecapodError> {
    let mut leaves: BTreeMap<String, [u8; 32]> = BTreeMap::new();
    for (k, v) in disclosed {
        let canonical = serde_json::to_vec(v).map_err(|e| {
            DecapodError::ValidationError(format!("ATTESTATION_CLAIM_SERIALIZE_ERROR: {e}"))
        })?;
        let mut h = Sha256::new();
        h.update(b"decapod.claim-leaf.disclosed.v1:");
        h.update(k.as_bytes());
        h.update(b"\0");
        h.update(&canonical);
        leaves.insert(k.clone(), h.finalize().into());
    }
    for (k, digest) in redacted {
        if leaves.contains_key(k) {
            return Err(DecapodError::ValidationError(format!(
                "ATTESTATION_DUPLICATE_CLAIM_KEY: '{k}' cannot be both disclosed and redacted"
            )));
        }
        let mut h = Sha256::new();
        h.update(b"decapod.claim-leaf.redacted.v1:");
        h.update(k.as_bytes());
        h.update(b"\0");
        h.update(digest.as_bytes());
        leaves.insert(k.clone(), h.finalize().into());
    }

    if leaves.is_empty() {
        let mut h = Sha256::new();
        h.update(b"decapod.claims-merkle.empty.v1");
        return Ok(format!("sha256:{:x}", h.finalize()));
    }

    let mut level: Vec<[u8; 32]> = leaves.into_values().collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut idx = 0;
        while idx < level.len() {
            let left = level[idx];
            let right = if idx + 1 < level.len() {
                level[idx + 1]
            } else {
                left
            };
            let mut h = Sha256::new();
            h.update(b"decapod.claims-merkle.node.v1:");
            h.update(left);
            h.update(right);
            next.push(h.finalize().into());
            idx += 2;
        }
        level = next;
    }
    Ok(format!("sha256:{}", hex_encode(&level[0])))
}

/// Compute canonical immutable payload digest for a `FederatedAttestationEnvelope`.
pub fn compute_attestation_payload_sha256(
    attestation_id: &str,
    issuer_org_id: &str,
    subject: &DualGitCommitAnchor,
    issued_at_unix: u64,
    merkle_claims_root: &str,
    disclosed_claims: &BTreeMap<String, serde_json::Value>,
    redacted_claim_digests: &BTreeMap<String, String>,
) -> Result<String, DecapodError> {
    let payload_obj = serde_json::json!({
        "schema": FEDERATED_ATTESTATION_SCHEMA,
        "attestation_id": attestation_id,
        "issuer_org_id": issuer_org_id,
        "subject": subject,
        "issued_at_unix": issued_at_unix,
        "merkle_claims_root": merkle_claims_root,
        "disclosed_claims": disclosed_claims,
        "redacted_claim_digests": redacted_claim_digests,
    });
    let bytes = serde_json::to_vec(&payload_obj).map_err(|e| {
        DecapodError::ValidationError(format!("ATTESTATION_PAYLOAD_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.federated-attestation.payload.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

/// Compute deterministic domain-separated PQ signature transcript binding digest.
pub fn compute_pq_signature_binding(
    alg: PostQuantumSignatureAlg,
    key_id: &str,
    public_key_sha256: &str,
    target_digest: &str,
) -> String {
    let mut h = Sha256::new();
    h.update(b"decapod.pq-signature-binding.v1:");
    h.update(alg.as_str().as_bytes());
    h.update(b":");
    h.update(alg.fips_standard().as_bytes());
    h.update(b":");
    h.update(key_id.as_bytes());
    h.update(b":");
    h.update(public_key_sha256.as_bytes());
    h.update(b":");
    h.update(target_digest.as_bytes());
    format!("sha256:{:x}", h.finalize())
}

/// Publish and sign a selective-disclosure `FederatedAttestationEnvelope`.
pub fn publish_federated_attestation(
    input: &PublishAttestationInput,
    signing_key: &CustodySigningKey,
) -> Result<FederatedAttestationEnvelope, DecapodError> {
    validate_dual_anchor(&input.subject)?;
    validate_no_private_leakage(&input.disclosed_claims)?;
    for digest in input.redacted_claim_digests.values() {
        if !is_valid_sha256_prefixed(digest) {
            return Err(DecapodError::ValidationError(
                "ATTESTATION_INVALID_REDACTED_DIGEST: redacted claim digests must be sha256:<64-hex>"
                    .into(),
            ));
        }
    }
    if !is_valid_sha256_prefixed(&input.pq_public_key_sha256) {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_PQ_KEY_DIGEST: pq_public_key_sha256 must be sha256:<64-hex>"
                .into(),
        ));
    }

    let merkle_claims_root =
        compute_claims_merkle_root(&input.disclosed_claims, &input.redacted_claim_digests)?;
    let payload_sha256 = compute_attestation_payload_sha256(
        &input.attestation_id,
        &input.issuer_org_id,
        &input.subject,
        input.issued_at_unix,
        &merkle_claims_root,
        &input.disclosed_claims,
        &input.redacted_claim_digests,
    )?;

    let classical_signature =
        signing_key.sign_domain_message(FEDERATED_ATTESTATION_SCHEMA, &payload_sha256);

    let mut pq_descriptors = vec![PqSignatureDescriptor {
        algorithm: input.hybrid_suite.pq_signature_alg,
        fips_standard: input
            .hybrid_suite
            .pq_signature_alg
            .fips_standard()
            .to_string(),
        key_id: input.pq_key_id.clone(),
        public_key_sha256: input.pq_public_key_sha256.clone(),
        signature_binding_sha256: compute_pq_signature_binding(
            input.hybrid_suite.pq_signature_alg,
            &input.pq_key_id,
            &input.pq_public_key_sha256,
            &payload_sha256,
        ),
        verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
    }];

    if let Some(backup_alg) = input.hybrid_suite.pq_archival_backup_alg {
        let backup_key_id = input
            .pq_backup_key_id
            .clone()
            .unwrap_or_else(|| format!("{}-archival-backup", input.pq_key_id));
        let backup_pk_sha = input
            .pq_backup_public_key_sha256
            .clone()
            .unwrap_or_else(|| input.pq_public_key_sha256.clone());
        if !is_valid_sha256_prefixed(&backup_pk_sha) {
            return Err(DecapodError::ValidationError(
                "ATTESTATION_INVALID_PQ_BACKUP_DIGEST: pq_backup_public_key_sha256 must be sha256:<64-hex>"
                    .into(),
            ));
        }
        pq_descriptors.push(PqSignatureDescriptor {
            algorithm: backup_alg,
            fips_standard: backup_alg.fips_standard().to_string(),
            key_id: backup_key_id.clone(),
            public_key_sha256: backup_pk_sha.clone(),
            signature_binding_sha256: compute_pq_signature_binding(
                backup_alg,
                &backup_key_id,
                &backup_pk_sha,
                &payload_sha256,
            ),
            verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
        });
    }

    Ok(FederatedAttestationEnvelope {
        schema: FEDERATED_ATTESTATION_SCHEMA.to_string(),
        attestation_id: input.attestation_id.clone(),
        issuer_org_id: input.issuer_org_id.clone(),
        subject: input.subject.clone(),
        issued_at_unix: input.issued_at_unix,
        disclosed_claims: input.disclosed_claims.clone(),
        redacted_claim_digests: input.redacted_claim_digests.clone(),
        merkle_claims_root,
        payload_sha256,
        hybrid_suite: input.hybrid_suite.clone(),
        classical_signature,
        pq_signature_descriptors: pq_descriptors,
    })
}

/// Seal a `FederatedAttestationEnvelope` into a 30-year `ArchivalCustodySeal`.
pub fn create_archival_custody_seal(
    seal_id: impl Into<String>,
    attestation: FederatedAttestationEnvelope,
    retention_horizon_years: u32,
    created_at_unix: u64,
) -> Result<ArchivalCustodySeal, DecapodError> {
    if retention_horizon_years < MIN_RETENTION_HORIZON_YEARS {
        return Err(DecapodError::ValidationError(format!(
            "ARCHIVAL_RETENTION_TOO_SHORT: retention_horizon_years {retention_horizon_years} < minimum {MIN_RETENTION_HORIZON_YEARS}"
        )));
    }
    let genesis_payload_sha256 = attestation.payload_sha256.clone();
    let target_expiry_unix = created_at_unix
        .saturating_add((retention_horizon_years as u64).saturating_mul(SECONDS_PER_YEAR));
    let seal_id = seal_id.into();
    let genesis_seal_digest = compute_genesis_seal_digest(
        &seal_id,
        retention_horizon_years,
        created_at_unix,
        target_expiry_unix,
        &genesis_payload_sha256,
        &attestation,
    )?;

    Ok(ArchivalCustodySeal {
        schema: ARCHIVAL_SEAL_SCHEMA.to_string(),
        seal_id,
        retention_horizon_years,
        created_at_unix,
        target_expiry_unix,
        genesis_payload_sha256,
        attestation,
        genesis_seal_digest: genesis_seal_digest.clone(),
        renewal_chain: Vec::new(),
        current_head_seal_digest: genesis_seal_digest,
    })
}

/// Append a hash-chained archival renewal / algorithm-migration link to an existing seal
/// WITHOUT ever modifying `genesis_payload_sha256` or historical attestation payload bytes.
#[allow(clippy::too_many_arguments)]
pub fn append_archival_renewal(
    seal: &mut ArchivalCustodySeal,
    renewed_at_unix: u64,
    reason: ArchivalRenewalReason,
    new_suite: HybridCustodySuite,
    new_signing_key: &CustodySigningKey,
    new_pq_key_id: impl Into<String>,
    new_pq_public_key_sha256: impl Into<String>,
) -> Result<ArchivalRenewalLink, DecapodError> {
    let prev_ts = seal
        .renewal_chain
        .last()
        .map(|l| l.renewed_at_unix)
        .unwrap_or(seal.created_at_unix);
    if renewed_at_unix < prev_ts {
        return Err(DecapodError::ValidationError(format!(
            "ARCHIVAL_RENEWAL_NON_MONOTONIC: renewed_at_unix {renewed_at_unix} < previous {prev_ts}"
        )));
    }
    let pq_pk_sha = new_pq_public_key_sha256.into();
    if !is_valid_sha256_prefixed(&pq_pk_sha) {
        return Err(DecapodError::ValidationError(
            "ARCHIVAL_INVALID_PQ_KEY_DIGEST: new_pq_public_key_sha256 must be sha256:<64-hex>"
                .into(),
        ));
    }

    let sequence = (seal.renewal_chain.len() as u64).saturating_add(1);
    let previous_seal_digest = seal.current_head_seal_digest.clone();
    let preserved_genesis_payload_sha256 = seal.genesis_payload_sha256.clone();
    let pq_key_id = new_pq_key_id.into();

    let signing_target = format!(
        "{sequence}:{previous_seal_digest}:{preserved_genesis_payload_sha256}:{renewed_at_unix}"
    );
    let new_classical_signature =
        new_signing_key.sign_domain_message("decapod.archival-renewal.v1", &signing_target);

    let mut new_pq_descriptors = vec![PqSignatureDescriptor {
        algorithm: new_suite.pq_signature_alg,
        fips_standard: new_suite.pq_signature_alg.fips_standard().to_string(),
        key_id: pq_key_id.clone(),
        public_key_sha256: pq_pk_sha.clone(),
        signature_binding_sha256: compute_pq_signature_binding(
            new_suite.pq_signature_alg,
            &pq_key_id,
            &pq_pk_sha,
            &signing_target,
        ),
        verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
    }];
    if let Some(backup_alg) = new_suite.pq_archival_backup_alg {
        let backup_key = format!("{pq_key_id}-backup");
        new_pq_descriptors.push(PqSignatureDescriptor {
            algorithm: backup_alg,
            fips_standard: backup_alg.fips_standard().to_string(),
            key_id: backup_key.clone(),
            public_key_sha256: pq_pk_sha.clone(),
            signature_binding_sha256: compute_pq_signature_binding(
                backup_alg,
                &backup_key,
                &pq_pk_sha,
                &signing_target,
            ),
            verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
        });
    }

    let mut link = ArchivalRenewalLink {
        sequence,
        previous_seal_digest,
        renewed_at_unix,
        reason,
        preserved_genesis_payload_sha256,
        new_suite,
        new_classical_signature,
        new_pq_descriptors,
        link_seal_digest: String::new(),
        succession_certificate: None,
        claimed_scopes: Vec::new(),
        governance_records: Vec::new(),
    };
    link.link_seal_digest = compute_renewal_link_digest(&link)?;
    seal.current_head_seal_digest = link.link_seal_digest.clone();
    seal.renewal_chain.push(link.clone());
    Ok(link)
}

/// Canonicalize and deduplicate a scope list so repetition never inflates weight.
pub fn canonicalize_scope_set(scopes: &[String]) -> Vec<String> {
    scopes
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Compute canonical SHA-256 digest of an `AuthoritySuccessionCertificate` excluding its signature.
pub fn compute_succession_certificate_digest(
    cert: &AuthoritySuccessionCertificate,
) -> Result<String, DecapodError> {
    let body = serde_json::json!({
        "schema": cert.schema,
        "certificate_id": cert.certificate_id,
        "predecessor_key_id": cert.predecessor_key_id,
        "successor_key_id": cert.successor_key_id,
        "successor_public_key_hex": cert.successor_public_key_hex,
        "accepted_amendment_rule_id": cert.accepted_amendment_rule_id,
        "effective_at_unix": cert.effective_at_unix,
        "allowed_scopes": canonicalize_scope_set(&cert.allowed_scopes),
        "can_delegate_succession": cert.can_delegate_succession,
        "proposed_amendment_rule_override": cert.proposed_amendment_rule_override,
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| {
        DecapodError::ValidationError(format!("ARCHIVAL_SUCCESSION_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.archival-succession.payload.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

/// Issue a signed `AuthoritySuccessionCertificate` admitting `successor_key` under
/// `predecessor_key`'s previously accepted amendment rule (#2145).
#[allow(clippy::too_many_arguments)]
pub fn issue_authority_succession_certificate(
    certificate_id: impl Into<String>,
    predecessor_key: &CustodySigningKey,
    successor_key: &CustodySigningKey,
    accepted_amendment_rule_id: impl Into<String>,
    effective_at_unix: u64,
    allowed_scopes: Vec<String>,
    can_delegate_succession: bool,
) -> Result<AuthoritySuccessionCertificate, DecapodError> {
    let mut cert = AuthoritySuccessionCertificate {
        schema: ARCHIVAL_SUCCESSION_SCHEMA.to_string(),
        certificate_id: certificate_id.into(),
        predecessor_key_id: predecessor_key.key_id().to_string(),
        successor_key_id: successor_key.key_id().to_string(),
        successor_public_key_hex: successor_key.public_key_hex(),
        accepted_amendment_rule_id: accepted_amendment_rule_id.into(),
        effective_at_unix,
        allowed_scopes: canonicalize_scope_set(&allowed_scopes),
        can_delegate_succession,
        proposed_amendment_rule_override: None,
        authorizing_signature: ClassicalSignatureBlock {
            algorithm: ClassicalSignatureAlg::Ed25519,
            key_id: predecessor_key.key_id().to_string(),
            public_key_hex: predecessor_key.public_key_hex(),
            signature_hex: String::new(),
        },
    };
    let digest = compute_succession_certificate_digest(&cert)?;
    cert.authorizing_signature =
        predecessor_key.sign_domain_message(ARCHIVAL_SUCCESSION_SCHEMA, &digest);
    Ok(cert)
}

/// Compute canonical SHA-256 digest of an `ArchivalGovernanceRecord` excluding its signature.
pub fn compute_governance_record_digest(
    record: &ArchivalGovernanceRecord,
) -> Result<String, DecapodError> {
    let body = serde_json::json!({
        "schema": record.schema,
        "record_id": record.record_id,
        "kind": record.kind,
        "issuer_key_id": record.issuer_key_id,
        "target_seal_digest": record.target_seal_digest,
        "scope": record.scope,
        "effective_at_unix": record.effective_at_unix,
        "statement": record.statement,
        "attempts_history_rewrite": record.attempts_history_rewrite,
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| {
        DecapodError::ValidationError(format!("ARCHIVAL_GOVERNANCE_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.archival-governance-record.payload.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

/// Sign a preserved dissent, challenge, or forward-only authorized correction record (#2145).
#[allow(clippy::too_many_arguments)]
pub fn sign_archival_governance_record(
    record_id: impl Into<String>,
    kind: GovernanceRecordKind,
    signing_key: &CustodySigningKey,
    target_seal_digest: impl Into<String>,
    scope: impl Into<String>,
    effective_at_unix: u64,
    statement: impl Into<String>,
    attempts_history_rewrite: bool,
) -> Result<ArchivalGovernanceRecord, DecapodError> {
    let mut rec = ArchivalGovernanceRecord {
        schema: ARCHIVAL_GOVERNANCE_RECORD_SCHEMA.to_string(),
        record_id: record_id.into(),
        kind,
        issuer_key_id: signing_key.key_id().to_string(),
        target_seal_digest: target_seal_digest.into(),
        scope: scope.into(),
        effective_at_unix,
        statement: statement.into(),
        attempts_history_rewrite,
        signature: ClassicalSignatureBlock {
            algorithm: ClassicalSignatureAlg::Ed25519,
            key_id: signing_key.key_id().to_string(),
            public_key_hex: signing_key.public_key_hex(),
            signature_hex: String::new(),
        },
    };
    let digest = compute_governance_record_digest(&rec)?;
    rec.signature = signing_key.sign_domain_message(ARCHIVAL_GOVERNANCE_RECORD_SCHEMA, &digest);
    Ok(rec)
}

/// Append a renewal link carrying an optional R0-rooted succession certificate, claimed scopes,
/// and preserved governance records (dissent/challenge/authorized correction) (#2145).
#[allow(clippy::too_many_arguments)]
pub fn append_archival_renewal_with_governance(
    seal: &mut ArchivalCustodySeal,
    renewed_at_unix: u64,
    reason: ArchivalRenewalReason,
    new_suite: HybridCustodySuite,
    new_signing_key: &CustodySigningKey,
    new_pq_key_id: impl Into<String>,
    new_pq_public_key_sha256: impl Into<String>,
    succession_certificate: Option<AuthoritySuccessionCertificate>,
    claimed_scopes: Vec<String>,
    governance_records: Vec<ArchivalGovernanceRecord>,
) -> Result<ArchivalRenewalLink, DecapodError> {
    let prev_ts = seal
        .renewal_chain
        .last()
        .map(|l| l.renewed_at_unix)
        .unwrap_or(seal.created_at_unix);
    if renewed_at_unix < prev_ts {
        return Err(DecapodError::ValidationError(format!(
            "ARCHIVAL_RENEWAL_NON_MONOTONIC: renewed_at_unix {renewed_at_unix} < previous {prev_ts}"
        )));
    }
    let pq_pk_sha = new_pq_public_key_sha256.into();
    if !is_valid_sha256_prefixed(&pq_pk_sha) {
        return Err(DecapodError::ValidationError(
            "ARCHIVAL_INVALID_PQ_KEY_DIGEST: new_pq_public_key_sha256 must be sha256:<64-hex>"
                .into(),
        ));
    }

    let sequence = (seal.renewal_chain.len() as u64).saturating_add(1);
    let previous_seal_digest = seal.current_head_seal_digest.clone();
    let preserved_genesis_payload_sha256 = seal.genesis_payload_sha256.clone();
    let pq_key_id = new_pq_key_id.into();

    let signing_target = format!(
        "{sequence}:{previous_seal_digest}:{preserved_genesis_payload_sha256}:{renewed_at_unix}"
    );
    let new_classical_signature =
        new_signing_key.sign_domain_message("decapod.archival-renewal.v1", &signing_target);

    let mut new_pq_descriptors = vec![PqSignatureDescriptor {
        algorithm: new_suite.pq_signature_alg,
        fips_standard: new_suite.pq_signature_alg.fips_standard().to_string(),
        key_id: pq_key_id.clone(),
        public_key_sha256: pq_pk_sha.clone(),
        signature_binding_sha256: compute_pq_signature_binding(
            new_suite.pq_signature_alg,
            &pq_key_id,
            &pq_pk_sha,
            &signing_target,
        ),
        verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
    }];
    if let Some(backup_alg) = new_suite.pq_archival_backup_alg {
        let backup_key = format!("{pq_key_id}-backup");
        new_pq_descriptors.push(PqSignatureDescriptor {
            algorithm: backup_alg,
            fips_standard: backup_alg.fips_standard().to_string(),
            key_id: backup_key.clone(),
            public_key_sha256: pq_pk_sha.clone(),
            signature_binding_sha256: compute_pq_signature_binding(
                backup_alg,
                &backup_key,
                &pq_pk_sha,
                &signing_target,
            ),
            verification_mode: PqDescriptorVerificationMode::DescriptorTranscriptPinned,
        });
    }

    let mut link = ArchivalRenewalLink {
        sequence,
        previous_seal_digest,
        renewed_at_unix,
        reason,
        preserved_genesis_payload_sha256,
        new_suite,
        new_classical_signature,
        new_pq_descriptors,
        link_seal_digest: String::new(),
        succession_certificate,
        claimed_scopes: canonicalize_scope_set(&claimed_scopes),
        governance_records,
    };
    link.link_seal_digest = compute_renewal_link_digest(&link)?;
    seal.current_head_seal_digest = link.link_seal_digest.clone();
    seal.renewal_chain.push(link.clone());
    Ok(link)
}

/// Sign an `IssuerPolicyStatement` for order-independent conflicting-issuer adjudication (#2145).
#[allow(clippy::too_many_arguments)]
pub fn sign_issuer_policy_statement(
    statement_id: impl Into<String>,
    signing_key: &CustodySigningKey,
    source_name: impl Into<String>,
    scope: impl Into<String>,
    rule_id: impl Into<String>,
    rule_semantics_digest: impl Into<String>,
    decision: impl Into<String>,
    effective_at_unix: u64,
) -> Result<IssuerPolicyStatement, DecapodError> {
    let mut stmt = IssuerPolicyStatement {
        statement_id: statement_id.into(),
        issuer_key_id: signing_key.key_id().to_string(),
        source_name: source_name.into(),
        scope: scope.into(),
        rule_id: rule_id.into(),
        rule_semantics_digest: rule_semantics_digest.into(),
        decision: decision.into(),
        effective_at_unix,
        signature: ClassicalSignatureBlock {
            algorithm: ClassicalSignatureAlg::Ed25519,
            key_id: signing_key.key_id().to_string(),
            public_key_hex: signing_key.public_key_hex(),
            signature_hex: String::new(),
        },
    };
    let digest = compute_policy_statement_digest(&stmt)?;
    stmt.signature = signing_key.sign_domain_message("decapod.issuer-policy-statement.v1", &digest);
    Ok(stmt)
}

fn compute_policy_statement_digest(stmt: &IssuerPolicyStatement) -> Result<String, DecapodError> {
    let body = serde_json::json!({
        "statement_id": stmt.statement_id,
        "issuer_key_id": stmt.issuer_key_id,
        "source_name": stmt.source_name,
        "scope": stmt.scope,
        "rule_id": stmt.rule_id,
        "rule_semantics_digest": stmt.rule_semantics_digest,
        "decision": stmt.decision,
        "effective_at_unix": stmt.effective_at_unix,
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| {
        DecapodError::ValidationError(format!("POLICY_STATEMENT_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.issuer-policy-statement.payload.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

/// Adjudicate potentially conflicting signed policy statements in a strictly order-independent
/// manner (`[A, B]` == `[B, A]`), applying previously accepted precedence or reporting
/// unresolved scoped conflicts while keeping unrelated local work available (#2145).
pub fn adjudicate_conflicting_issuers(
    statements: &[IssuerPolicyStatement],
    policy: &OfflineTrustPolicy,
    unrelated_local_scopes: &[String],
) -> ConflictAdjudicationVerdict {
    let mut rejected = Vec::new();
    let mut by_scope: BTreeMap<String, Vec<IssuerPolicyStatement>> = BTreeMap::new();

    for stmt in statements {
        let digest = match compute_policy_statement_digest(stmt) {
            Ok(d) => d,
            Err(e) => {
                rejected.push(format!("{}: {e}", stmt.statement_id));
                continue;
            }
        };
        if stmt.signature.key_id != stmt.issuer_key_id {
            rejected.push(format!(
                "{}: ARCHIVAL_ISSUER_KEY_MISMATCH: signature key_id '{}' != issuer_key_id '{}'",
                stmt.statement_id, stmt.signature.key_id, stmt.issuer_key_id
            ));
            continue;
        }
        if let Err(code) = verify_ed25519_block(
            &stmt.signature,
            "decapod.issuer-policy-statement.v1",
            &digest,
            &policy.trusted_ed25519_keys,
        ) {
            rejected.push(format!("{}: {code}", stmt.statement_id));
            continue;
        }
        if !policy.authorized_source_names.is_empty() {
            match policy.authorized_source_names.get(&stmt.issuer_key_id) {
                Some(expected_source) if expected_source == &stmt.source_name => {}
                _ => {
                    rejected.push(format!(
                        "{}: ARCHIVAL_UNAUTHORIZED_SOURCE_NAME: source '{}' is not authorized for issuer '{}' (semantic equivalence supplies zero grant)",
                        stmt.statement_id, stmt.source_name, stmt.issuer_key_id
                    ));
                    continue;
                }
            }
        }
        if let Some(allowed) = policy.key_scopes.get(&stmt.issuer_key_id) {
            let canonical_allowed: BTreeSet<String> =
                canonicalize_scope_set(allowed).into_iter().collect();
            if !canonical_allowed.contains(stmt.scope.trim()) {
                rejected.push(format!(
                    "{}: ARCHIVAL_SIGNER_OUTSIDE_SCOPE: issuer '{}' is not authorized for scope '{}'",
                    stmt.statement_id, stmt.issuer_key_id, stmt.scope
                ));
                continue;
            }
        }
        by_scope
            .entry(stmt.scope.trim().to_string())
            .or_default()
            .push(stmt.clone());
    }
    rejected.sort();

    let mut scope_results = Vec::new();
    let mut blocked_scopes = BTreeSet::new();

    for (scope, mut group) in by_scope {
        // Canonical sort ensures strict order-independence regardless of input arrival order.
        group.sort_by(|a, b| {
            (
                &a.issuer_key_id,
                &a.source_name,
                &a.rule_id,
                &a.decision,
                a.effective_at_unix,
                &a.statement_id,
            )
                .cmp(&(
                    &b.issuer_key_id,
                    &b.source_name,
                    &b.rule_id,
                    &b.decision,
                    b.effective_at_unix,
                    &b.statement_id,
                ))
        });

        let participating_ids: Vec<String> = group.iter().map(|s| s.statement_id.clone()).collect();
        let distinct_decisions: BTreeSet<&str> =
            group.iter().map(|s| s.decision.as_str()).collect();

        if distinct_decisions.len() == 1 {
            let winner = &group[0];
            scope_results.push(ScopeAdjudicationResult {
                scope,
                status: ScopeConflictStatus::Unanimous,
                winning_issuer_key_id: Some(winner.issuer_key_id.clone()),
                winning_source_name: Some(winner.source_name.clone()),
                winning_decision: Some(winner.decision.clone()),
                participating_statement_ids: participating_ids,
                dissenting_statement_ids: Vec::new(),
                reason: "All valid authorized issuers agree on this scope.".to_string(),
            });
            continue;
        }

        // Conflicting valid issuers: apply previously accepted precedence if uniquely ordered.
        let ranked: Vec<(usize, &IssuerPolicyStatement)> = group
            .iter()
            .filter_map(|s| {
                policy
                    .issuer_precedence
                    .iter()
                    .position(|id| id == &s.issuer_key_id)
                    .map(|rank| (rank, s))
            })
            .collect();

        let best_rank = ranked.iter().map(|(r, _)| *r).min();
        let best_candidates: Vec<&IssuerPolicyStatement> = best_rank
            .map(|br| {
                ranked
                    .iter()
                    .filter(|(r, _)| *r == br)
                    .map(|(_, s)| *s)
                    .collect()
            })
            .unwrap_or_default();
        let best_decisions: BTreeSet<&str> = best_candidates
            .iter()
            .map(|s| s.decision.as_str())
            .collect();

        if let Some(winner) = best_candidates.first()
            && best_decisions.len() == 1
        {
            let dissenting: Vec<String> = group
                .iter()
                .filter(|s| s.decision != winner.decision)
                .map(|s| s.statement_id.clone())
                .collect();
            scope_results.push(ScopeAdjudicationResult {
                scope,
                status: ScopeConflictStatus::ResolvedByAcceptedPrecedence,
                winning_issuer_key_id: Some(winner.issuer_key_id.clone()),
                winning_source_name: Some(winner.source_name.clone()),
                winning_decision: Some(winner.decision.clone()),
                participating_statement_ids: participating_ids,
                dissenting_statement_ids: dissenting,
                reason: format!(
                    "Conflicting valid issuers resolved via previously accepted precedence favoring '{}'; dissenting statements preserved.",
                    winner.issuer_key_id
                ),
            });
        } else {
            blocked_scopes.insert(scope.clone());
            scope_results.push(ScopeAdjudicationResult {
                scope,
                status: ScopeConflictStatus::UnresolvedScopedConflict,
                winning_issuer_key_id: None,
                winning_source_name: None,
                winning_decision: None,
                participating_statement_ids: participating_ids.clone(),
                dissenting_statement_ids: participating_ids,
                reason: "Conflicting valid issuers lack a unique previously accepted precedence rule for this scope; scope remains blocked while unrelated local work stays available."
                    .to_string(),
            });
        }
    }

    let available_unrelated_scopes: Vec<String> = canonicalize_scope_set(unrelated_local_scopes)
        .into_iter()
        .filter(|s| !blocked_scopes.contains(s))
        .collect();
    let blocked_vec: Vec<String> = blocked_scopes.into_iter().collect();

    let canonical_payload = serde_json::json!({
        "schema": CONFLICT_ADJUDICATION_SCHEMA,
        "scope_results": &scope_results,
        "blocked_scopes": &blocked_vec,
        "available_unrelated_scopes": &available_unrelated_scopes,
        "rejected_statements": &rejected,
    });
    let mut h = Sha256::new();
    h.update(b"decapod.conflict-adjudication.v1:");
    if let Ok(bytes) = serde_json::to_vec(&canonical_payload) {
        h.update(&bytes);
    }
    let order_independent_digest = format!("sha256:{:x}", h.finalize());

    ConflictAdjudicationVerdict {
        schema: CONFLICT_ADJUDICATION_SCHEMA.to_string(),
        order_independent_digest,
        scope_results,
        blocked_scopes: blocked_vec,
        unrelated_local_work_available: unrelated_local_scopes.is_empty()
            || !available_unrelated_scopes.is_empty(),
        available_unrelated_scopes,
        rejected_statements: rejected,
        residual_trust_assumptions: default_archival_residual_trust_assumptions(),
    }
}

/// Evaluate a freshness-dependent operation while keeping historical offline replay portability
/// strictly separate from current active enforceability (#2145).
///
/// Guarantees that offline expiry or an out-of-order reconnect delivering an older observation
/// before the current one NEVER renews active authority while keeping historical replay working.
pub fn adjudicate_freshness_operation(
    historical_seal: &ArchivalCustodySeal,
    historical_policy: &OfflineTrustPolicy,
    evaluated_at_unix: u64,
    freshness_window_secs: u64,
    previous_highest_observed_unix: Option<u64>,
    incoming_observation: Option<&FreshnessObservation>,
    offline: bool,
) -> FreshnessAdjudicationVerdict {
    let historical_verdict = verify_archival_seal_offline(historical_seal, historical_policy);
    let historical_portability = if historical_verdict.valid {
        HistoricalPortabilityStatus::ReproducibleOffline
    } else {
        HistoricalPortabilityStatus::HistoricalVerificationFailed
    };

    if offline || incoming_observation.is_none() {
        return FreshnessAdjudicationVerdict {
            schema: FRESHNESS_ADJUDICATION_SCHEMA.to_string(),
            historical_portability,
            current_enforceability: CurrentEnforceabilityStatus::ExpiredOffline,
            active_authority_renewed: false,
            evaluated_at_unix,
            highest_seen_observation_unix: previous_highest_observed_unix,
            incoming_observation_unix: None,
            missing_capabilities: vec![
                "live_authoritative_freshness_observation_unavailable_offline".to_string(),
            ],
            reason: "Offline or missing live freshness observation: active authority has expired offline while historical offline replay remains reproducible."
                .to_string(),
            corrective_next_action:
                "Reconnect to obtain a fresh, monotonic authoritative observation newer than the last seen watermark before executing active mutations; historical replay remains available offline."
                    .to_string(),
            residual_trust_assumptions: default_archival_residual_trust_assumptions(),
        };
    }

    let obs = incoming_observation.expect("checked Some above");
    let trusted_issuer = historical_policy.trusted_ed25519_keys.is_empty()
        || historical_verdict
            .admitted_keys
            .iter()
            .any(|k| k == &obs.authority_key_id);

    if !obs.authority_signature_verified || !trusted_issuer {
        return FreshnessAdjudicationVerdict {
            schema: FRESHNESS_ADJUDICATION_SCHEMA.to_string(),
            historical_portability,
            current_enforceability: CurrentEnforceabilityStatus::MissingCapabilityOrAuthority,
            active_authority_renewed: false,
            evaluated_at_unix,
            highest_seen_observation_unix: previous_highest_observed_unix,
            incoming_observation_unix: Some(obs.observed_at_unix),
            missing_capabilities: vec![format!(
                "untrusted_or_unverified_freshness_authority:{}",
                obs.authority_key_id
            )],
            reason: "Incoming freshness observation lacks a verified signature from an admitted authority; active authority not renewed."
                .to_string(),
            corrective_next_action:
                "Fetch a validly signed freshness observation from an admitted authority key."
                    .to_string(),
            residual_trust_assumptions: default_archival_residual_trust_assumptions(),
        };
    }

    let regressed_watermark =
        previous_highest_observed_unix.is_some_and(|prev| obs.observed_at_unix < prev);
    let expired_window = evaluated_at_unix > obs.valid_until_unix
        || evaluated_at_unix.saturating_sub(obs.observed_at_unix) > freshness_window_secs;

    if regressed_watermark || expired_window {
        return FreshnessAdjudicationVerdict {
            schema: FRESHNESS_ADJUDICATION_SCHEMA.to_string(),
            historical_portability,
            current_enforceability: CurrentEnforceabilityStatus::StaleOrOutOfOrderReconnect,
            active_authority_renewed: false,
            evaluated_at_unix,
            highest_seen_observation_unix: previous_highest_observed_unix,
            incoming_observation_unix: Some(obs.observed_at_unix),
            missing_capabilities: vec![
                "current_non_regressed_freshness_observation_required".to_string(),
            ],
            reason: format!(
                "Out-of-order or stale reconnect observation (observed_at={}, valid_until={}, prev_watermark={:?}, now={}) cannot renew active authority; historical replay remains intact.",
                obs.observed_at_unix, obs.valid_until_unix, previous_highest_observed_unix, evaluated_at_unix
            ),
            corrective_next_action:
                "Discard the older reconnected observation for active authority, wait for or fetch the current observation with observed_at >= previous watermark and within freshness window, then recheck."
                    .to_string(),
            residual_trust_assumptions: default_archival_residual_trust_assumptions(),
        };
    }

    let next_watermark = previous_highest_observed_unix
        .map(|prev| prev.max(obs.observed_at_unix))
        .unwrap_or(obs.observed_at_unix);
    FreshnessAdjudicationVerdict {
        schema: FRESHNESS_ADJUDICATION_SCHEMA.to_string(),
        historical_portability,
        current_enforceability: CurrentEnforceabilityStatus::Admissible,
        active_authority_renewed: true,
        evaluated_at_unix,
        highest_seen_observation_unix: Some(next_watermark),
        incoming_observation_unix: Some(obs.observed_at_unix),
        missing_capabilities: Vec::new(),
        reason: "Fresh, monotonic, admitted observation verified within window; both historical portability and current enforceability hold."
            .to_string(),
        corrective_next_action: String::new(),
        residual_trust_assumptions: default_archival_residual_trust_assumptions(),
    }
}

/// Deterministically verify a `FederatedAttestationEnvelope` completely offline.
pub fn verify_federated_attestation_offline(
    envelope: &FederatedAttestationEnvelope,
    policy: &OfflineTrustPolicy,
) -> ArchivalVerificationVerdict {
    let mut violations = Vec::new();
    let mut pq_ok = true;
    let mut merkle_ok = false;

    let mut seal_integrity_ok = true;
    let mut issuer_eligibility_ok = true;
    let mut scoped_delegation_ok = true;
    let mut policy_adjudication_ok = true;

    if envelope.schema != FEDERATED_ATTESTATION_SCHEMA {
        seal_integrity_ok = false;
        violations.push(format!(
            "ATTESTATION_SCHEMA_INVALID: expected '{}', got '{}'",
            FEDERATED_ATTESTATION_SCHEMA, envelope.schema
        ));
    }
    if let Err(err) = validate_dual_anchor(&envelope.subject) {
        seal_integrity_ok = false;
        violations.push(err.to_string());
    }
    if let Err(err) = validate_no_private_leakage(&envelope.disclosed_claims) {
        policy_adjudication_ok = false;
        violations.push(err.to_string());
    }

    if let Some(ref exp_repo) = policy.expected_repo_id
        && envelope.subject.repo_id != *exp_repo
    {
        policy_adjudication_ok = false;
        violations.push(format!(
            "ATTESTATION_REPO_MISMATCH: expected '{exp_repo}', got '{}'",
            envelope.subject.repo_id
        ));
    }
    if let Some(ref exp_commit) = policy.expected_commit_sha {
        let matches_sha1 = envelope.subject.sha1_commit.as_deref() == Some(exp_commit.as_str());
        let matches_sha256 = envelope.subject.sha256_commit.as_deref() == Some(exp_commit.as_str());
        if !matches_sha1 && !matches_sha256 {
            policy_adjudication_ok = false;
            violations.push(format!(
                "ATTESTATION_COMMIT_MISMATCH: expected commit '{exp_commit}' not matched by dual anchor"
            ));
        }
    }

    match compute_claims_merkle_root(&envelope.disclosed_claims, &envelope.redacted_claim_digests) {
        Ok(expected_root) => {
            if envelope.merkle_claims_root == expected_root {
                merkle_ok = true;
            } else {
                seal_integrity_ok = false;
                violations.push(format!(
                    "ATTESTATION_MERKLE_ROOT_MISMATCH: expected '{expected_root}', got '{}'",
                    envelope.merkle_claims_root
                ));
            }
        }
        Err(err) => {
            seal_integrity_ok = false;
            violations.push(err.to_string());
        }
    }

    match compute_attestation_payload_sha256(
        &envelope.attestation_id,
        &envelope.issuer_org_id,
        &envelope.subject,
        envelope.issued_at_unix,
        &envelope.merkle_claims_root,
        &envelope.disclosed_claims,
        &envelope.redacted_claim_digests,
    ) {
        Ok(expected_payload) => {
            if envelope.payload_sha256 != expected_payload {
                seal_integrity_ok = false;
                violations.push(format!(
                    "ATTESTATION_PAYLOAD_TAMPERED: expected '{expected_payload}', got '{}'",
                    envelope.payload_sha256
                ));
            }
        }
        Err(err) => {
            seal_integrity_ok = false;
            violations.push(err.to_string());
        }
    }

    // Separate Layer (i) Ed25519 signature math from Layer (ii) issuer eligibility.
    let math_ok = match verify_ed25519_math(
        &envelope.classical_signature,
        FEDERATED_ATTESTATION_SCHEMA,
        &envelope.payload_sha256,
    ) {
        Ok(()) => true,
        Err(code) => {
            seal_integrity_ok = false;
            violations.push(code);
            false
        }
    };
    let trust_ok =
        match check_ed25519_trust(&envelope.classical_signature, &policy.trusted_ed25519_keys) {
            Ok(()) => true,
            Err(code) => {
                issuer_eligibility_ok = false;
                violations.push(code);
                false
            }
        };
    let ed25519_ok = math_ok && trust_ok;

    // Layer (ii) source name check when authorized_source_names is pinned.
    if !policy.authorized_source_names.is_empty() {
        match policy
            .authorized_source_names
            .get(&envelope.classical_signature.key_id)
        {
            Some(expected_source) if expected_source == &envelope.issuer_org_id => {}
            _ => {
                issuer_eligibility_ok = false;
                violations.push(format!(
                    "ARCHIVAL_UNAUTHORIZED_SOURCE_NAME: issuer_org_id '{}' is not authorized for key '{}'",
                    envelope.issuer_org_id, envelope.classical_signature.key_id
                ));
            }
        }
    }

    // Layer (iii) scoped delegation check for genesis signer when required_scope + key_scopes set.
    if let (Some(req_scope), Some(allowed)) = (
        policy.required_scope.as_deref(),
        policy.key_scopes.get(&envelope.classical_signature.key_id),
    ) {
        let allowed_set: BTreeSet<String> = canonicalize_scope_set(allowed).into_iter().collect();
        if !allowed_set.contains(req_scope.trim()) {
            scoped_delegation_ok = false;
            violations.push(format!(
                "ARCHIVAL_SIGNER_OUTSIDE_SCOPE: genesis signer '{}' lacks required scope '{}'",
                envelope.classical_signature.key_id, req_scope
            ));
        }
    }

    if envelope.pq_signature_descriptors.is_empty() {
        pq_ok = false;
        seal_integrity_ok = false;
        violations.push(
            "ATTESTATION_PQ_DESCRIPTORS_MISSING: hybrid attestation requires at least one NIST FIPS 204/205 descriptor".to_string(),
        );
    } else {
        for desc in &envelope.pq_signature_descriptors {
            if let Err(code) = verify_pq_descriptor(desc, &envelope.payload_sha256) {
                pq_ok = false;
                seal_integrity_ok = false;
                violations.push(code);
            }
        }
        if policy.require_fips205_archival_backup
            && !envelope
                .pq_signature_descriptors
                .iter()
                .any(|d| d.fips_standard == "FIPS-205")
        {
            pq_ok = false;
            policy_adjudication_ok = false;
            violations.push(
                "ATTESTATION_FIPS205_BACKUP_MISSING: policy requires a FIPS-205 SLH-DSA archival descriptor".to_string(),
            );
        }
    }

    let admitted_keys: Vec<String> = policy.trusted_ed25519_keys.keys().cloned().collect();
    ArchivalVerificationVerdict {
        schema: ARCHIVAL_VERIFY_VERDICT_SCHEMA.to_string(),
        target_schema: envelope.schema.clone(),
        valid: violations.is_empty(),
        offline_verified: true,
        classical_ed25519_verified: ed25519_ok,
        pq_descriptors_verified: pq_ok,
        merkle_selective_disclosure_verified: merkle_ok,
        renewal_chain_length: 0,
        genesis_payload_preserved: true,
        head_seal_digest: envelope.payload_sha256.clone(),
        violations,
        layers: ArchivalVerificationLayers {
            seal_integrity: if seal_integrity_ok {
                VerificationLayerState::Passed
            } else {
                VerificationLayerState::Failed
            },
            issuer_eligibility: if issuer_eligibility_ok {
                VerificationLayerState::Passed
            } else {
                VerificationLayerState::Failed
            },
            scoped_delegation: if scoped_delegation_ok {
                VerificationLayerState::Passed
            } else {
                VerificationLayerState::Failed
            },
            policy_adjudication: if policy_adjudication_ok {
                VerificationLayerState::Passed
            } else {
                VerificationLayerState::Failed
            },
            observed_enforcement: policy
                .observed_enforcement_status
                .unwrap_or(ObservedEnforcementLayerState::NotProvidedByArchiveSeal),
        },
        admitted_keys,
        preserved_governance_records: Vec::new(),
        residual_trust_assumptions: default_archival_residual_trust_assumptions(),
    }
}

/// Deterministically verify a 30-year `ArchivalCustodySeal` and its complete renewal chain offline,
/// supporting root-only `R0` bootstrap via explicit authorized succession certificates under
/// previously accepted amendment rules and explicit 5-layer separation (#2145).
pub fn verify_archival_seal_offline(
    seal: &ArchivalCustodySeal,
    policy: &OfflineTrustPolicy,
) -> ArchivalVerificationVerdict {
    let mut base = verify_federated_attestation_offline(&seal.attestation, policy);
    base.target_schema = seal.schema.clone();
    base.renewal_chain_length = seal.renewal_chain.len();
    base.head_seal_digest = seal.current_head_seal_digest.clone();

    if seal.schema != ARCHIVAL_SEAL_SCHEMA {
        base.layers.seal_integrity = VerificationLayerState::Failed;
        base.violations.push(format!(
            "ARCHIVAL_SCHEMA_INVALID: expected '{}', got '{}'",
            ARCHIVAL_SEAL_SCHEMA, seal.schema
        ));
    }
    if seal.retention_horizon_years < MIN_RETENTION_HORIZON_YEARS {
        base.layers.policy_adjudication = VerificationLayerState::Failed;
        base.violations.push(format!(
            "ARCHIVAL_RETENTION_TOO_SHORT: {} < {}",
            seal.retention_horizon_years, MIN_RETENTION_HORIZON_YEARS
        ));
    }
    let min_expiry = seal
        .created_at_unix
        .saturating_add((seal.retention_horizon_years as u64).saturating_mul(SECONDS_PER_YEAR));
    if seal.target_expiry_unix < min_expiry {
        base.layers.policy_adjudication = VerificationLayerState::Failed;
        base.violations.push(format!(
            "ARCHIVAL_EXPIRY_MISMATCH: target_expiry_unix {} < required {}",
            seal.target_expiry_unix, min_expiry
        ));
    }
    if seal.genesis_payload_sha256 != seal.attestation.payload_sha256 {
        base.genesis_payload_preserved = false;
        base.layers.seal_integrity = VerificationLayerState::Failed;
        base.layers.policy_adjudication = VerificationLayerState::Failed;
        base.violations.push(format!(
            "ARCHIVAL_GENESIS_PAYLOAD_MUTATED: genesis_payload_sha256 '{}' != attestation payload '{}'",
            seal.genesis_payload_sha256, seal.attestation.payload_sha256
        ));
    }

    match compute_genesis_seal_digest(
        &seal.seal_id,
        seal.retention_horizon_years,
        seal.created_at_unix,
        seal.target_expiry_unix,
        &seal.genesis_payload_sha256,
        &seal.attestation,
    ) {
        Ok(expected_genesis) => {
            if seal.genesis_seal_digest != expected_genesis {
                base.layers.seal_integrity = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "ARCHIVAL_GENESIS_SEAL_TAMPERED: expected '{expected_genesis}', got '{}'",
                    seal.genesis_seal_digest
                ));
            }
        }
        Err(err) => {
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.violations.push(err.to_string());
        }
    }

    // Active trust state bootstrapped ONLY from `policy.trusted_ed25519_keys` (e.g. R0 only).
    let mut active_trusted_keys = policy.trusted_ed25519_keys.clone();
    let mut active_key_scopes: BTreeMap<String, BTreeSet<String>> = policy
        .key_scopes
        .iter()
        .map(|(k, v)| (k.clone(), canonicalize_scope_set(v).into_iter().collect()))
        .collect();
    let mut active_can_delegate: BTreeSet<String> =
        policy.trusted_ed25519_keys.keys().cloned().collect();
    let accepted_amendment_rules: BTreeSet<String> = policy
        .accepted_amendment_rules
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    // Walk every append-only renewal link in strict chronological and hash-chained order.
    let mut expected_prev_digest = seal.genesis_seal_digest.clone();
    let mut prev_ts = seal.created_at_unix;
    for (idx, link) in seal.renewal_chain.iter().enumerate() {
        let expected_seq = (idx as u64) + 1;
        if link.sequence != expected_seq {
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.violations.push(format!(
                "ARCHIVAL_CHAIN_SEQUENCE_GAP: expected sequence {expected_seq}, got {}",
                link.sequence
            ));
        }
        if link.previous_seal_digest != expected_prev_digest {
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.violations.push(format!(
                "ARCHIVAL_CHAIN_LINK_BROKEN: link {} previous_seal_digest '{}' != expected '{expected_prev_digest}'",
                link.sequence, link.previous_seal_digest
            ));
        }
        if link.renewed_at_unix < prev_ts {
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.layers.policy_adjudication = VerificationLayerState::Failed;
            base.violations.push(format!(
                "ARCHIVAL_RENEWAL_NON_MONOTONIC: link {} timestamp {} < previous {prev_ts}",
                link.sequence, link.renewed_at_unix
            ));
        }
        if link.preserved_genesis_payload_sha256 != seal.genesis_payload_sha256 {
            base.genesis_payload_preserved = false;
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.layers.policy_adjudication = VerificationLayerState::Failed;
            base.violations.push(format!(
                "ARCHIVAL_GENESIS_PAYLOAD_MUTATED: link {} rewrote genesis payload digest (R1 cannot rewrite R0 history)",
                link.sequence
            ));
        }

        // Process optional R0-rooted succession certificate BEFORE checking the link signature.
        if let Some(ref cert) = link.succession_certificate {
            let mut cert_ok = true;
            if cert.schema != ARCHIVAL_SUCCESSION_SCHEMA {
                cert_ok = false;
                base.layers.seal_integrity = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SUCCESSION_SCHEMA_INVALID: got '{}'",
                    link.sequence, cert.schema
                ));
            }
            // Reject proposed amendment authorizing itself or self-signed succession.
            if cert.proposed_amendment_rule_override.is_some()
                || cert.authorizing_signature.key_id == cert.successor_key_id
                || cert.predecessor_key_id == cert.successor_key_id
            {
                cert_ok = false;
                base.layers.issuer_eligibility = VerificationLayerState::Failed;
                base.layers.policy_adjudication = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SELF_AUTHORIZING_AMENDMENT: succession certificate '{}' cannot authorize itself under a proposed or self-signed rule",
                    link.sequence, cert.certificate_id
                ));
            }
            // Require previously accepted amendment rule for succession.
            if cert.accepted_amendment_rule_id.trim().is_empty()
                || (!accepted_amendment_rules.is_empty()
                    && !accepted_amendment_rules.contains(cert.accepted_amendment_rule_id.trim()))
            {
                cert_ok = false;
                base.layers.issuer_eligibility = VerificationLayerState::Failed;
                base.layers.policy_adjudication = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SUCCESSION_RULE_UNAUTHORIZED: amendment rule '{}' is not in previously accepted rules",
                    link.sequence, cert.accepted_amendment_rule_id
                ));
            }
            // Predecessor must already be admitted and permitted to delegate succession.
            if cert.authorizing_signature.key_id != cert.predecessor_key_id
                || (!active_trusted_keys.is_empty()
                    && (!active_trusted_keys.contains_key(&cert.predecessor_key_id)
                        || !active_can_delegate.contains(&cert.predecessor_key_id)))
            {
                cert_ok = false;
                base.layers.issuer_eligibility = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SUCCESSION_PREDECESSOR_UNAUTHORIZED: predecessor '{}' is not eligible to authorize succession",
                    link.sequence, cert.predecessor_key_id
                ));
            }
            // Reject backdated succession attempting to rewrite earlier history.
            if cert.effective_at_unix < seal.created_at_unix
                || cert.effective_at_unix > link.renewed_at_unix
            {
                cert_ok = false;
                base.layers.policy_adjudication = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_HISTORY_REWRITE_REJECTED: succession effective_at_unix {} outside [genesis={}, link={}]",
                    link.sequence, cert.effective_at_unix, seal.created_at_unix, link.renewed_at_unix
                ));
            }
            // Validate successor public key format.
            if hex_decode(&cert.successor_public_key_hex)
                .filter(|b| b.len() == 32)
                .is_none()
            {
                cert_ok = false;
                base.layers.seal_integrity = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SUCCESSION_KEY_MALFORMED: invalid successor Ed25519 public key",
                    link.sequence
                ));
            }
            // Verify predecessor Ed25519 signature over canonical succession payload.
            match compute_succession_certificate_digest(cert) {
                Ok(cert_digest) => {
                    if let Err(code) = verify_ed25519_math(
                        &cert.authorizing_signature,
                        ARCHIVAL_SUCCESSION_SCHEMA,
                        &cert_digest,
                    ) {
                        cert_ok = false;
                        base.layers.seal_integrity = VerificationLayerState::Failed;
                        base.violations
                            .push(format!("link {}: {code}", link.sequence));
                    }
                    if let Err(code) =
                        check_ed25519_trust(&cert.authorizing_signature, &active_trusted_keys)
                    {
                        cert_ok = false;
                        base.layers.issuer_eligibility = VerificationLayerState::Failed;
                        base.violations
                            .push(format!("link {}: {code}", link.sequence));
                    }
                }
                Err(err) => {
                    cert_ok = false;
                    base.layers.seal_integrity = VerificationLayerState::Failed;
                    base.violations
                        .push(format!("link {}: {err}", link.sequence));
                }
            }
            // Anti-broadening check: a delegate can NEVER broaden its own grant.
            let granted_scopes: BTreeSet<String> = canonicalize_scope_set(&cert.allowed_scopes)
                .into_iter()
                .collect();
            if let Some(pred_scopes) = active_key_scopes.get(&cert.predecessor_key_id) {
                let broadened = granted_scopes.is_empty()
                    || granted_scopes.iter().any(|s| !pred_scopes.contains(s));
                if broadened {
                    cert_ok = false;
                    base.layers.scoped_delegation = VerificationLayerState::Failed;
                    base.violations.push(format!(
                        "link {}: ARCHIVAL_DELEGATION_SCOPE_BROADENING: delegate '{}' attempted to broaden grant beyond predecessor '{}' scopes",
                        link.sequence, cert.successor_key_id, cert.predecessor_key_id
                    ));
                }
            }
            if cert_ok {
                active_trusted_keys.insert(
                    cert.successor_key_id.clone(),
                    cert.successor_public_key_hex.clone(),
                );
                if !granted_scopes.is_empty() {
                    active_key_scopes.insert(cert.successor_key_id.clone(), granted_scopes);
                } else if let Some(pred_scopes) = active_key_scopes.get(&cert.predecessor_key_id) {
                    active_key_scopes.insert(cert.successor_key_id.clone(), pred_scopes.clone());
                }
                if cert.can_delegate_succession {
                    active_can_delegate.insert(cert.successor_key_id.clone());
                }
            }
        }

        let signing_target = format!(
            "{}:{}:{}:{}",
            link.sequence,
            link.previous_seal_digest,
            link.preserved_genesis_payload_sha256,
            link.renewed_at_unix
        );
        if let Err(code) = verify_ed25519_math(
            &link.new_classical_signature,
            "decapod.archival-renewal.v1",
            &signing_target,
        ) {
            base.classical_ed25519_verified = false;
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.violations
                .push(format!("link {}: {code}", link.sequence));
        }
        if let Err(code) = check_ed25519_trust(&link.new_classical_signature, &active_trusted_keys)
        {
            base.classical_ed25519_verified = false;
            base.layers.issuer_eligibility = VerificationLayerState::Failed;
            base.violations
                .push(format!("link {}: {code}", link.sequence));
        }

        // Layer (iii) scoped delegation enforcement on authentic link signer.
        if let Some(allowed) = active_key_scopes.get(&link.new_classical_signature.key_id) {
            for claimed in &link.claimed_scopes {
                if !allowed.contains(claimed.trim()) {
                    base.layers.scoped_delegation = VerificationLayerState::Failed;
                    base.violations.push(format!(
                        "link {}: ARCHIVAL_SIGNER_OUTSIDE_SCOPE: authentic signer '{}' exercised scope '{}' outside granted delegation",
                        link.sequence, link.new_classical_signature.key_id, claimed
                    ));
                }
            }
            if let Some(ref req_scope) = policy.required_scope
                && !allowed.contains(req_scope.trim())
            {
                base.layers.scoped_delegation = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SIGNER_OUTSIDE_SCOPE: authentic signer '{}' lacks required scope '{}'",
                    link.sequence, link.new_classical_signature.key_id, req_scope
                ));
            }
        }

        // Verify and preserve dissent, challenge, and forward-only authorized correction records.
        for rec in &link.governance_records {
            if rec.attempts_history_rewrite || rec.effective_at_unix < seal.created_at_unix {
                base.genesis_payload_preserved = false;
                base.layers.policy_adjudication = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_HISTORY_REWRITE_REJECTED: governance record '{}' attempted to rewrite history prior to R0 genesis",
                    link.sequence, rec.record_id
                ));
                continue;
            }
            if rec.signature.key_id != rec.issuer_key_id {
                base.layers.issuer_eligibility = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_GOVERNANCE_ISSUER_MISMATCH: record '{}' signature key_id '{}' != issuer_key_id '{}'",
                    link.sequence, rec.record_id, rec.signature.key_id, rec.issuer_key_id
                ));
                continue;
            }
            let rec_digest = match compute_governance_record_digest(rec) {
                Ok(d) => d,
                Err(err) => {
                    base.layers.seal_integrity = VerificationLayerState::Failed;
                    base.violations
                        .push(format!("link {}: {err}", link.sequence));
                    continue;
                }
            };
            let mut rec_valid = true;
            if let Err(code) = verify_ed25519_math(
                &rec.signature,
                ARCHIVAL_GOVERNANCE_RECORD_SCHEMA,
                &rec_digest,
            ) {
                rec_valid = false;
                base.layers.seal_integrity = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {} record {}: {code}",
                    link.sequence, rec.record_id
                ));
            }
            if let Err(code) = check_ed25519_trust(&rec.signature, &active_trusted_keys) {
                rec_valid = false;
                base.layers.issuer_eligibility = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {} record {}: {code}",
                    link.sequence, rec.record_id
                ));
            }
            if rec.kind == GovernanceRecordKind::AuthorizedCorrection
                && let Some(allowed) = active_key_scopes.get(&rec.issuer_key_id)
                && !allowed.contains(rec.scope.trim())
            {
                rec_valid = false;
                base.layers.scoped_delegation = VerificationLayerState::Failed;
                base.violations.push(format!(
                    "link {}: ARCHIVAL_SIGNER_OUTSIDE_SCOPE: authorized correction '{}' by '{}' outside granted scope '{}'",
                    link.sequence, rec.record_id, rec.issuer_key_id, rec.scope
                ));
            }
            if rec_valid {
                base.preserved_governance_records.push(rec.clone());
            }
        }

        if link.new_pq_descriptors.is_empty() {
            base.pq_descriptors_verified = false;
            base.layers.seal_integrity = VerificationLayerState::Failed;
            base.violations.push(format!(
                "ARCHIVAL_LINK_PQ_MISSING: link {} lacks NIST FIPS 204/205 descriptors",
                link.sequence
            ));
        } else {
            for desc in &link.new_pq_descriptors {
                if let Err(code) = verify_pq_descriptor(desc, &signing_target) {
                    base.pq_descriptors_verified = false;
                    base.layers.seal_integrity = VerificationLayerState::Failed;
                    base.violations
                        .push(format!("link {}: {code}", link.sequence));
                }
            }
        }
        match compute_renewal_link_digest(link) {
            Ok(expected_link_digest) => {
                if link.link_seal_digest != expected_link_digest {
                    base.layers.seal_integrity = VerificationLayerState::Failed;
                    base.violations.push(format!(
                        "ARCHIVAL_LINK_DIGEST_TAMPERED: link {} expected '{expected_link_digest}', got '{}'",
                        link.sequence, link.link_seal_digest
                    ));
                }
            }
            Err(err) => {
                base.layers.seal_integrity = VerificationLayerState::Failed;
                base.violations.push(err.to_string());
            }
        }

        expected_prev_digest = link.link_seal_digest.clone();
        prev_ts = link.renewed_at_unix;
    }

    if seal.current_head_seal_digest != expected_prev_digest {
        base.layers.seal_integrity = VerificationLayerState::Failed;
        base.violations.push(format!(
            "ARCHIVAL_HEAD_DIGEST_MISMATCH: expected '{expected_prev_digest}', got '{}'",
            seal.current_head_seal_digest
        ));
    }

    base.admitted_keys = active_trusted_keys.keys().cloned().collect();
    base.valid = base.violations.is_empty();
    base
}

fn compute_genesis_seal_digest(
    seal_id: &str,
    retention_horizon_years: u32,
    created_at_unix: u64,
    target_expiry_unix: u64,
    genesis_payload_sha256: &str,
    attestation: &FederatedAttestationEnvelope,
) -> Result<String, DecapodError> {
    let body = serde_json::json!({
        "schema": ARCHIVAL_SEAL_SCHEMA,
        "seal_id": seal_id,
        "retention_horizon_years": retention_horizon_years,
        "created_at_unix": created_at_unix,
        "target_expiry_unix": target_expiry_unix,
        "genesis_payload_sha256": genesis_payload_sha256,
        "classical_signature": attestation.classical_signature,
        "pq_signature_descriptors": attestation.pq_signature_descriptors,
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| {
        DecapodError::ValidationError(format!("ARCHIVAL_GENESIS_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.archival-seal.genesis.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

fn compute_renewal_link_digest(link: &ArchivalRenewalLink) -> Result<String, DecapodError> {
    let mut normalized = link.clone();
    normalized.link_seal_digest.clear();
    let bytes = serde_json::to_vec(&normalized).map_err(|e| {
        DecapodError::ValidationError(format!("ARCHIVAL_LINK_SERIALIZE_ERROR: {e}"))
    })?;
    let mut h = Sha256::new();
    h.update(b"decapod.archival-renewal.link.v1:");
    h.update(&bytes);
    Ok(format!("sha256:{:x}", h.finalize()))
}

fn check_ed25519_trust(
    block: &ClassicalSignatureBlock,
    trusted_keys: &BTreeMap<String, String>,
) -> Result<(), String> {
    if !trusted_keys.is_empty() {
        match trusted_keys.get(&block.key_id) {
            Some(expected_pk) if expected_pk == &block.public_key_hex => {}
            _ => {
                return Err(format!(
                    "ATTESTATION_UNTRUSTED_ISSUER_KEY: key_id '{}' not pinned in trusted_ed25519_keys",
                    block.key_id
                ));
            }
        }
    }
    Ok(())
}

fn verify_ed25519_math(
    block: &ClassicalSignatureBlock,
    domain: &str,
    message: &str,
) -> Result<(), String> {
    let pk_bytes = hex_decode(&block.public_key_hex)
        .filter(|b| b.len() == 32)
        .ok_or_else(|| {
            "ATTESTATION_CLASSICAL_SIGNATURE_INVALID: malformed Ed25519 public key".to_string()
        })?;
    let sig_bytes = hex_decode(&block.signature_hex)
        .filter(|b| b.len() == 64)
        .ok_or_else(|| {
            "ATTESTATION_CLASSICAL_SIGNATURE_INVALID: malformed Ed25519 signature".to_string()
        })?;
    let signing_input = format!("{domain}:{message}");
    let verifier = UnparsedPublicKey::new(&ED25519, &pk_bytes);
    verifier
        .verify(signing_input.as_bytes(), &sig_bytes)
        .map_err(|_| {
            "ATTESTATION_CLASSICAL_SIGNATURE_INVALID: Ed25519 signature verification failed"
                .to_string()
        })
}

fn verify_ed25519_block(
    block: &ClassicalSignatureBlock,
    domain: &str,
    message: &str,
    trusted_keys: &BTreeMap<String, String>,
) -> Result<(), String> {
    check_ed25519_trust(block, trusted_keys)?;
    verify_ed25519_math(block, domain, message)
}

fn verify_pq_descriptor(desc: &PqSignatureDescriptor, target_digest: &str) -> Result<(), String> {
    if desc.fips_standard != desc.algorithm.fips_standard() {
        return Err(format!(
            "ATTESTATION_PQ_FIPS_MISMATCH: algorithm '{}' requires '{}', got '{}'",
            desc.algorithm.as_str(),
            desc.algorithm.fips_standard(),
            desc.fips_standard
        ));
    }
    if desc.key_id.trim().is_empty() || !is_valid_sha256_prefixed(&desc.public_key_sha256) {
        return Err(
            "ATTESTATION_PQ_KEY_INVALID: PQ descriptor requires non-empty key_id and valid sha256 public_key_sha256".to_string(),
        );
    }
    let expected = compute_pq_signature_binding(
        desc.algorithm,
        &desc.key_id,
        &desc.public_key_sha256,
        target_digest,
    );
    if desc.signature_binding_sha256 != expected {
        return Err(format!(
            "ATTESTATION_PQ_BINDING_MISMATCH: expected '{expected}', got '{}'",
            desc.signature_binding_sha256
        ));
    }
    Ok(())
}

fn validate_dual_anchor(anchor: &DualGitCommitAnchor) -> Result<(), DecapodError> {
    if anchor.repo_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_ANCHOR: repo_id must be non-empty".into(),
        ));
    }
    if anchor.sha1_commit.is_none() && anchor.sha256_commit.is_none() {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_ANCHOR: at least one of sha1_commit or sha256_commit is required"
                .into(),
        ));
    }
    if let Some(ref s1) = anchor.sha1_commit
        && (s1.len() != 40 || !s1.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_ANCHOR: sha1_commit must be 40 lowercase hex chars".into(),
        ));
    }
    if let Some(ref s256) = anchor.sha256_commit
        && (s256.len() != 64 || !s256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_ANCHOR: sha256_commit must be 64 lowercase hex chars".into(),
        ));
    }
    if !is_valid_sha256_prefixed(&anchor.tree_sha256) {
        return Err(DecapodError::ValidationError(
            "ATTESTATION_INVALID_ANCHOR: tree_sha256 must be sha256:<64-hex>".into(),
        ));
    }
    Ok(())
}

fn validate_no_private_leakage(
    disclosed: &BTreeMap<String, serde_json::Value>,
) -> Result<(), DecapodError> {
    for key in disclosed.keys() {
        let lc = key.to_ascii_lowercase();
        if FORBIDDEN_PRIVATE_CLAIM_KEYS
            .iter()
            .any(|banned| lc == *banned)
        {
            return Err(DecapodError::ValidationError(format!(
                "ATTESTATION_PRIVATE_CLAIM_LEAK_REFUSED: claim '{key}' must be selectively redacted, not disclosed"
            )));
        }
    }
    Ok(())
}

fn is_valid_sha256_prefixed(raw: &str) -> bool {
    raw.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = from_hex_nibble(pair[0])?;
        let lo = from_hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn from_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_publish_input() -> PublishAttestationInput {
        let mut disclosed = BTreeMap::new();
        disclosed.insert("cbom_pq_ready".to_string(), serde_json::json!(true));
        disclosed.insert(
            "sbom_sha256".to_string(),
            serde_json::json!(format!("sha256:{}", "3".repeat(64))),
        );
        let mut redacted = BTreeMap::new();
        redacted.insert(
            "internal_trajectory_digest".to_string(),
            format!("sha256:{}", "4".repeat(64)),
        );
        PublishAttestationInput {
            attestation_id: "att-2026-001".to_string(),
            issuer_org_id: "org:decapodlabs".to_string(),
            subject: DualGitCommitAnchor {
                repo_id: "repo:decapodlabs/decapod".to_string(),
                sha1_commit: Some("a".repeat(40)),
                sha256_commit: Some("b".repeat(64)),
                tree_sha256: format!("sha256:{}", "5".repeat(64)),
            },
            issued_at_unix: 1_797_380_000,
            disclosed_claims: disclosed,
            redacted_claim_digests: redacted,
            hybrid_suite: HybridCustodySuite::default_archival_suite(),
            pq_key_id: "pq-mldsa65-2026".to_string(),
            pq_public_key_sha256: format!("sha256:{}", "6".repeat(64)),
            pq_backup_key_id: Some("pq-slhdsa-2026".to_string()),
            pq_backup_public_key_sha256: Some(format!("sha256:{}", "7".repeat(64))),
        }
    }

    #[test]
    fn thirty_year_archival_seal_and_algorithm_migration_renewal_verify_offline() {
        let key_2026 = CustodySigningKey::from_seed("ed25519-2026", &[11u8; 32]).unwrap();
        let key_2036 = CustodySigningKey::from_seed("ed25519-2036", &[22u8; 32]).unwrap();

        let envelope = publish_federated_attestation(&sample_publish_input(), &key_2026).unwrap();
        let mut seal = create_archival_custody_seal(
            "seal-2026-001",
            envelope,
            DEFAULT_RETENTION_HORIZON_YEARS,
            1_797_380_000,
        )
        .unwrap();

        // Append a 10-year algorithm migration renewal upgrading ML-DSA-65 -> ML-DSA-87 + SLH-DSA-SHAKE-256f
        // WITHOUT rewriting historical genesis_payload_sha256.
        let upgraded_suite = HybridCustodySuite {
            classical_alg: ClassicalSignatureAlg::Ed25519,
            pq_signature_alg: PostQuantumSignatureAlg::MlDsa87,
            pq_archival_backup_alg: Some(PostQuantumSignatureAlg::SlhDsaShake256f),
            pq_kem_alg: Some(PostQuantumKemAlg::MlKem1024),
            fips_references: vec![
                "FIPS-203".to_string(),
                "FIPS-204".to_string(),
                "FIPS-205".to_string(),
            ],
        };
        append_archival_renewal(
            &mut seal,
            1_797_380_000 + 10 * SECONDS_PER_YEAR,
            ArchivalRenewalReason::AlgorithmMigration,
            upgraded_suite,
            &key_2036,
            "pq-mldsa87-2036",
            format!("sha256:{}", "8".repeat(64)),
        )
        .unwrap();

        let mut trusted = BTreeMap::new();
        trusted.insert("ed25519-2026".to_string(), key_2026.public_key_hex());
        trusted.insert("ed25519-2036".to_string(), key_2036.public_key_hex());
        let policy = OfflineTrustPolicy {
            trusted_ed25519_keys: trusted,
            expected_repo_id: Some("repo:decapodlabs/decapod".to_string()),
            expected_commit_sha: Some("b".repeat(64)),
            require_fips205_archival_backup: true,
            ..OfflineTrustPolicy::default()
        };

        let verdict = verify_archival_seal_offline(&seal, &policy);
        assert!(verdict.valid, "violations: {:?}", verdict.violations);
        assert!(verdict.offline_verified);
        assert!(verdict.classical_ed25519_verified);
        assert!(verdict.pq_descriptors_verified);
        assert!(verdict.merkle_selective_disclosure_verified);
        assert!(verdict.genesis_payload_preserved);
        assert_eq!(verdict.renewal_chain_length, 1);
    }

    #[test]
    fn detects_payload_tamper_and_broken_renewal_chain() {
        let key_2026 = CustodySigningKey::from_seed("ed25519-2026", &[33u8; 32]).unwrap();
        let envelope = publish_federated_attestation(&sample_publish_input(), &key_2026).unwrap();
        let mut seal =
            create_archival_custody_seal("seal-tamper", envelope, 30, 1_797_380_000).unwrap();
        append_archival_renewal(
            &mut seal,
            1_797_380_000 + SECONDS_PER_YEAR,
            ArchivalRenewalReason::ScheduledRollover,
            HybridCustodySuite::default_archival_suite(),
            &key_2026,
            "pq-rollover-1",
            format!("sha256:{}", "9".repeat(64)),
        )
        .unwrap();

        // Tamper 1 claim inside the historical attestation.
        let mut tampered_payload = seal.clone();
        tampered_payload
            .attestation
            .disclosed_claims
            .insert("cbom_pq_ready".to_string(), serde_json::json!(false));
        let v1 = verify_archival_seal_offline(&tampered_payload, &OfflineTrustPolicy::default());
        assert!(!v1.valid);
        assert!(
            v1.violations
                .iter()
                .any(|v| v.contains("ATTESTATION_PAYLOAD_TAMPERED"))
        );

        // Tamper renewal link chain pointer.
        let mut tampered_chain = seal;
        tampered_chain.renewal_chain[0].previous_seal_digest = format!("sha256:{}", "0".repeat(64));
        let v2 = verify_archival_seal_offline(&tampered_chain, &OfflineTrustPolicy::default());
        assert!(!v2.valid);
        assert!(
            v2.violations
                .iter()
                .any(|v| v.contains("ARCHIVAL_CHAIN_LINK_BROKEN"))
        );
    }
}
