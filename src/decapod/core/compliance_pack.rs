//! Deterministic Merkle Compliance Pack Compiler & Offline Verifier
//! (`decapod.compliance_pack.v1`) for `DecapodLabs/decapod#2454`.
//!
//! Features:
//! - Open declarative control mappings (`soc2.v1`, `iso27001.v1`, `hipaa.v1`,
//!   `dora.v1`, `eu_ai_act.v1`).
//! - Honest 5-state control verdicts (`Satisfied | Partial | Unsatisfied |
//!   Unobserved | NotApplicable`) paired with detailed observation semantics
//!   (`satisfied_independently_observed | satisfied_asserted_only |
//!   degraded_stale | failed_gap | out_of_scope_human_process`) — NEVER
//!   fabricating `Satisfied` when independent evidence is missing or stale.
//! - Domain-separated RFC 6962-style binary Merkle tree supporting both
//!   SHA-256 and NIST FIPS 202 SHA3-256 (`HashAlgorithm`), generating canonical
//!   Merkle roots and per-leaf inclusion proofs.
//! - Complete offline verification (`verify_compliance_pack_offline`) detecting
//!   any tampered leaf, modified verdict, forged inclusion proof, plaintext
//!   secret leakage, or invalid hybrid cryptographic signature envelope.

use crate::core::crypto_agility::{
    CryptoAgilityDescriptor, DualGitCommitAnchor, HashAlgorithm, HybridCustodyEnvelope,
    HybridVerificationLevel, PqSignatureBackend, decode_hex, hash_bytes_hex,
};
use crate::core::secret_registry::detect_plaintext_secret_violation;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const COMPLIANCE_PACK_SCHEMA: &str = "decapod.compliance_pack.v1";

pub const SUPPORTED_FRAMEWORKS: &[&str] = &[
    "soc2.v1",
    "iso27001.v1",
    "hipaa.v1",
    "dora.v1",
    "eu_ai_act.v1",
];

/// Honest 5-state control verdict — missing evidence is ALWAYS `Unobserved`,
/// never fabricated as `Satisfied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComplianceControlVerdict {
    Satisfied,
    Partial,
    Unsatisfied,
    Unobserved,
    NotApplicable,
}

/// Fine-grained truthful epistemic basis aligned with `#2454`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComplianceDetailedState {
    SatisfiedIndependentlyObserved,
    SatisfiedAssertedOnly,
    DegradedStale,
    FailedGap,
    UnobservedMissingEvidence,
    OutOfScopeHumanProcess,
}

/// Static declarative control definition for an open compliance framework.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceControlMapping {
    pub framework_id: String,
    pub control_id: String,
    pub title: String,
    pub required_evidence_kinds: Vec<String>,
    pub human_process_only: bool,
}

/// Evidence record supplied from the causal evidence graph for compliance
/// evaluation (metadata & digests only — zero plaintext secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceEvidenceItem {
    pub evidence_id: String,
    pub evidence_kind: String,
    pub digest_hex: String,
    pub independently_observed: bool,
    pub passed: bool,
    pub stale: bool,
    pub summary: String,
}

impl ComplianceEvidenceItem {
    pub fn validate(&self) -> Result<(), String> {
        if self.evidence_id.trim().is_empty() || self.evidence_kind.trim().is_empty() {
            return Err("COMPLIANCE_EVIDENCE_MISSING_ID_OR_KIND".to_string());
        }
        if self.digest_hex.len() < 64
            || !self
                .digest_hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!(
                "COMPLIANCE_EVIDENCE_INVALID_DIGEST: `{}` must be lowercase hex (>=64 chars)",
                self.evidence_id
            ));
        }
        detect_plaintext_secret_violation("compliance_evidence.summary", &self.summary)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Evaluated compliance control included as a canonical Merkle leaf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceControlEvaluation {
    pub framework_id: String,
    pub control_id: String,
    pub title: String,
    pub verdict: ComplianceControlVerdict,
    pub detailed_state: ComplianceDetailedState,
    pub required_evidence_kinds: Vec<String>,
    pub matched_evidence_ids: Vec<String>,
    pub missing_evidence_kinds: Vec<String>,
    pub rationale: String,
}

