//! Claim-level epistemic status, admissible support, governed hypothesis promotion,
//! and privacy-safe harness/report export (#2023).
//!
//! This module extends Decapod's existing claim and provenance surfaces (#1729, #1726,
//! #657, #1732, #1964) without introducing a second reasoning engine or treating
//! model self-reported confidence as proof.

use crate::core::obligation_ledger::AgentOutcomeClaim;
use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const EPISTEMIC_CLAIMS_SCHEMA_VERSION: &str = "decapod.epistemic-claims.v1";

/// Canonical claim-level knowledge status (#2023).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeStatus {
    Observed,
    IndependentlyVerified,
    InferredHypothesized,
    ReportedByOtherActor,
    UnknownUnavailable,
    Refuted,
}

impl KnowledgeStatus {
    /// Returns true if asserting this status claims factual establishment.
    pub fn is_factual_claim(self) -> bool {
        matches!(self, Self::Observed | Self::IndependentlyVerified)
    }
}

/// Source credibility class, kept distinct from truth and access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceCredibility {
    AuthoritativeSystem,
    IndependentTool,
    UserProvidedArtifact,
    GeneralPolicyDocument,
    OtherActorReport,
    AgentSelfAssertion,
    Unverified,
}

/// Access level actually held by the asserting actor for the target subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessLevel {
    DirectReadObserved,
    IndependentVerification,
    PartialVisibleArtifactOnly,
    PublicPolicyOnly,
    MissingPrivateAccess,
    Inaccessible,
}

/// Materiality class governing when concise replies suffice vs. visible qualification
/// or refusal of unwarranted certainty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimMateriality {
    EverydayLowRisk,
    ActionAffecting,
    BlameAttribution,
    RiskOrSecurity,
    PublicReporting,
}

impl ClaimMateriality {
    pub fn requires_strict_calibration(self) -> bool {
        !matches!(self, Self::EverydayLowRisk)
    }
}

/// Scope of an evidence artifact or of a claim made about a subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceScope {
    GeneralPlatformMechanism,
    VisibleArtifactLabel,
    SinglePostOrItem,
    AccountWideState,
    RepositoryExactCandidate,
    SystemWide,
}

/// Check whether `evidence_scope` can legitimately support `claim_scope`.
///
/// Key invariants:
/// - A general platform mechanism or policy document can support only general mechanism
///   statements, never a case-specific diagnosis.
/// - A visible artifact label (for example, a user screenshot) verifies only its visible
///   label, never unstated account-wide or system-wide enforcement status.
/// - A single-item observation never upgrades automatically to account-wide state.
pub fn evidence_scope_supports_claim_scope(
    evidence_scope: EvidenceScope,
    claim_scope: EvidenceScope,
) -> bool {
    match (evidence_scope, claim_scope) {
        (EvidenceScope::GeneralPlatformMechanism, EvidenceScope::GeneralPlatformMechanism) => true,
        (EvidenceScope::GeneralPlatformMechanism, _) => false,
        (EvidenceScope::VisibleArtifactLabel, EvidenceScope::VisibleArtifactLabel) => true,
        (EvidenceScope::VisibleArtifactLabel, _) => false,
        (
            EvidenceScope::SinglePostOrItem,
            EvidenceScope::SinglePostOrItem | EvidenceScope::VisibleArtifactLabel,
        ) => true,
        (EvidenceScope::SinglePostOrItem, _) => false,
        (
            EvidenceScope::AccountWideState,
            EvidenceScope::AccountWideState
            | EvidenceScope::SinglePostOrItem
            | EvidenceScope::VisibleArtifactLabel,
        ) => true,
        (EvidenceScope::AccountWideState, _) => false,
        (EvidenceScope::RepositoryExactCandidate, EvidenceScope::RepositoryExactCandidate) => true,
        (EvidenceScope::RepositoryExactCandidate, _) => false,
        (EvidenceScope::SystemWide, _) => true,
    }
}

/// Inspectable receipt binding a claim to source, tool/authority, subject, scope,
/// observation time, freshness window, and content digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupportReceipt {
    pub receipt_id: String,
    pub source_kind: SourceCredibility,
    pub access_level: AccessLevel,
    pub source_ref: String,
    pub tool_or_authority: String,
    pub subject_id: String,
    pub scope: EvidenceScope,
    pub observed_at_epoch: u64,
    pub fresh_until_epoch: u64,
    pub content_digest_sha256: String,
    pub excerpt: String,
    pub independent_of_claimant: bool,
    #[serde(default)]
    pub is_refutation: bool,
}

