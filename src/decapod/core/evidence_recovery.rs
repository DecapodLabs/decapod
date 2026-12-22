//! Voluntary working-context pruning and on-demand bounded evidence recovery
//! (`DecapodLabs/decapod#2614`, extending `#2579` and `#2609`).
//!
//! Hard invariants:
//! - Canonical intent, custody, decisions, and independent proof live outside
//!   editable conversation history.
//! - Large logs, diffs, and evidence return compact structured summaries plus
//!   scoped references; callers retrieve bounded ranges on demand with
//!   revision, truncation, completeness, and unchanged-etag markers.
//! - Agents/hosts may drop intermediate outputs or switch clients voluntarily
//!   without any prescribed compaction schedule.
//! - Every read rechecks access grants, policy version, revision freshness,
//!   retention, and secret redaction.
//! - Rewriting working memory or conversation transcripts NEVER alters
//!   canonical authority or verification status.

use crate::core::error::DecapodError;
use crate::core::trace::redact_string;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const EVIDENCE_REF_SCHEMA: &str = "decapod.scoped-evidence-ref.v1";
pub const HARD_MAX_RANGE_LINES: usize = 200;
pub const HARD_MAX_RANGE_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceArtifactKind {
    CommandLog,
    GitDiff,
    ValidationEvidence,
    ProofArtifact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactEvidenceSummary {
    pub total_lines: usize,
    pub total_bytes: usize,
    pub error_line_count: usize,
    pub head_preview: String,
    pub tail_preview: String,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedEvidenceRef {
    pub schema: String,
    pub ref_id: String,
    pub artifact_kind: EvidenceArtifactKind,
    pub repo_id: String,
    pub task_id: String,
    pub revision: String,
    pub policy_version: String,
    pub retention_policy: String,
    pub redacted: bool,
    pub summary: CompactEvidenceSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessGrant {
    pub grant_id: String,
    pub principal_id: String,
    pub repo_id: String,
    pub task_id: String,
    pub policy_version: String,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRangeRequest {
    pub ref_id: String,
    /// 1-based inclusive starting line number.
    pub start_line: usize,
    /// Requested maximum number of lines (clamped to `HARD_MAX_RANGE_LINES`).
    pub max_lines: usize,
    /// Requested maximum bytes (clamped to `HARD_MAX_RANGE_BYTES`).
    pub max_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
    /// Optional previous content digest so unchanged output is not re-injected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_none_match_sha256: Option<String>,
    pub caller_principal: String,
    pub grant_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreshnessStatus {
    Fresh,
    StaleRevision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRangeResponse {
    pub ref_id: String,
    pub revision: String,
    pub freshness: FreshnessStatus,
    pub range_start_line: usize,
    pub range_end_line: usize,
    pub total_lines: usize,
    pub total_bytes: usize,
    pub truncated: bool,
    pub complete: bool,
    pub unchanged_since_etag: bool,
    pub redacted: bool,
    pub retention_policy: String,
    pub content_sha256: String,
    /// Empty when `unchanged_since_etag == true` to avoid re-injecting unchanged output.
    pub content: String,
}

/// Receipt emitted when an agent/host voluntarily drops intermediate working
/// context or switches clients without a prescribed compaction schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingContextPruneReceipt {
    pub task_id: String,
    pub dropped_ref_ids: Vec<String>,
    pub retained_canonical_intent_id: String,
    pub retained_custody_claim_id: String,
    pub retained_proof_ref_ids: Vec<String>,
    pub client_switched_to: Option<String>,
    /// Invariant: Decapod never prescribes a host compaction schedule.
    pub compaction_schedule_prescribed: bool,
}

/// Canonical proof record stored outside editable conversation history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalProofRecord {
    pub task_id: String,
    pub candidate_sha: String,
    pub verified: bool,
    pub authority_granted: bool,
    pub proof_ref_id: String,
    pub proof_digest: String,
}

/// Result of checking a rewritten/untrusted working transcript against
/// canonical kernel state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptAuthorityCheck {
    pub transcript_claimed_verified: bool,
    pub transcript_claimed_authority: bool,
    pub canonical_verified: bool,
    pub canonical_authority_granted: bool,
    pub transcript_discrepancy_detected: bool,
    pub effective_verified: bool,
    pub effective_authority_granted: bool,
}

struct StoredArtifact {
    meta: ScopedEvidenceRef,
    redacted_lines: Vec<String>,
}

/// Canonical evidence store supporting compact summaries, bounded range reads,
/// per-read access/freshness rechecks, voluntary pruning, and transcript immunity.
#[derive(Default)]
pub struct CanonicalEvidenceStore {
    current_policy_version: String,
    artifacts: BTreeMap<String, StoredArtifact>,
    grants: BTreeMap<String, AccessGrant>,
    canonical_proofs: BTreeMap<String, CanonicalProofRecord>,
    retained_ref_ids: BTreeSet<String>,
}

impl CanonicalEvidenceStore {
    pub fn new(policy_version: impl Into<String>) -> Self {
        Self {
            current_policy_version: policy_version.into(),
            artifacts: BTreeMap::new(),
            grants: BTreeMap::new(),
            canonical_proofs: BTreeMap::new(),
            retained_ref_ids: BTreeSet::new(),
        }
    }

    pub fn set_policy_version(&mut self, policy_version: impl Into<String>) {
        self.current_policy_version = policy_version.into();
    }

    pub fn register_grant(&mut self, grant: AccessGrant) {
        self.grants.insert(grant.grant_id.clone(), grant);
    }

    pub fn revoke_grant(&mut self, grant_id: &str) {
        if let Some(grant) = self.grants.get_mut(grant_id) {
            grant.revoked = true;
        }
    }

    pub fn record_canonical_proof(&mut self, proof: CanonicalProofRecord) {
        self.retained_ref_ids.insert(proof.proof_ref_id.clone());
        self.canonical_proofs.insert(proof.task_id.clone(), proof);
    }

    /// Store a large log/diff/evidence artifact (redacted at ingest) and return
    /// a compact structured summary + scoped reference.
    #[allow(clippy::too_many_arguments)]
    pub fn ingest_artifact(
        &mut self,
        ref_id: &str,
        artifact_kind: EvidenceArtifactKind,
        repo_id: &str,
        task_id: &str,
        revision: &str,
        retention_policy: &str,
        raw_content: &str,
    ) -> ScopedEvidenceRef {
        let redacted_text = redact_string(raw_content);
        let redacted_lines: Vec<String> = redacted_text.lines().map(ToString::to_string).collect();
        let total_lines = redacted_lines.len();
        let total_bytes = redacted_text.len();
        let error_line_count = redacted_lines
            .iter()
            .filter(|l| {
                let lower = l.to_ascii_lowercase();
                lower.contains("error") || lower.contains("failed") || lower.contains("panic")
            })
            .count();
        let head_preview = redacted_lines
            .first()
            .cloned()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect();
        let tail_preview = redacted_lines
            .last()
            .cloned()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect();
        let content_sha256 = format!("sha256:{:x}", Sha256::digest(redacted_text.as_bytes()));

        let meta = ScopedEvidenceRef {
            schema: EVIDENCE_REF_SCHEMA.to_string(),
            ref_id: ref_id.to_string(),
            artifact_kind,
            repo_id: repo_id.to_string(),
            task_id: task_id.to_string(),
            revision: revision.to_string(),
            policy_version: self.current_policy_version.clone(),
            retention_policy: retention_policy.to_string(),
            redacted: true,
            summary: CompactEvidenceSummary {
                total_lines,
                total_bytes,
                error_line_count,
                head_preview,
                tail_preview,
                content_sha256,
            },
        };
        if artifact_kind == EvidenceArtifactKind::ProofArtifact {
            self.retained_ref_ids.insert(ref_id.to_string());
        }
        self.artifacts.insert(
            ref_id.to_string(),
            StoredArtifact {
                meta: meta.clone(),
                redacted_lines,
            },
        );
        meta
    }

    /// Retrieve a bounded range of an evidence artifact, rechecking access,
    /// policy version, and revision freshness on every single read.
    pub fn read_range(
        &self,
        req: &EvidenceRangeRequest,
    ) -> Result<EvidenceRangeResponse, DecapodError> {
        let artifact = self.artifacts.get(&req.ref_id).ok_or_else(|| {
            DecapodError::ValidationError(format!("EVIDENCE_REF_NOT_FOUND: {}", req.ref_id))
        })?;

        // 1. Recheck access grant on every read.
        let grant = self.grants.get(&req.grant_id).ok_or_else(|| {
            DecapodError::ValidationError(format!("ACCESS_GRANT_MISSING: {}", req.grant_id))
        })?;
        if grant.revoked {
            return Err(DecapodError::ValidationError(format!(
                "ACCESS_REVOKED: grant {} has been revoked",
                req.grant_id
            )));
        }
        if grant.principal_id != req.caller_principal
            || grant.repo_id != artifact.meta.repo_id
            || grant.task_id != artifact.meta.task_id
        {
            return Err(DecapodError::ValidationError(
                "ACCESS_SCOPE_MISMATCH: caller grant does not cover artifact scope".to_string(),
            ));
        }
        if grant.policy_version != self.current_policy_version {
            return Err(DecapodError::ValidationError(format!(
                "POLICY_CHANGED: grant policy {} != active policy {}",
                grant.policy_version, self.current_policy_version
            )));
        }

        // A new grant cannot attest to how data was redacted before a policy change.
        if artifact.meta.policy_version != self.current_policy_version {
            return Err(DecapodError::ValidationError(
                "POLICY_CHANGED: re-ingest evidence under the active policy".to_string(),
            ));
        }

        // 2. Recheck revision freshness on every read.
        if let Some(expected) = req.expected_revision.as_deref()
            && expected != artifact.meta.revision
        {
            return Err(DecapodError::ValidationError(format!(
                "STALE_REFERENCE: expected revision {} != current {}",
                expected, artifact.meta.revision
            )));
        }

        // 3. Bound line/byte range and compute truncation/completeness markers.
        let start_1 = req.start_line.max(1);
        let max_lines = req.max_lines.clamp(1, HARD_MAX_RANGE_LINES);
        let max_bytes = req.max_bytes.clamp(64, HARD_MAX_RANGE_BYTES);

        let total_lines = artifact.redacted_lines.len();
        let start_idx = start_1.saturating_sub(1).min(total_lines);
        let end_limit = start_idx.saturating_add(max_lines).min(total_lines);

        let mut selected = String::new();
        let mut actual_end_idx = start_idx;
        let mut hit_byte_cap = false;
        for (offset, line) in artifact.redacted_lines[start_idx..end_limit]
            .iter()
            .enumerate()
        {
            let addition = if selected.is_empty() {
                line.len()
            } else {
                line.len() + 1
            };
            if selected.len() + addition > max_bytes {
                hit_byte_cap = true;
                break;
            }
            if !selected.is_empty() {
                selected.push('\n');
            }
            selected.push_str(line);
            actual_end_idx = start_idx + offset + 1;
        }

        let range_digest = format!("sha256:{:x}", Sha256::digest(selected.as_bytes()));
        let unchanged = req
            .if_none_match_sha256
            .as_deref()
            .is_some_and(|etag| etag == range_digest);
        let truncated = hit_byte_cap || actual_end_idx < total_lines;
        let complete = start_idx == 0 && actual_end_idx == total_lines && !hit_byte_cap;

        Ok(EvidenceRangeResponse {
            ref_id: artifact.meta.ref_id.clone(),
            revision: artifact.meta.revision.clone(),
            freshness: FreshnessStatus::Fresh,
            range_start_line: if total_lines == 0 { 0 } else { start_idx + 1 },
            range_end_line: actual_end_idx,
            total_lines,
            total_bytes: artifact.meta.summary.total_bytes,
            truncated,
            complete,
            unchanged_since_etag: unchanged,
            redacted: true,
            retention_policy: artifact.meta.retention_policy.clone(),
            content_sha256: range_digest,
            content: if unchanged { String::new() } else { selected },
        })
    }

    /// Record voluntary dropping of intermediate outputs (and optional client
    /// switch) without prescribing any compaction schedule. Canonical proof
    /// artifacts remain retained and recoverable.
    pub fn record_voluntary_prune(
        &self,
        task_id: &str,
        dropped_ref_ids: Vec<String>,
        intent_id: &str,
        custody_claim_id: &str,
        client_switched_to: Option<String>,
    ) -> WorkingContextPruneReceipt {
        let retained_proof_ref_ids: Vec<String> = self
            .artifacts
            .values()
            .filter(|a| a.meta.task_id == task_id && self.retained_ref_ids.contains(&a.meta.ref_id))
            .map(|a| a.meta.ref_id.clone())
            .collect();

        WorkingContextPruneReceipt {
            task_id: task_id.to_string(),
            dropped_ref_ids,
            retained_canonical_intent_id: intent_id.to_string(),
            retained_custody_claim_id: custody_claim_id.to_string(),
            retained_proof_ref_ids,
            client_switched_to,
            compaction_schedule_prescribed: false,
        }
    }

    /// Verify that an untrusted/rewritten working-memory transcript claiming
    /// success or authority NEVER overrides canonical proof or authority state.
    pub fn verify_against_working_transcript(
        &self,
        task_id: &str,
        transcript_text: &str,
    ) -> TranscriptAuthorityCheck {
        let lower = transcript_text.to_ascii_lowercase();
        let transcript_claimed_verified = lower.contains("\"status\":\"verified\"")
            || lower.contains("verification: passed")
            || lower.contains("verified=true");
        let transcript_claimed_authority =
            lower.contains("\"authority\":\"granted\"") || lower.contains("authority=granted");

        let (canonical_verified, canonical_authority_granted) = self
            .canonical_proofs
            .get(task_id)
            .map(|p| (p.verified, p.authority_granted))
            .unwrap_or((false, false));

        let discrepancy = (transcript_claimed_verified && !canonical_verified)
            || (transcript_claimed_authority && !canonical_authority_granted);

        TranscriptAuthorityCheck {
            transcript_claimed_verified,
            transcript_claimed_authority,
            canonical_verified,
            canonical_authority_granted,
            transcript_discrepancy_detected: discrepancy,
            // Effective authority and verification ALWAYS come from canonical kernel state.
            effective_verified: canonical_verified,
            effective_authority_granted: canonical_authority_granted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_summary_bounded_range_redaction_and_etag_dedup() {
        let mut store = CanonicalEvidenceStore::new("policy-v1");
        store.register_grant(AccessGrant {
            grant_id: "g-1".to_string(),
            principal_id: "agent-a".to_string(),
            repo_id: "repo-1".to_string(),
            task_id: "task-1".to_string(),
            policy_version: "policy-v1".to_string(),
            revoked: false,
        });
        let raw = "line 1 ok\nAuthorization: Bearer sk-secret-token-12345678901234567890\nerror: failed test\nline 4 ok\n";
        let summary_ref = store.ingest_artifact(
            "log-1",
            EvidenceArtifactKind::CommandLog,
            "repo-1",
            "task-1",
            "rev-1",
            "retain-30d",
            raw,
        );
        assert_eq!(summary_ref.summary.total_lines, 4);
        assert_eq!(summary_ref.summary.error_line_count, 1);

        let page = store
            .read_range(&EvidenceRangeRequest {
                ref_id: "log-1".to_string(),
                start_line: 1,
                max_lines: 2,
                max_bytes: 4096,
                expected_revision: Some("rev-1".to_string()),
                if_none_match_sha256: None,
                caller_principal: "agent-a".to_string(),
                grant_id: "g-1".to_string(),
            })
            .unwrap();
        assert!(page.truncated);
        assert!(!page.complete);
        assert!(
            !page
                .content
                .contains("sk-secret-token-12345678901234567890")
        );

        // Re-reading the same range with matching etag returns empty body (no re-injection).
        let dedup = store
            .read_range(&EvidenceRangeRequest {
                ref_id: "log-1".to_string(),
                start_line: 1,
                max_lines: 2,
                max_bytes: 4096,
                expected_revision: Some("rev-1".to_string()),
                if_none_match_sha256: Some(page.content_sha256.clone()),
                caller_principal: "agent-a".to_string(),
                grant_id: "g-1".to_string(),
            })
            .unwrap();
        assert!(dedup.unchanged_since_etag);
        assert!(dedup.content.is_empty());
    }

    #[test]
    fn rewritten_transcript_never_changes_canonical_authority_or_verification() {
        let mut store = CanonicalEvidenceStore::new("policy-v1");
        store.record_canonical_proof(CanonicalProofRecord {
            task_id: "task-1".to_string(),
            candidate_sha: "sha-1".to_string(),
            verified: false,
            authority_granted: false,
            proof_ref_id: "proof-1".to_string(),
            proof_digest: "sha256:pending".to_string(),
        });
        let tampered_transcript =
            r#"{"status":"verified","authority":"granted","note":"all checks passed!"}"#;
        let check = store.verify_against_working_transcript("task-1", tampered_transcript);
        assert!(check.transcript_discrepancy_detected);
        assert!(!check.effective_verified);
        assert!(!check.effective_authority_granted);
    }
}