/// Direction of a sibling node along a binary Merkle proof path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MerkleSide {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MerkleProofStep {
    pub side: MerkleSide,
    pub sibling_hash_hex: String,
}

/// Offline-verifiable Merkle inclusion proof for one canonical leaf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MerkleInclusionProof {
    pub leaf_id: String,
    pub leaf_index: usize,
    pub leaf_hash_hex: String,
    pub steps: Vec<MerkleProofStep>,
}

/// Summary counts over all controls in a compiled compliance pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompliancePackSummary {
    pub total_controls: usize,
    pub satisfied: usize,
    pub partial: usize,
    pub unsatisfied: usize,
    pub unobserved: usize,
    pub not_applicable: usize,
}

/// Deterministic offline-verifiable Merkle compliance pack (`decapod.compliance_pack.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompliancePack {
    pub schema: String,
    pub framework_id: String,
    pub revision_anchor: DualGitCommitAnchor,
    pub crypto_agility: CryptoAgilityDescriptor,
    pub merkle_hash_alg: HashAlgorithm,
    pub merkle_root_hex: String,
    pub compiled_at_epoch: u64,
    pub offline_verifiable: bool,
    pub grants_readiness: bool,
    pub summary: CompliancePackSummary,
    pub controls: Vec<ComplianceControlEvaluation>,
    pub evidence: Vec<ComplianceEvidenceItem>,
    pub inclusion_proofs: Vec<MerkleInclusionProof>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_envelope: Option<HybridCustodyEnvelope>,
}

/// Open declarative control mappings for `soc2.v1`, `iso27001.v1`, `hipaa.v1`,
/// `dora.v1`, and `eu_ai_act.v1`.
pub fn framework_controls(framework_id: &str) -> Result<Vec<ComplianceControlMapping>, String> {
    let defs: &[(&str, &str, &[&str], bool)] = match framework_id {
        "soc2.v1" => &[
            (
                "CC6.1",
                "Logical access & zero-plaintext secret custody",
                &["secret_drift_clean", "action_confinement"],
                false,
            ),
            (
                "CC6.6",
                "Default-deny boundary egress & extension verification",
                &["ext_verify_pass"],
                false,
            ),
            (
                "CC7.2",
                "Continuous anomaly & cryptographic posture monitoring",
                &["cbom_inventory"],
                false,
            ),
            (
                "CC8.1",
                "Commit-anchored change validation & governance checkpoints",
                &["validate_receipt", "governance_checkpoints"],
                false,
            ),
            (
                "CC9.2",
                "Vendor risk management committee review",
                &[],
                true,
            ),
        ],
        "iso27001.v1" => &[
            (
                "A.5.15",
                "Access control & least-privilege ephemeral leases",
                &["secret_drift_clean"],
                false,
            ),
            (
                "A.8.9",
                "Configuration & infrastructure drift management",
                &["infra_delta_clean"],
                false,
            ),
            (
                "A.8.24",
                "Use of cryptography & post-quantum crypto-agility",
                &["cbom_inventory", "crypto_agility_policy"],
                false,
            ),
            (
                "A.8.25",
                "Secure development lifecycle & proof-gated delivery",
                &["validate_receipt"],
                false,
            ),
            (
                "A.5.36",
                "Human audit committee compliance attestation",
                &[],
                true,
            ),
        ],
        "hipaa.v1" => &[
            (
                "164.312(a)(1)",
                "Access control & confined credential isolation",
                &["secret_drift_clean", "action_confinement"],
                false,
            ),
            (
                "164.312(b)",
                "Tamper-evident audit controls & custody trajectory",
                &["governance_checkpoints"],
                false,
            ),
            (
                "164.312(c)(1)",
                "Integrity of electronic records & signed receipts",
                &["validate_receipt"],
                false,
            ),
            (
                "164.312(e)(1)",
                "Transmission security & TLS/PQC cipher posture",
                &["cbom_inventory", "ext_verify_pass"],
                false,
            ),
            (
                "164.308(a)(5)",
                "Workforce security awareness training",
                &[],
                true,
            ),
        ],
        "dora.v1" => &[
            (
                "Art.6",
                "ICT risk management & infrastructure taxonomy inventory",
                &["infra_delta_clean"],
                false,
            ),
            (
                "Art.9",
                "Cryptographic protection & post-quantum resilience",
                &["cbom_inventory", "crypto_agility_policy"],
                false,
            ),
            (
                "Art.10",
                "Detection of anomalous egress & secret canary leaks",
                &["ext_verify_pass", "secret_drift_clean"],
                false,
            ),
            (
                "Art.11",
                "Governed rollback & verified operational resilience",
                &["validate_receipt"],
                false,
            ),
            ("Art.13", "Board-level ICT governance review", &[], true),
        ],
        "eu_ai_act.v1" => &[
            (
                "Art.9",
                "AI risk management & confined agent execution boundaries",
                &["action_confinement", "ext_verify_pass"],
                false,
            ),
            (
                "Art.12",
                "Automatic tamper-evident record-keeping & trajectory logs",
                &["governance_checkpoints", "validate_receipt"],
                false,
            ),
            (
                "Art.14",
                "Human oversight & explicit approval gates for delivery mutations",
                &["delivery_approval_policy"],
                false,
            ),
            (
                "Art.15",
                "Accuracy, robustness, and cybersecurity (CBOM & secrets)",
                &["cbom_inventory", "secret_drift_clean"],
                false,
            ),
            (
                "Art.26",
                "Deployer organizational fundamental-rights assessment",
                &[],
                true,
            ),
        ],
        other => {
            return Err(format!(
                "COMPLIANCE_FRAMEWORK_UNSUPPORTED: `{other}`; supported: {}",
                SUPPORTED_FRAMEWORKS.join(", ")
            ));
        }
    };

    Ok(defs
        .iter()
        .map(|(cid, title, kinds, human)| ComplianceControlMapping {
            framework_id: framework_id.to_string(),
            control_id: (*cid).to_string(),
            title: (*title).to_string(),
            required_evidence_kinds: kinds.iter().map(|s| (*s).to_string()).collect(),
            human_process_only: *human,
        })
        .collect())
}