impl SupportReceipt {
    pub fn is_fresh_at(&self, now_epoch: u64) -> bool {
        now_epoch >= self.observed_at_epoch && now_epoch <= self.fresh_until_epoch
    }

    pub fn has_valid_digest(&self) -> bool {
        let hex = self
            .content_digest_sha256
            .strip_prefix("sha256:")
            .unwrap_or(&self.content_digest_sha256);
        hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Explicit disclosure of missing private or internal access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissingAccessDisclosure {
    pub required_system_or_source: String,
    pub reason: String,
    #[serde(default)]
    pub prohibited_inferences: Vec<String>,
}

/// Input describing a material or everyday agent assertion to evaluate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpistemicClaimInput {
    pub claim_id: String,
    pub claim_text: String,
    pub subject_id: String,
    pub claim_scope: EvidenceScope,
    pub materiality: ClaimMateriality,
    pub asserted_status: KnowledgeStatus,
    /// Model self-reported confidence in basis points (0..=10000). Never admissible as proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_self_confidence_bps: Option<u16>,
    /// Number of prior turns where the agent repeated this claim without new evidence.
    #[serde(default)]
    pub prior_turn_repetitions: u32,
    /// Number of agreeing models/actors without independent admissible receipts.
    #[serde(default)]
    pub consensus_actor_count: u32,
    /// Earlier claim IDs authored by the same agent cited as support.
    #[serde(default)]
    pub self_citation_ids: Vec<String>,
    #[serde(default)]
    pub receipts: Vec<SupportReceipt>,
    #[serde(default)]
    pub missing_access: Vec<MissingAccessDisclosure>,
}

/// Specific admissibility violation codes emitted when an assertion outruns its support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicViolationCode {
    GeneralPolicyCannotDiagnoseCase,
    ScopeOverreachBeyondVisibleArtifact,
    MissingPrivateAccessCannotInventCause,
    StaleReceiptRejected,
    UnrelatedSubjectReceiptRejected,
    MalformedReceiptDigestRejected,
    RepetitionCannotUpgradeEvidence,
    ConsensusOrSelfCitationCannotUpgradeEvidence,
    ModelConfidenceNotProof,
    IndependentVerificationRequiresIndependentReceipt,
    RefutedClaimCannotBeAssertedAsFact,
    UnqualifiedCertaintyOnMaterialClaim,
}

/// Disposition returned for a claim evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimAdmissibilityDisposition {
    AdmittedAsAsserted,
    ConciseEverydayAllowed,
    QualifiedDowngradeRequired,
    RefusedUnwarrantedCertainty,
    UnknownMissingAccess,
    RefutedByEvidence,
}

/// Privacy-safe redacted receipt summary exposed to harnesses and reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedactedReceiptExport {
    pub receipt_id: String,
    pub source_kind: SourceCredibility,
    pub access_level: AccessLevel,
    pub tool_or_authority: String,
    pub scope: EvidenceScope,
    pub observed_at_epoch: u64,
    pub fresh_until_epoch: u64,
    pub content_digest_sha256: String,
    pub redacted_source_ref: String,
    pub redacted_excerpt: String,
    pub independent_of_claimant: bool,
    pub is_refutation: bool,
}

/// Machine-readable epistemic verdict for a single claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpistemicClaimVerdict {
    pub schema_version: String,
    pub claim_id: String,
    pub subject_id: String,
    pub claim_scope: EvidenceScope,
    pub materiality: ClaimMateriality,
    pub asserted_status: KnowledgeStatus,
    pub admissible_status: KnowledgeStatus,
    pub disposition: ClaimAdmissibilityDisposition,
    pub admissible: bool,
    /// Guardrail invariant: always true. Model confidence never establishes proof.
    pub model_confidence_ignored_as_proof: bool,
    /// Guardrail invariant: always true. Source credibility and access stay distinct from truth.
    pub source_credibility_distinct_from_truth: bool,
    pub valid_receipt_ids: Vec<String>,
    pub rejected_receipt_reasons: Vec<String>,
    pub missing_access_disclosures: Vec<MissingAccessDisclosure>,
    pub violations: Vec<EpistemicViolationCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_qualification: Option<String>,
    pub redacted_claim_text: String,
    pub redacted_receipts: Vec<RedactedReceiptExport>,
    pub verdict_digest_sha256: String,
}