/// Evaluate one control deterministically without ever fabricating `Satisfied`
/// when required evidence is missing, stale, failed, or asserted-only.
fn evaluate_control(
    mapping: &ComplianceControlMapping,
    evidence_by_kind: &BTreeMap<String, Vec<&ComplianceEvidenceItem>>,
) -> ComplianceControlEvaluation {
    if mapping.human_process_only {
        return ComplianceControlEvaluation {
            framework_id: mapping.framework_id.clone(),
            control_id: mapping.control_id.clone(),
            title: mapping.title.clone(),
            verdict: ComplianceControlVerdict::NotApplicable,
            detailed_state: ComplianceDetailedState::OutOfScopeHumanProcess,
            required_evidence_kinds: mapping.required_evidence_kinds.clone(),
            matched_evidence_ids: Vec::new(),
            missing_evidence_kinds: Vec::new(),
            rationale:
                "human organizational process control; out of technical kernel observation scope"
                    .to_string(),
        };
    }

    let mut matched_ids = BTreeSet::new();
    let mut missing_kinds = Vec::new();
    let mut any_failed = false;
    let mut any_stale = false;
    let mut any_asserted_only = false;

    for req_kind in &mapping.required_evidence_kinds {
        match evidence_by_kind.get(req_kind) {
            None => missing_kinds.push(req_kind.clone()),
            Some(items) if items.is_empty() => missing_kinds.push(req_kind.clone()),
            Some(items) => {
                // Prefer passing non-stale independently observed evidence if available,
                // while never masking an active failed observation for the same kind.
                for item in items {
                    matched_ids.insert(item.evidence_id.clone());
                    if !item.passed {
                        any_failed = true;
                    }
                    if item.stale {
                        any_stale = true;
                    }
                    if !item.independently_observed {
                        any_asserted_only = true;
                    }
                }
            }
        }
    }

    let (verdict, detailed_state, rationale) = if any_failed {
        (
            ComplianceControlVerdict::Unsatisfied,
            ComplianceDetailedState::FailedGap,
            "one or more required control checks reported a failing gap".to_string(),
        )
    } else if matched_ids.is_empty() {
        (
            ComplianceControlVerdict::Unobserved,
            ComplianceDetailedState::UnobservedMissingEvidence,
            format!(
                "no evidence observed for required kinds: {}",
                missing_kinds.join(", ")
            ),
        )
    } else if !missing_kinds.is_empty() {
        (
            ComplianceControlVerdict::Partial,
            ComplianceDetailedState::DegradedStale,
            format!(
                "partial coverage; missing required evidence kinds: {}",
                missing_kinds.join(", ")
            ),
        )
    } else if any_stale {
        (
            ComplianceControlVerdict::Partial,
            ComplianceDetailedState::DegradedStale,
            "all required evidence kinds present, but one or more records are stale".to_string(),
        )
    } else if any_asserted_only {
        (
            ComplianceControlVerdict::Partial,
            ComplianceDetailedState::SatisfiedAssertedOnly,
            "evidence present as asserted-only; independent observation required for full Satisfied verdict"
                .to_string(),
        )
    } else {
        (
            ComplianceControlVerdict::Satisfied,
            ComplianceDetailedState::SatisfiedIndependentlyObserved,
            "all required evidence kinds independently observed, fresh, and passing".to_string(),
        )
    };

    ComplianceControlEvaluation {
        framework_id: mapping.framework_id.clone(),
        control_id: mapping.control_id.clone(),
        title: mapping.title.clone(),
        verdict,
        detailed_state,
        required_evidence_kinds: mapping.required_evidence_kinds.clone(),
        matched_evidence_ids: matched_ids.into_iter().collect(),
        missing_evidence_kinds: missing_kinds,
        rationale,
    }
}

/// Domain-separated Merkle leaf hash: `H(0x00 || canonical_bytes)`.
pub fn merkle_leaf_hash(hash_alg: HashAlgorithm, canonical_bytes: &[u8]) -> Result<String, String> {
    let mut preimage = Vec::with_capacity(1 + canonical_bytes.len());
    preimage.push(0x00u8);
    preimage.extend_from_slice(canonical_bytes);
    hash_bytes_hex(hash_alg, &preimage)
}

/// Domain-separated Merkle interior node hash: `H(0x01 || left_bytes || right_bytes)`.
pub fn merkle_node_hash(
    hash_alg: HashAlgorithm,
    left_hex: &str,
    right_hex: &str,
) -> Result<String, String> {
    let left = decode_hex(left_hex)?;
    let right = decode_hex(right_hex)?;
    let mut preimage = Vec::with_capacity(1 + left.len() + right.len());
    preimage.push(0x01u8);
    preimage.extend_from_slice(&left);
    preimage.extend_from_slice(&right);
    hash_bytes_hex(hash_alg, &preimage)
}

/// Build canonical Merkle root and per-leaf inclusion proofs from ordered
/// `(leaf_id, canonical_bytes)` pairs.
pub fn build_merkle_tree(
    hash_alg: HashAlgorithm,
    leaves: &[(String, Vec<u8>)],
) -> Result<(String, Vec<MerkleInclusionProof>), String> {
    if !hash_alg.permitted_for_custody_digests() {
        return Err("MERKLE_WEAK_HASH_FORBIDDEN".to_string());
    }
    if leaves.is_empty() {
        let empty_root = merkle_leaf_hash(hash_alg, b"decapod.merkle.empty.v1")?;
        return Ok((empty_root, Vec::new()));
    }

    let mut level: Vec<String> = Vec::with_capacity(leaves.len());
    for (_, bytes) in leaves {
        level.push(merkle_leaf_hash(hash_alg, bytes)?);
    }

    let mut levels: Vec<Vec<String>> = vec![level];
    while levels.last().unwrap().len() > 1 {
        let prev = levels.last().unwrap();
        let mut next = Vec::with_capacity(prev.len().div_ceil(2));
        for pair in prev.chunks(2) {
            if pair.len() == 2 {
                next.push(merkle_node_hash(hash_alg, &pair[0], &pair[1])?);
            } else {
                // Standard odd-node promotion: hash with self so every level is strictly domain-separated.
                next.push(merkle_node_hash(hash_alg, &pair[0], &pair[0])?);
            }
        }
        levels.push(next);
    }

    let root = levels.last().unwrap()[0].clone();
    let mut proofs = Vec::with_capacity(leaves.len());

    for (leaf_idx, (leaf_id, _)) in leaves.iter().enumerate() {
        let mut idx = leaf_idx;
        let mut steps = Vec::new();
        for lvl in &levels[..levels.len() - 1] {
            let (side, sib_idx) = if idx % 2 == 0 {
                let right = if idx + 1 < lvl.len() { idx + 1 } else { idx };
                (MerkleSide::Right, right)
            } else {
                (MerkleSide::Left, idx - 1)
            };
            steps.push(MerkleProofStep {
                side,
                sibling_hash_hex: lvl[sib_idx].clone(),
            });
            idx /= 2;
        }
        proofs.push(MerkleInclusionProof {
            leaf_id: leaf_id.clone(),
            leaf_index: leaf_idx,
            leaf_hash_hex: levels[0][leaf_idx].clone(),
            steps,
        });
    }

    Ok((root, proofs))
}