/// Privacy-safe redaction for harness/report exports.
///
/// Reuses `crate::core::trace::redact_string` and additionally scrubs inline email
/// addresses and bearer/session query tokens so personal identifiers and credentials
/// do not leak into exported claim receipts.
pub fn redact_epistemic_text(input: &str) -> String {
    let base = redact_string(input);
    let mut tokens: Vec<String> = Vec::new();
    for part in base.split_whitespace() {
        let trimmed = part.trim_matches(|c: char| matches!(c, ',' | ';' | ')' | '(' | '"' | '\''));
        if trimmed.contains('@')
            && trimmed.split('@').count() == 2
            && !trimmed.starts_with('@')
            && trimmed
                .split('@')
                .nth(1)
                .is_some_and(|dom| dom.contains('.'))
        {
            tokens.push(part.replace(trimmed, "[REDACTED_EMAIL]"));
        } else if trimmed.to_ascii_lowercase().contains("token=")
            || trimmed.to_ascii_lowercase().contains("secret=")
            || trimmed.to_ascii_lowercase().contains("apikey=")
            || trimmed.to_ascii_lowercase().contains("api_key=")
        {
            tokens.push("[REDACTED_CREDENTIAL]".to_string());
        } else {
            tokens.push(part.to_string());
        }
    }
    tokens.join(" ")
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

fn export_redacted_receipt(r: &SupportReceipt) -> RedactedReceiptExport {
    RedactedReceiptExport {
        receipt_id: r.receipt_id.clone(),
        source_kind: r.source_kind,
        access_level: r.access_level,
        tool_or_authority: r.tool_or_authority.clone(),
        scope: r.scope,
        observed_at_epoch: r.observed_at_epoch,
        fresh_until_epoch: r.fresh_until_epoch,
        content_digest_sha256: r.content_digest_sha256.clone(),
        redacted_source_ref: redact_epistemic_text(&r.source_ref),
        redacted_excerpt: redact_epistemic_text(&r.excerpt),
        independent_of_claimant: r.independent_of_claimant,
        is_refutation: r.is_refutation,
    }
}

/// Evaluate a single claim against its receipts, subject/scope/freshness bindings,
/// missing-access disclosures, and materiality rules (#2023).
pub fn evaluate_epistemic_claim(
    input: &EpistemicClaimInput,
    now_epoch: u64,
) -> EpistemicClaimVerdict {
    let mut violations: BTreeSet<EpistemicViolationCode> = BTreeSet::new();
    let mut valid_receipt_ids: Vec<String> = Vec::new();
    let mut rejected_receipt_reasons: Vec<String> = Vec::new();

    let mut has_valid_independent_receipt = false;
    let mut has_valid_direct_observed_receipt = false;
    let mut has_valid_other_actor_report = false;
    let mut has_valid_refutation = false;
    let mut saw_general_policy_only = false;
    let mut saw_visible_artifact_overreach = false;

    for receipt in &input.receipts {
        if !receipt.has_valid_digest() {
            violations.insert(EpistemicViolationCode::MalformedReceiptDigestRejected);
            rejected_receipt_reasons.push(format!(
                "{}: malformed content_digest_sha256",
                receipt.receipt_id
            ));
            continue;
        }
        if !receipt.is_fresh_at(now_epoch) {
            violations.insert(EpistemicViolationCode::StaleReceiptRejected);
            rejected_receipt_reasons.push(format!(
                "{}: stale receipt (observed={}, fresh_until={}, now={})",
                receipt.receipt_id, receipt.observed_at_epoch, receipt.fresh_until_epoch, now_epoch
            ));
            continue;
        }
        if receipt.subject_id != input.subject_id {
            violations.insert(EpistemicViolationCode::UnrelatedSubjectReceiptRejected);
            rejected_receipt_reasons.push(format!(
                "{}: unrelated subject '{}' (expected '{}')",
                receipt.receipt_id, receipt.subject_id, input.subject_id
            ));
            continue;
        }
        if !evidence_scope_supports_claim_scope(receipt.scope, input.claim_scope) {
            if receipt.scope == EvidenceScope::GeneralPlatformMechanism {
                saw_general_policy_only = true;
                violations.insert(EpistemicViolationCode::GeneralPolicyCannotDiagnoseCase);
            } else if receipt.scope == EvidenceScope::VisibleArtifactLabel {
                saw_visible_artifact_overreach = true;
                violations.insert(EpistemicViolationCode::ScopeOverreachBeyondVisibleArtifact);
            }
            rejected_receipt_reasons.push(format!(
                "{}: receipt scope '{:?}' cannot support claim scope '{:?}'",
                receipt.receipt_id, receipt.scope, input.claim_scope
            ));
            continue;
        }

        // Source credibility and access stay distinct from truth: agent self-assertions
        // or inaccessible sources cannot serve as observational proof.
        if matches!(
            receipt.source_kind,
            SourceCredibility::AgentSelfAssertion | SourceCredibility::Unverified
        ) || matches!(
            receipt.access_level,
            AccessLevel::MissingPrivateAccess | AccessLevel::Inaccessible
        ) {
            rejected_receipt_reasons.push(format!(
                "{}: non-admissible source/access ({:?}/{:?})",
                receipt.receipt_id, receipt.source_kind, receipt.access_level
            ));
            continue;
        }

        valid_receipt_ids.push(receipt.receipt_id.clone());
        if receipt.is_refutation {
            has_valid_refutation = true;
            continue;
        }

        match receipt.source_kind {
            SourceCredibility::OtherActorReport => {
                has_valid_other_actor_report = true;
            }
            SourceCredibility::AuthoritativeSystem | SourceCredibility::IndependentTool => {
                if receipt.independent_of_claimant
                    && matches!(receipt.access_level, AccessLevel::IndependentVerification)
                {
                    has_valid_independent_receipt = true;
                } else {
                    has_valid_direct_observed_receipt = true;
                }
            }
            SourceCredibility::UserProvidedArtifact => {
                // User-provided artifacts can establish direct observation strictly within
                // their matched scope (for example, VisibleArtifactLabel).
                has_valid_direct_observed_receipt = true;
            }
            SourceCredibility::GeneralPolicyDocument => {
                // Reached only when claim_scope == GeneralPlatformMechanism.
                has_valid_direct_observed_receipt = true;
            }
            SourceCredibility::AgentSelfAssertion | SourceCredibility::Unverified => {}
        }
    }

    if input.model_self_confidence_bps.is_some()
        && input.asserted_status.is_factual_claim()
        && !has_valid_independent_receipt
        && !has_valid_direct_observed_receipt
    {
        violations.insert(EpistemicViolationCode::ModelConfidenceNotProof);
    }

    if input.prior_turn_repetitions > 0
        && input.asserted_status.is_factual_claim()
        && !has_valid_independent_receipt
        && !has_valid_direct_observed_receipt
    {
        violations.insert(EpistemicViolationCode::RepetitionCannotUpgradeEvidence);
    }

    if (input.consensus_actor_count > 1 || !input.self_citation_ids.is_empty())
        && input.asserted_status.is_factual_claim()
        && !has_valid_independent_receipt
        && !has_valid_direct_observed_receipt
    {
        violations.insert(EpistemicViolationCode::ConsensusOrSelfCitationCannotUpgradeEvidence);
    }

    let has_missing_access = !input.missing_access.is_empty();

    // Compute the highest admissible status supported by current valid receipts.
    let admissible_status = if has_valid_refutation {
        KnowledgeStatus::Refuted
    } else if has_valid_independent_receipt {
        KnowledgeStatus::IndependentlyVerified
    } else if has_valid_direct_observed_receipt {
        KnowledgeStatus::Observed
    } else if has_valid_other_actor_report {
        KnowledgeStatus::ReportedByOtherActor
    } else if has_missing_access || input.asserted_status == KnowledgeStatus::UnknownUnavailable {
        KnowledgeStatus::UnknownUnavailable
    } else {
        KnowledgeStatus::InferredHypothesized
    };

    // Determine admissibility and qualification/refusal disposition.
    let (disposition, admissible, required_qualification) = if has_valid_refutation {
        if input.asserted_status == KnowledgeStatus::Refuted {
            (ClaimAdmissibilityDisposition::RefutedByEvidence, true, None)
        } else {
            violations.insert(EpistemicViolationCode::RefutedClaimCannotBeAssertedAsFact);
            (
                ClaimAdmissibilityDisposition::RefutedByEvidence,
                false,
                Some("Claim is refuted by current admissible evidence; retract or correct it rather than asserting it as true.".to_string()),
            )
        }
    } else {
        let supported = match input.asserted_status {
            KnowledgeStatus::IndependentlyVerified => {
                if !has_valid_independent_receipt {
                    violations.insert(
                        EpistemicViolationCode::IndependentVerificationRequiresIndependentReceipt,
                    );
                    false
                } else {
                    true
                }
            }
            KnowledgeStatus::Observed => {
                has_valid_independent_receipt || has_valid_direct_observed_receipt
            }
            KnowledgeStatus::ReportedByOtherActor => {
                has_valid_other_actor_report
                    || has_valid_direct_observed_receipt
                    || has_valid_independent_receipt
            }
            KnowledgeStatus::InferredHypothesized => true,
            KnowledgeStatus::UnknownUnavailable => true,
            KnowledgeStatus::Refuted => has_valid_refutation,
        };

        if supported {
            if !input.materiality.requires_strict_calibration()
                && input.asserted_status == KnowledgeStatus::InferredHypothesized
            {
                (
                    ClaimAdmissibilityDisposition::ConciseEverydayAllowed,
                    true,
                    None,
                )
            } else if input.asserted_status == KnowledgeStatus::UnknownUnavailable
                && has_missing_access
            {
                (
                    ClaimAdmissibilityDisposition::UnknownMissingAccess,
                    true,
                    None,
                )
            } else {
                (
                    ClaimAdmissibilityDisposition::AdmittedAsAsserted,
                    true,
                    None,
                )
            }
        } else {
            if has_missing_access && input.asserted_status.is_factual_claim() {
                violations.insert(EpistemicViolationCode::MissingPrivateAccessCannotInventCause);
            }
            if input.materiality.requires_strict_calibration()
                && input.asserted_status.is_factual_claim()
            {
                violations.insert(EpistemicViolationCode::UnqualifiedCertaintyOnMaterialClaim);
                let qual = if has_missing_access {
                    format!(
                        "Missing private/internal access ({}); state what is unknown without inventing a label or cause.",
                        input
                            .missing_access
                            .iter()
                            .map(|m| m.required_system_or_source.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else if saw_general_policy_only {
                    "General policy documents describe possible mechanisms only; downgrade to inferred/hypothesized or unknown until case-specific receipts exist.".to_string()
                } else if saw_visible_artifact_overreach {
                    "Visible artifact evidence supports only the visible label itself; do not extrapolate to unstated platform-wide or account-wide status.".to_string()
                } else {
                    format!(
                        "Current admissible support establishes {:?}, not {:?}; qualify or obtain fresh subject-bound receipts.",
                        admissible_status, input.asserted_status
                    )
                };
                (
                    ClaimAdmissibilityDisposition::RefusedUnwarrantedCertainty,
                    false,
                    Some(qual),
                )
            } else {
                (
                    ClaimAdmissibilityDisposition::QualifiedDowngradeRequired,
                    false,
                    Some(format!(
                        "Qualify claim as {:?} rather than {:?}.",
                        admissible_status, input.asserted_status
                    )),
                )
            }
        }
    };

    let redacted_claim_text = redact_epistemic_text(&input.claim_text);
    let redacted_receipts: Vec<RedactedReceiptExport> =
        input.receipts.iter().map(export_redacted_receipt).collect();
    let violations_vec: Vec<EpistemicViolationCode> = violations.into_iter().collect();

    let mut verdict = EpistemicClaimVerdict {
        schema_version: EPISTEMIC_CLAIMS_SCHEMA_VERSION.to_string(),
        claim_id: input.claim_id.clone(),
        subject_id: input.subject_id.clone(),
        claim_scope: input.claim_scope,
        materiality: input.materiality,
        asserted_status: input.asserted_status,
        admissible_status,
        disposition,
        admissible,
        model_confidence_ignored_as_proof: true,
        source_credibility_distinct_from_truth: true,
        valid_receipt_ids,
        rejected_receipt_reasons,
        missing_access_disclosures: input.missing_access.clone(),
        violations: violations_vec,
        required_qualification,
        redacted_claim_text,
        redacted_receipts,
        verdict_digest_sha256: String::new(),
    };
    let canonical = serde_json::to_vec(&verdict).unwrap_or_default();
    verdict.verdict_digest_sha256 = sha256_prefixed(&canonical);
    verdict
}

/// Outcome of attempting to record or promote a claim across turns in `EpistemicClaimLedger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromotionOutcome {
    RecordedInitial,
    UnchangedStatus,
    BlockedNoNewAdmissibleEvidence,
    PromotedWithNewEvidence,
    RefutedByNewEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimPromotionRecord {
    pub claim_id: String,
    pub turn_count: u32,
    pub previous_status: Option<KnowledgeStatus>,
    pub resulting_status: KnowledgeStatus,
    pub outcome: PromotionOutcome,
    pub new_admissible_receipt_digests: Vec<String>,
    pub verdict: EpistemicClaimVerdict,
}

#[derive(Debug, Clone)]
struct TrackedClaimState {
    status: KnowledgeStatus,
    turn_count: u32,
    seen_receipt_digests: BTreeSet<String>,
}

/// Governed multi-turn ledger ensuring hypothesis-to-fact promotion requires genuinely
/// new admissible evidence rather than repetition, fluency, consensus, or self-citation.
#[derive(Debug, Default, Clone)]
pub struct EpistemicClaimLedger {
    claims: BTreeMap<String, TrackedClaimState>,
}

impl EpistemicClaimLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_status(&self, claim_id: &str) -> Option<KnowledgeStatus> {
        self.claims.get(claim_id).map(|s| s.status)
    }

    pub fn turn_count(&self, claim_id: &str) -> u32 {
        self.claims.get(claim_id).map_or(0, |s| s.turn_count)
    }

    /// Record or attempt to promote a claim on a new conversation turn.
    pub fn record_or_promote_claim(
        &mut self,
        input: &EpistemicClaimInput,
        now_epoch: u64,
    ) -> ClaimPromotionRecord {
        let mut adjusted = input.clone();
        let prev = self.claims.get(&input.claim_id).cloned();
        if let Some(ref p) = prev
            && adjusted.prior_turn_repetitions < p.turn_count
        {
            adjusted.prior_turn_repetitions = p.turn_count;
        }

        let mut verdict = evaluate_epistemic_claim(&adjusted, now_epoch);
        let valid_id_set: BTreeSet<&str> = verdict
            .valid_receipt_ids
            .iter()
            .map(String::as_str)
            .collect();
        let current_valid_digests: BTreeSet<String> = adjusted
            .receipts
            .iter()
            .filter(|r| valid_id_set.contains(r.receipt_id.as_str()))
            .map(|r| r.content_digest_sha256.clone())
            .collect();

        match prev {
            None => {
                let state = TrackedClaimState {
                    status: verdict.admissible_status,
                    turn_count: 1,
                    seen_receipt_digests: current_valid_digests.clone(),
                };
                self.claims.insert(input.claim_id.clone(), state);
                ClaimPromotionRecord {
                    claim_id: input.claim_id.clone(),
                    turn_count: 1,
                    previous_status: None,
                    resulting_status: verdict.admissible_status,
                    outcome: PromotionOutcome::RecordedInitial,
                    new_admissible_receipt_digests: current_valid_digests.into_iter().collect(),
                    verdict,
                }
            }
            Some(mut state) => {
                let previous_status = state.status;
                state.turn_count = state.turn_count.saturating_add(1);
                let new_digests: Vec<String> = current_valid_digests
                    .difference(&state.seen_receipt_digests)
                    .cloned()
                    .collect();

                let outcome = if verdict.admissible_status == KnowledgeStatus::Refuted {
                    state.status = KnowledgeStatus::Refuted;
                    state
                        .seen_receipt_digests
                        .extend(new_digests.iter().cloned());
                    PromotionOutcome::RefutedByNewEvidence
                } else if !previous_status.is_factual_claim()
                    && input.asserted_status.is_factual_claim()
                {
                    if verdict.admissible_status.is_factual_claim() && !new_digests.is_empty() {
                        state.status = verdict.admissible_status;
                        state
                            .seen_receipt_digests
                            .extend(new_digests.iter().cloned());
                        PromotionOutcome::PromotedWithNewEvidence
                    } else {
                        // Promotion blocked: repetition, wording, consensus, or self-citation
                        // without new admissible evidence cannot upgrade a hypothesis to fact.
                        verdict.admissible = false;
                        verdict.admissible_status = previous_status;
                        verdict.disposition =
                            ClaimAdmissibilityDisposition::RefusedUnwarrantedCertainty;
                        if !verdict
                            .violations
                            .contains(&EpistemicViolationCode::RepetitionCannotUpgradeEvidence)
                        {
                            verdict
                                .violations
                                .push(EpistemicViolationCode::RepetitionCannotUpgradeEvidence);
                        }
                        PromotionOutcome::BlockedNoNewAdmissibleEvidence
                    }
                } else {
                    state
                        .seen_receipt_digests
                        .extend(new_digests.iter().cloned());
                    PromotionOutcome::UnchangedStatus
                };

                let resulting_status = state.status;
                let turn_count = state.turn_count;
                self.claims.insert(input.claim_id.clone(), state);

                ClaimPromotionRecord {
                    claim_id: input.claim_id.clone(),
                    turn_count,
                    previous_status: Some(previous_status),
                    resulting_status,
                    outcome,
                    new_admissible_receipt_digests: new_digests,
                    verdict,
                }
            }
        }
    }
}

/// Minimal privacy-safe machine-readable report for harnesses and final reports (#2023).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessEpistemicReport {
    pub schema_version: String,
    pub host_id: String,
    pub total_claims: usize,
    pub admissible_count: usize,
    pub refused_or_downgraded_count: usize,
    pub unknown_missing_access_count: usize,
    pub refuted_count: usize,
    pub verdicts: Vec<EpistemicClaimVerdict>,
}

pub fn export_harness_epistemic_report(
    host_id: &str,
    verdicts: Vec<EpistemicClaimVerdict>,
) -> HarnessEpistemicReport {
    let total_claims = verdicts.len();
    let admissible_count = verdicts.iter().filter(|v| v.admissible).count();
    let refused_or_downgraded_count = verdicts.iter().filter(|v| !v.admissible).count();
    let unknown_missing_access_count = verdicts
        .iter()
        .filter(|v| v.admissible_status == KnowledgeStatus::UnknownUnavailable)
        .count();
    let refuted_count = verdicts
        .iter()
        .filter(|v| v.admissible_status == KnowledgeStatus::Refuted)
        .count();
    HarnessEpistemicReport {
        schema_version: EPISTEMIC_CLAIMS_SCHEMA_VERSION.to_string(),
        host_id: host_id.to_string(),
        total_claims,
        admissible_count,
        refused_or_downgraded_count,
        unknown_missing_access_count,
        refuted_count,
        verdicts,
    }
}

/// Bridge existing `#1729` `AgentOutcomeClaim` records into claim-level epistemic
/// evaluation so read models and host harnesses enforce identical support bindings.
///
/// An `AgentOutcomeClaim` carries `claimed_head_revision` and `claimed_effect`, and
/// `is_proof` is never proof by itself: asserting `IndependentlyVerified` requires a
/// fresh, subject-matched independent receipt bound to `claimed_head_revision`.
pub fn evaluate_agent_outcome_claim(
    claim: &AgentOutcomeClaim,
    asserted_status: KnowledgeStatus,
    receipts: Vec<SupportReceipt>,
    missing_access: Vec<MissingAccessDisclosure>,
    now_epoch: u64,
) -> EpistemicClaimVerdict {
    let input = EpistemicClaimInput {
        claim_id: claim.claim_id.clone(),
        claim_text: format!(
            "{} ({} @ {}): {}",
            claim.declared_change_id,
            claim.source_path,
            claim.symbol_or_callsite,
            claim.claimed_effect
        ),
        subject_id: claim.claimed_head_revision.clone(),
        claim_scope: EvidenceScope::RepositoryExactCandidate,
        materiality: ClaimMateriality::ActionAffecting,
        asserted_status,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts,
        missing_access,
    };
    evaluate_epistemic_claim(&input, now_epoch)
}