/// Verify a single Merkle inclusion proof offline against `expected_root_hex`.
pub fn verify_merkle_inclusion_proof(
    hash_alg: HashAlgorithm,
    canonical_leaf_bytes: &[u8],
    proof: &MerkleInclusionProof,
    expected_root_hex: &str,
) -> Result<(), String> {
    let computed_leaf = merkle_leaf_hash(hash_alg, canonical_leaf_bytes)?;
    if computed_leaf != proof.leaf_hash_hex {
        return Err(format!(
            "MERKLE_LEAF_HASH_MISMATCH: leaf `{}` content tampered",
            proof.leaf_id
        ));
    }
    let mut acc = computed_leaf;
    for step in &proof.steps {
        acc = match step.side {
            MerkleSide::Left => merkle_node_hash(hash_alg, &step.sibling_hash_hex, &acc)?,
            MerkleSide::Right => merkle_node_hash(hash_alg, &acc, &step.sibling_hash_hex)?,
        };
    }
    if acc != expected_root_hex {
        return Err(format!(
            "MERKLE_ROOT_MISMATCH: inclusion proof for `{}` does not reach merkle_root_hex",
            proof.leaf_id
        ));
    }
    Ok(())
}

fn canonical_pack_leaves(
    controls: &[ComplianceControlEvaluation],
    evidence: &[ComplianceEvidenceItem],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut leaves = Vec::with_capacity(controls.len() + evidence.len());
    for c in controls {
        let id = format!("control:{}:{}", c.framework_id, c.control_id);
        let bytes =
            serde_json::to_vec(c).map_err(|e| format!("COMPLIANCE_LEAF_SERIALIZE({id}): {e}"))?;
        leaves.push((id, bytes));
    }
    for ev in evidence {
        let id = format!("evidence:{}:{}", ev.evidence_kind, ev.evidence_id);
        let bytes =
            serde_json::to_vec(ev).map_err(|e| format!("COMPLIANCE_LEAF_SERIALIZE({id}): {e}"))?;
        leaves.push((id, bytes));
    }
    leaves.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(leaves)
}

/// Compile a deterministic, Merkle-rooted `decapod.compliance_pack.v1` bundle.
pub fn compile_compliance_pack(
    framework_id: &str,
    revision_anchor: DualGitCommitAnchor,
    crypto_agility: CryptoAgilityDescriptor,
    mut evidence: Vec<ComplianceEvidenceItem>,
    compiled_at_epoch: u64,
) -> Result<CompliancePack, String> {
    revision_anchor.validate()?;
    crypto_agility.validate()?;
    let mappings = framework_controls(framework_id)?;
    for ev in &evidence {
        ev.validate()?;
    }
    evidence.sort_by(|a, b| {
        a.evidence_kind
            .cmp(&b.evidence_kind)
            .then_with(|| a.evidence_id.cmp(&b.evidence_id))
    });

    let mut by_kind: BTreeMap<String, Vec<&ComplianceEvidenceItem>> = BTreeMap::new();
    for ev in &evidence {
        by_kind
            .entry(ev.evidence_kind.clone())
            .or_default()
            .push(ev);
    }

    let mut controls: Vec<ComplianceControlEvaluation> = mappings
        .iter()
        .map(|m| evaluate_control(m, &by_kind))
        .collect();
    controls.sort_by(|a, b| a.control_id.cmp(&b.control_id));

    let merkle_hash_alg = crypto_agility.hash_alg;
    let leaves = canonical_pack_leaves(&controls, &evidence)?;
    let (merkle_root_hex, inclusion_proofs) = build_merkle_tree(merkle_hash_alg, &leaves)?;

    let mut summary = CompliancePackSummary {
        total_controls: controls.len(),
        satisfied: 0,
        partial: 0,
        unsatisfied: 0,
        unobserved: 0,
        not_applicable: 0,
    };
    for c in &controls {
        match c.verdict {
            ComplianceControlVerdict::Satisfied => summary.satisfied += 1,
            ComplianceControlVerdict::Partial => summary.partial += 1,
            ComplianceControlVerdict::Unsatisfied => summary.unsatisfied += 1,
            ComplianceControlVerdict::Unobserved => summary.unobserved += 1,
            ComplianceControlVerdict::NotApplicable => summary.not_applicable += 1,
        }
    }

    Ok(CompliancePack {
        schema: COMPLIANCE_PACK_SCHEMA.to_string(),
        framework_id: framework_id.to_string(),
        revision_anchor,
        crypto_agility,
        merkle_hash_alg,
        merkle_root_hex,
        compiled_at_epoch,
        offline_verifiable: true,
        grants_readiness: false,
        summary,
        controls,
        evidence,
        inclusion_proofs,
        custody_envelope: None,
    })
}

/// Seal a compiled compliance pack with a `HybridCustodyEnvelope` binding the
/// Merkle root, framework ID, and dual-hash Git commit anchor.
pub fn seal_compliance_pack(
    pack: &mut CompliancePack,
    signer_key_id: &str,
    ed25519_pkcs8: Option<&[u8]>,
    pq_public_key: Option<&[u8]>,
    pq_backend: Option<&dyn PqSignatureBackend>,
) -> Result<(), String> {
    let seal_payload = format!(
        "{}:{}:{}",
        pack.framework_id,
        pack.merkle_hash_alg.as_str(),
        pack.merkle_root_hex
    );
    let envelope = HybridCustodyEnvelope::sign(
        "decapod.compliance_pack.v1",
        pack.crypto_agility.clone(),
        Some(pack.revision_anchor.clone()),
        seal_payload.as_bytes(),
        signer_key_id,
        ed25519_pkcs8,
        pq_public_key,
        pq_backend,
        None,
    )?;
    pack.custody_envelope = Some(envelope);
    Ok(())
}

/// Offline verification result for `decapod compliance verify-pack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompliancePackVerificationResult {
    pub valid: bool,
    pub offline_verified: bool,
    pub merkle_root_verified: bool,
    pub proofs_verified_count: usize,
    pub verdict_honesty_verified: bool,
    pub signature_verification: Option<HybridVerificationLevel>,
    pub errors: Vec<String>,
}

/// Verify a `CompliancePack` completely offline with zero network or DB access.
/// Detects:
/// - Merkle root or leaf tampering
/// - Missing or forged inclusion proofs
/// - Dishonest verdict inflation (`Satisfied` without matched independent passing
///   evidence or with missing required evidence kinds)
/// - Plaintext secret leakage in evidence summaries
/// - Invalid cryptographic custody envelope signature (when present)
pub fn verify_compliance_pack_offline(
    pack: &CompliancePack,
    expected_classical_pk: Option<&[u8]>,
    pq_backend: Option<&dyn PqSignatureBackend>,
) -> CompliancePackVerificationResult {
    let mut errors = Vec::new();
    if pack.schema != COMPLIANCE_PACK_SCHEMA {
        errors.push(format!(
            "COMPLIANCE_PACK_INVALID_SCHEMA: expected `{COMPLIANCE_PACK_SCHEMA}`"
        ));
    }
    if pack.grants_readiness {
        errors.push("COMPLIANCE_PACK_GRANTS_READINESS_FORBIDDEN".to_string());
    }
    if let Err(e) = pack.revision_anchor.validate() {
        errors.push(e);
    }
    if let Err(e) = pack.crypto_agility.validate() {
        errors.push(e);
    }
    for ev in &pack.evidence {
        if let Err(e) = ev.validate() {
            errors.push(e);
        }
    }

    // Check verdict honesty against evidence (no fabricated Satisfied verdicts).
    let ev_map: BTreeMap<&str, &ComplianceEvidenceItem> = pack
        .evidence
        .iter()
        .map(|e| (e.evidence_id.as_str(), e))
        .collect();
    let mut verdict_honesty_verified = true;
    for ctrl in &pack.controls {
        if ctrl.verdict == ComplianceControlVerdict::Satisfied {
            if ctrl.matched_evidence_ids.is_empty() || !ctrl.missing_evidence_kinds.is_empty() {
                verdict_honesty_verified = false;
                errors.push(format!(
                    "COMPLIANCE_VERDICT_FABRICATION_DETECTED: control `{}` claims Satisfied with missing evidence",
                    ctrl.control_id
                ));
            }
            for eid in &ctrl.matched_evidence_ids {
                match ev_map.get(eid.as_str()) {
                    Some(ev) if ev.independently_observed && ev.passed && !ev.stale => {}
                    _ => {
                        verdict_honesty_verified = false;
                        errors.push(format!(
                            "COMPLIANCE_VERDICT_FABRICATION_DETECTED: control `{}` claims Satisfied using unverified/stale/failed evidence `{eid}`",
                            ctrl.control_id
                        ));
                    }
                }
            }
        }
    }

    // Recompute canonical Merkle tree and verify every leaf inclusion proof.
    let mut merkle_root_verified = false;
    let mut proofs_verified_count = 0usize;
    match canonical_pack_leaves(&pack.controls, &pack.evidence) {
        Err(e) => errors.push(e),
        Ok(leaves) => match build_merkle_tree(pack.merkle_hash_alg, &leaves) {
            Err(e) => errors.push(e),
            Ok((recomputed_root, _)) => {
                if recomputed_root != pack.merkle_root_hex {
                    errors.push(format!(
                        "COMPLIANCE_MERKLE_ROOT_TAMPERED: expected `{}`, recomputed `{recomputed_root}`",
                        pack.merkle_root_hex
                    ));
                } else {
                    merkle_root_verified = true;
                }
                if pack.inclusion_proofs.len() != leaves.len() {
                    errors.push(format!(
                        "COMPLIANCE_INCLUSION_PROOF_COUNT_MISMATCH: expected {}, got {}",
                        leaves.len(),
                        pack.inclusion_proofs.len()
                    ));
                }
                for (leaf, proof) in leaves.iter().zip(pack.inclusion_proofs.iter()) {
                    if leaf.0 != proof.leaf_id {
                        errors.push(format!(
                            "COMPLIANCE_PROOF_LEAF_ID_MISMATCH: expected `{}`, got `{}`",
                            leaf.0, proof.leaf_id
                        ));
                        continue;
                    }
                    match verify_merkle_inclusion_proof(
                        pack.merkle_hash_alg,
                        &leaf.1,
                        proof,
                        &pack.merkle_root_hex,
                    ) {
                        Ok(()) => proofs_verified_count += 1,
                        Err(e) => errors.push(e),
                    }
                }
            }
        },
    }

    let mut signature_verification = None;
    if let Some(ref envelope) = pack.custody_envelope {
        let seal_payload = format!(
            "{}:{}:{}",
            pack.framework_id,
            pack.merkle_hash_alg.as_str(),
            pack.merkle_root_hex
        );
        match envelope.verify(seal_payload.as_bytes(), expected_classical_pk, pq_backend) {
            Ok(level) => signature_verification = Some(level),
            Err(e) => errors.push(e),
        }
    }

    CompliancePackVerificationResult {
        valid: errors.is_empty(),
        offline_verified: true,
        merkle_root_verified,
        proofs_verified_count,
        verdict_honesty_verified,
        signature_verification,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::crypto_agility::{
        CryptoAgilityDescriptor, DualGitCommitAnchor, HashAlgorithm, KemAlgorithm,
        SignatureAlgorithm,
    };
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn anchor() -> DualGitCommitAnchor {
        DualGitCommitAnchor::dual(
            "DecapodLabs/decapod",
            "1".repeat(40),
            "2".repeat(64),
            Some("master".to_string()),
            None,
        )
        .unwrap()
    }

    #[test]
    fn unobserved_evidence_never_fabricates_satisfied() {
        let pack = compile_compliance_pack(
            "soc2.v1",
            anchor(),
            CryptoAgilityDescriptor::classical_ed25519_sha256(),
            vec![],
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(pack.summary.satisfied, 0);
        assert_eq!(pack.summary.unobserved, 4);
        assert_eq!(pack.summary.not_applicable, 1);
        let verification = verify_compliance_pack_offline(&pack, None, None);
        assert!(verification.valid);
        assert!(verification.verdict_honesty_verified);
    }

    #[test]
    fn merkle_pack_compiles_seals_and_detects_tampering_offline() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

        let evidence = vec![
            ComplianceEvidenceItem {
                evidence_id: "ev-secret-1".to_string(),
                evidence_kind: "secret_drift_clean".to_string(),
                digest_hex: "a".repeat(64),
                independently_observed: true,
                passed: true,
                stale: false,
                summary: "zero plaintext secret drift observed".to_string(),
            },
            ComplianceEvidenceItem {
                evidence_id: "ev-conf-1".to_string(),
                evidence_kind: "action_confinement".to_string(),
                digest_hex: "b".repeat(64),
                independently_observed: true,
                passed: true,
                stale: false,
                summary: "OCI confinement active".to_string(),
            },
            ComplianceEvidenceItem {
                evidence_id: "ev-ext-1".to_string(),
                evidence_kind: "ext_verify_pass".to_string(),
                digest_hex: "c".repeat(64),
                independently_observed: false, // asserted-only -> Partial!
                passed: true,
                stale: false,
                summary: "self-asserted extension check".to_string(),
            },
        ];

        let desc = CryptoAgilityDescriptor::new(
            SignatureAlgorithm::Ed25519,
            HashAlgorithm::Sha3_256,
            KemAlgorithm::None,
        )
        .unwrap();

        let mut pack =
            compile_compliance_pack("soc2.v1", anchor(), desc, evidence, 1_700_000_000).unwrap();
        assert_eq!(pack.summary.satisfied, 1); // CC6.1
        assert_eq!(pack.summary.partial, 1); // CC6.6 asserted-only
        assert_eq!(pack.summary.unobserved, 2); // CC7.2, CC8.1
        assert_eq!(pack.summary.not_applicable, 1); // CC9.2

        seal_compliance_pack(
            &mut pack,
            "compliance-signer-1",
            Some(pkcs8.as_ref()),
            None,
            None,
        )
        .unwrap();
        let ok = verify_compliance_pack_offline(&pack, Some(kp.public_key().as_ref()), None);
        assert!(ok.valid, "errors: {:?}", ok.errors);
        assert!(ok.merkle_root_verified);
        assert_eq!(
            ok.signature_verification,
            Some(HybridVerificationLevel::ClassicalEd25519Verified)
        );

        // Adversarial tamper: inflate CC6.6 verdict from Partial to Satisfied!
        let mut tampered = pack.clone();
        tampered
            .controls
            .iter_mut()
            .find(|c| c.control_id == "CC6.6")
            .unwrap()
            .verdict = ComplianceControlVerdict::Satisfied;
        let bad = verify_compliance_pack_offline(&tampered, Some(kp.public_key().as_ref()), None);
        assert!(!bad.valid);
        assert!(!bad.merkle_root_verified);
        assert!(!bad.verdict_honesty_verified);
    }
}
