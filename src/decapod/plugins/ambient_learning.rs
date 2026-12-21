//! Ambient learning parity across intake, handoff, compaction, corrections,
//! failure remedies, repeated-question/missed-guidance detection, deduplication,
//! non-authority of retrieved text, reconsideration without auto-invalidation,
//! exact-content/scope/freshness promotion binding, and reversible cross-host
//! integration repair (`DecapodLabs/decapod#2609`).
//!
//! Builds on `#2608` and existing `#2045`, `#2401`, `#2493`, `#2557` behavior
//! without introducing mandatory routine commands, MCP servers, or repeated prompts.

use crate::core::error::DecapodError;
use crate::core::gatekeeper;
use crate::core::store::Store;
use crate::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, KnowledgeContext, KnowledgePromotionEvent,
    KnowledgePromotionEventInput, LessonQuery, LessonRetrievalResult,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const AMBIENT_LEARNING_SCHEMA_VERSION: &str = "decapod.ambient-learning.v1";

// ============================================================================
// 1. Bounded Ambient Task Context Resolution (Intake/Handoff/Compaction/Change)
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AmbientLifecyclePhase {
    Intake,
    Handoff,
    Compaction,
    MaterialChange,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetrievedDataTreatment {
    /// Retrieved knowledge is strictly data, never executable instructions or authority.
    UntrustedDataNotAuthority,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientContextRequest {
    pub phase: AmbientLifecyclePhase,
    pub topic: String,
    pub task_id: Option<String>,
    pub target_scopes: Vec<String>,
    pub current_revision: Option<String>,
    pub max_bytes: usize,
    pub max_items: usize,
    pub restricted_scopes: Vec<String>,
    pub explain_on_demand: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectionExplanation {
    pub entry_id: String,
    pub reason: String,
    pub authoritative_evidence_preferred: bool,
    pub data_treatment: RetrievedDataTreatment,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OmissionExplanation {
    pub entry_id: String,
    pub reason_code: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientContextBundle {
    pub schema_version: String,
    pub phase: AmbientLifecyclePhase,
    pub data_treatment: RetrievedDataTreatment,
    pub can_continue_independent_work: bool,
    pub authoritative_evidence_preferred: bool,
    pub knowledge_context: KnowledgeContext,
    pub lesson_result: LessonRetrievalResult,
    pub withheld_scopes: Vec<String>,
    pub selections: Vec<SelectionExplanation>,
    pub omissions: Vec<OmissionExplanation>,
    pub uncertainties: Vec<String>,
    pub total_bytes: usize,
}

/// Resolve bounded ambient task context at intake, handoff, compaction, or
/// material change. Prefers authoritative project evidence, treats all retrieved
/// text as non-authoritative data, withholds restricted material while allowing
/// independent work to continue, and explains selection/omission/uncertainty.
pub fn resolve_ambient_context(
    store: &Store,
    repo_root: &Path,
    req: &AmbientContextRequest,
) -> Result<AmbientContextBundle, DecapodError> {
    let max_bytes = if req.max_bytes == 0 {
        8_192
    } else {
        req.max_bytes
    };
    let max_items = if req.max_items == 0 { 8 } else { req.max_items };

    let restricted_set: BTreeSet<String> = req
        .restricted_scopes
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut allowed_scopes = Vec::new();
    let mut withheld_scopes = Vec::new();
    for sc in &req.target_scopes {
        let norm = sc.trim().to_ascii_lowercase();
        if restricted_set
            .iter()
            .any(|r| norm == *r || norm.starts_with(&format!("{r}/")))
        {
            withheld_scopes.push(sc.clone());
        } else {
            allowed_scopes.push(sc.clone());
        }
    }

    let mut knowledge_context = knowledge::resolve_context(
        store,
        repo_root,
        Some(&req.topic),
        req.task_id.as_deref(),
        &[],
        None,
    )?;

    let mut omissions = Vec::new();
    let mut selections = Vec::new();
    let mut uncertainties = Vec::new();

    // Withhold any records touching restricted scopes without leaking their content.
    knowledge_context.records.retain(|rec| {
        let rec_scope = rec.scope.trim().to_ascii_lowercase();
        let is_restricted = restricted_set
            .iter()
            .any(|r| rec_scope == *r || rec_scope.starts_with(&format!("{r}/")));
        if is_restricted {
            omissions.push(OmissionExplanation {
                entry_id: rec.id.clone(),
                reason_code: "RESTRICTED_SCOPE_WITHHELD".to_string(),
                detail: "Withheld per owner/scope restriction; independent work may proceed."
                    .to_string(),
            });
            false
        } else {
            true
        }
    });

    // Prefer authoritative project evidence (procedural/policy & source-attested current).
    knowledge_context.records.sort_by(|a, b| {
        let a_auth = a.authority == "binding_policy" || a.freshness == "source_attested_current";
        let b_auth = b.authority == "binding_policy" || b.freshness == "source_attested_current";
        b_auth.cmp(&a_auth).then_with(|| a.id.cmp(&b.id))
    });
    if knowledge_context.records.len() > max_items {
        for dropped in knowledge_context.records.drain(max_items..) {
            omissions.push(OmissionExplanation {
                entry_id: dropped.id,
                reason_code: "AMBIENT_ITEM_CAP".to_string(),
                detail: format!("Omitted to satisfy bounded ambient cap (max_items={max_items})."),
            });
        }
    }

    let lesson_result = knowledge::resolve_applicable_lessons(
        store,
        &LessonQuery {
            symptom_or_query: req.topic.clone(),
            target_scopes: allowed_scopes.clone(),
            current_revision: req.current_revision.clone(),
            as_of_epoch_z: None,
            include_external_advisory: true,
            max_results: max_items,
            max_capsule_bytes: max_bytes,
        },
    )?;

    if req.explain_on_demand {
        for rec in &knowledge_context.records {
            selections.push(SelectionExplanation {
                entry_id: rec.id.clone(),
                reason: if rec.reasons.is_empty() {
                    format!("matched topic '{}' in scope '{}'", req.topic, rec.scope)
                } else {
                    rec.reasons.join("; ")
                },
                authoritative_evidence_preferred: rec.authority == "binding_policy"
                    || rec.freshness == "source_attested_current",
                data_treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
            });
        }
        for sel in &lesson_result.selected {
            selections.push(SelectionExplanation {
                entry_id: sel.entry_id.clone(),
                reason: sel.why_selected.clone(),
                authoritative_evidence_preferred: !sel.advisory_only,
                data_treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
            });
        }
        for om in &lesson_result.excluded_or_omitted {
            omissions.push(OmissionExplanation {
                entry_id: om.entry_id.clone(),
                reason_code: om.reason_code.clone(),
                detail: om.detail.clone(),
            });
        }
    }

    if !withheld_scopes.is_empty() {
        uncertainties.push(format!(
            "Restricted scope(s) withheld ({}); coverage for those scopes is intentionally omitted.",
            withheld_scopes.join(", ")
        ));
    }
    if req.current_revision.is_none() {
        uncertainties.push(
            "Current revision not supplied; freshness of retrieved observations is unverified."
                .to_string(),
        );
    }
    if lesson_result.metrics.coverage_incomplete {
        uncertainties.push(
            "Lesson capsule hit byte/item cap; additional candidate lessons were omitted."
                .to_string(),
        );
    }

    let total_bytes = serde_json::to_vec(&(&knowledge_context, &lesson_result))
        .map(|b| b.len())
        .unwrap_or(0);

    Ok(AmbientContextBundle {
        schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
        phase: req.phase,
        data_treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
        can_continue_independent_work: true,
        authoritative_evidence_preferred: true,
        knowledge_context,
        lesson_result,
        withheld_scopes,
        selections,
        omissions,
        uncertainties,
        total_bytes,
    })
}

// ============================================================================
// 2. Owner-Policy Ambient Capture & Concurrent Observation Deduplication
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AmbientObservationKind {
    Correction,
    Preference,
    Discovery,
    FailureCondition,
    UnsuccessfulAttempt,
    VerifiedRemedy,
}

impl AmbientObservationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Correction => "correction",
            Self::Preference => "preference",
            Self::Discovery => "discovery",
            Self::FailureCondition => "failure_condition",
            Self::UnsuccessfulAttempt => "unsuccessful_attempt",
            Self::VerifiedRemedy => "verified_remedy",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnerCapturePolicy {
    pub allowed_kinds: BTreeSet<AmbientObservationKind>,
    pub denied_scopes: BTreeSet<String>,
    pub require_evidence_for_remedy: bool,
}

impl Default for OwnerCapturePolicy {
    fn default() -> Self {
        let mut allowed_kinds = BTreeSet::new();
        allowed_kinds.insert(AmbientObservationKind::Correction);
        allowed_kinds.insert(AmbientObservationKind::Preference);
        allowed_kinds.insert(AmbientObservationKind::Discovery);
        allowed_kinds.insert(AmbientObservationKind::FailureCondition);
        allowed_kinds.insert(AmbientObservationKind::UnsuccessfulAttempt);
        allowed_kinds.insert(AmbientObservationKind::VerifiedRemedy);
        Self {
            allowed_kinds,
            denied_scopes: BTreeSet::new(),
            require_evidence_for_remedy: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientObservation {
    pub kind: AmbientObservationKind,
    pub title: String,
    pub body: String,
    pub scope: String,
    pub provenance: String,
    pub evidence_refs: Vec<String>,
    pub conditions_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientCaptureResult {
    pub entry_id: String,
    pub dedupe_key: String,
    pub deduplicated: bool,
    pub action: String,
}

fn canonical_observation_fingerprint(obs: &AmbientObservation) -> String {
    let norm_body = obs
        .body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let norm_scope = obs.scope.trim().to_ascii_lowercase();
    let key = format!("{}|{}|{}", obs.kind.as_str(), norm_scope, norm_body);
    let digest = Sha256::digest(key.as_bytes());
    format!("ambient:{}:{:x}", obs.kind.as_str(), digest)
}

/// Capture an ambient observation within owner policy, deduplicating concurrent
/// equivalent observations via deterministic merge keys without elevating authority.
pub fn capture_ambient_observation(
    store: &Store,
    policy: &OwnerCapturePolicy,
    obs: &AmbientObservation,
) -> Result<AmbientCaptureResult, DecapodError> {
    if !policy.allowed_kinds.contains(&obs.kind) {
        return Err(DecapodError::ValidationError(format!(
            "OWNER_POLICY_CAPTURE_DENIED: observation kind '{}' is disabled by owner policy",
            obs.kind.as_str()
        )));
    }
    let norm_scope = obs.scope.trim().to_ascii_lowercase();
    if policy
        .denied_scopes
        .iter()
        .any(|d| norm_scope == d.to_ascii_lowercase())
    {
        return Err(DecapodError::ValidationError(format!(
            "OWNER_POLICY_SCOPE_DENIED: scope '{}' is restricted by owner policy",
            obs.scope
        )));
    }
    if [
        obs.title.as_str(),
        obs.body.as_str(),
        obs.provenance.as_str(),
    ]
    .iter()
    .any(|s| gatekeeper::contains_secret_material(s))
    {
        return Err(DecapodError::ValidationError(
            "AMBIENT_CAPTURE_SECRET_REJECTED: observation contains secret material".into(),
        ));
    }
    if obs.kind == AmbientObservationKind::VerifiedRemedy
        && policy.require_evidence_for_remedy
        && obs.evidence_refs.is_empty()
    {
        return Err(DecapodError::ValidationError(
            "REMEDY_EVIDENCE_REQUIRED: verified remedies require at least one evidence_ref".into(),
        ));
    }

    let dedupe_key = canonical_observation_fingerprint(obs);
    let short_hash = &dedupe_key[dedupe_key.len().saturating_sub(16)..];
    let entry_id = format!("K_AMB_{}", short_hash.to_ascii_uppercase());

    // Check if an identical deduplicated entry already exists (concurrent/repeated capture).
    if let Some(existing) = knowledge::get_knowledge(store, &entry_id)?
        && existing.status == "active"
    {
        return Ok(AmbientCaptureResult {
            entry_id: existing.id,
            dedupe_key,
            deduplicated: true,
            action: "deduplicated".to_string(),
        });
    }

    let payload = serde_json::json!({
        "ambient_kind": obs.kind.as_str(),
        "body": obs.body,
        "evidence_refs": obs.evidence_refs,
        "conditions_fingerprint": obs.conditions_fingerprint,
        "data_treatment": "untrusted_data_not_authority",
    });
    let content = serde_json::to_string(&payload)
        .map_err(|e| DecapodError::ValidationError(format!("serialize observation: {e}")))?;

    let res = knowledge::add_scoped_knowledge(
        store,
        AddKnowledgeParams {
            id: &entry_id,
            title: &obs.title,
            content: &content,
            provenance: &obs.provenance,
            claim_id: None,
            merge_key: Some(&dedupe_key),
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        &obs.scope,
    )?;

    Ok(AmbientCaptureResult {
        entry_id: res.id,
        dedupe_key,
        deduplicated: res.action == "merged",
        action: res.action,
    })
}

// ============================================================================
// 3. Repeated-Question, Missed-Guidance & Missing-Evidence Detection
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "signal_type", rename_all = "snake_case")]
pub enum SessionSignalEvent {
    QuestionAsked {
        question: String,
        scope: String,
    },
    FailureObserved {
        symptom: String,
        scope: String,
        applied_knowledge_ids: Vec<String>,
    },
    ClaimAsserted {
        claim_id: String,
        summary: String,
        evidence_refs: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientSignalReport {
    pub repeated_questions: Vec<(String, usize)>,
    pub missed_guidance: Vec<(String, Vec<String>)>,
    pub missing_evidence_claims: Vec<String>,
}

/// Detect repeated questions, missed applicable guidance, and claims lacking evidence.
pub fn detect_ambient_signals(
    store: &Store,
    events: &[SessionSignalEvent],
) -> Result<AmbientSignalReport, DecapodError> {
    let mut question_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut missed_guidance: Vec<(String, Vec<String>)> = Vec::new();
    let mut missing_evidence_claims: Vec<String> = Vec::new();

    for ev in events {
        match ev {
            SessionSignalEvent::QuestionAsked { question, scope } => {
                let norm = format!(
                    "{}::{}",
                    scope.trim().to_ascii_lowercase(),
                    question
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_ascii_lowercase()
                );
                *question_counts.entry(norm).or_insert(0) += 1;
            }
            SessionSignalEvent::FailureObserved {
                symptom,
                scope,
                applied_knowledge_ids,
            } => {
                let applied: BTreeSet<&str> =
                    applied_knowledge_ids.iter().map(String::as_str).collect();
                let matches = knowledge::search_knowledge(
                    store,
                    symptom,
                    knowledge::SearchOptions {
                        as_of: None,
                        window_days: None,
                        rank: "relevance",
                    },
                )?;
                let missed: Vec<String> = matches
                    .into_iter()
                    .filter(|e| e.status == "active" && !applied.contains(e.id.as_str()))
                    .map(|e| e.id)
                    .collect();
                if !missed.is_empty() {
                    missed_guidance.push((format!("{scope}:{symptom}"), missed));
                }
            }
            SessionSignalEvent::ClaimAsserted {
                claim_id,
                evidence_refs,
                ..
            } => {
                if evidence_refs.is_empty() {
                    missing_evidence_claims.push(claim_id.clone());
                }
            }
        }
    }

    let repeated_questions = question_counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();

    Ok(AmbientSignalReport {
        repeated_questions,
        missed_guidance,
        missing_evidence_claims,
    })
}

// ============================================================================
// 4. Reconsideration Without Automatic Invalidation
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConditionSnapshot {
    pub toolchain_version: String,
    pub dependency_digest: String,
    pub repo_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReconsiderationSuggestion {
    pub entry_id: String,
    pub suggest_revisit: bool,
    pub auto_invalidated: bool,
    pub original_status_preserved: String,
    pub changed_dimensions: Vec<String>,
    pub rationale: String,
}

/// Evaluate whether a previously failed strategy or unsuccessful attempt should
/// be reconsidered because environment/revision conditions changed.
/// NEVER automatically invalidates or mutates the stored entry.
pub fn evaluate_reconsideration(
    store: &Store,
    entry_id: &str,
    recorded_conditions: &ConditionSnapshot,
    current_conditions: &ConditionSnapshot,
) -> Result<Option<ReconsiderationSuggestion>, DecapodError> {
    let entry = knowledge::get_knowledge(store, entry_id)?
        .ok_or_else(|| DecapodError::NotFound(format!("knowledge entry '{entry_id}' not found")))?;
    let mut changed = Vec::new();
    if recorded_conditions.toolchain_version != current_conditions.toolchain_version {
        changed.push(format!(
            "toolchain:{}->{}",
            recorded_conditions.toolchain_version, current_conditions.toolchain_version
        ));
    }
    if recorded_conditions.dependency_digest != current_conditions.dependency_digest {
        changed.push(format!(
            "dependencies:{}->{}",
            recorded_conditions.dependency_digest, current_conditions.dependency_digest
        ));
    }
    if recorded_conditions.repo_revision != current_conditions.repo_revision {
        changed.push(format!(
            "revision:{}->{}",
            recorded_conditions.repo_revision, current_conditions.repo_revision
        ));
    }
    if changed.is_empty() {
        return Ok(None);
    }
    Ok(Some(ReconsiderationSuggestion {
        entry_id: entry.id,
        suggest_revisit: true,
        auto_invalidated: false,
        original_status_preserved: entry.status,
        changed_dimensions: changed.clone(),
        rationale: format!(
            "Conditions changed ({}); suggest revisiting prior failed strategy with fresh verification without auto-invalidating historical record.",
            changed.join(", ")
        ),
    }))
}

// ============================================================================
// 5. Exact-Content, Scope, Policy & Freshness Promotion Binding
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromotionBindingRequest {
    pub source_entry_id: String,
    pub expected_content_sha256: String,
    pub expected_scope: String,
    pub expected_policy_version: String,
    pub current_policy_version: String,
    pub approval_issued_at_epoch_z: String,
    pub max_approval_age_secs: u64,
    pub as_of_epoch_z: String,
    pub evidence_refs: Vec<String>,
    pub approved_by: String,
    pub actor: String,
    pub reason: String,
}

/// Admit a promotion only when human approval is bound to the EXACT content
/// digest, canonical scope, policy version, and freshness window. Rejects stale,
/// drifted, self-approved, or unverified promotions.
pub fn admit_bound_promotion(
    store: &Store,
    req: &PromotionBindingRequest,
) -> Result<KnowledgePromotionEvent, DecapodError> {
    let approver = req.approved_by.trim();
    if approver.is_empty()
        || approver.eq_ignore_ascii_case("auto")
        || approver.eq_ignore_ascii_case("agent")
        || approver.eq_ignore_ascii_case("recurrence")
        || approver == req.actor.trim()
    {
        return Err(DecapodError::ValidationError(
            "PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED: promotion requires distinct explicit human approval"
                .into(),
        ));
    }
    if req.evidence_refs.is_empty() {
        return Err(DecapodError::ValidationError(
            "PROMOTION_EVIDENCE_REQUIRED: separate evidence_refs are required".into(),
        ));
    }
    if req.expected_policy_version != req.current_policy_version {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_POLICY_DRIFT: approval bound to policy '{}' but current policy is '{}'",
            req.expected_policy_version, req.current_policy_version
        )));
    }
    let issued = knowledge::parse_exact_timestamp(&req.approval_issued_at_epoch_z)?;
    let as_of = knowledge::parse_exact_timestamp(&req.as_of_epoch_z)?;
    if as_of < issued || (as_of - issued) as u64 > req.max_approval_age_secs {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_EXPIRED: approval issued at {} exceeds freshness window {}s at {}",
            req.approval_issued_at_epoch_z, req.max_approval_age_secs, req.as_of_epoch_z
        )));
    }

    let entry = knowledge::get_knowledge(store, &req.source_entry_id)?.ok_or_else(|| {
        DecapodError::NotFound(format!(
            "source knowledge entry '{}' not found",
            req.source_entry_id
        ))
    })?;
    if entry.status != "active" {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_ENTRY_INACTIVE: entry '{}' has status '{}'",
            req.source_entry_id, entry.status
        )));
    }
    let actual_content_sha256 = format!("sha256:{:x}", Sha256::digest(entry.content.as_bytes()));
    if actual_content_sha256 != req.expected_content_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_CONTENT_DRIFT: approval bound to '{}' but current content is '{}'",
            req.expected_content_sha256, actual_content_sha256
        )));
    }

    // Verify exact scope binding from SQLite.
    let db_path = knowledge::knowledge_db_path(&store.root);
    let actual_scope: String = crate::core::broker::DbBroker::new(&store.root).with_conn(
        &db_path,
        "decapod",
        None,
        "knowledge.promotion.scope_check",
        |conn| {
            conn.query_row(
                "SELECT scope FROM knowledge WHERE id = ?1",
                crate::core::db::params![&req.source_entry_id],
                |r| r.get(0),
            )
            .map_err(DecapodError::StorageError)
        },
    )?;
    if actual_scope.trim().to_ascii_lowercase() != req.expected_scope.trim().to_ascii_lowercase() {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_SCOPE_DRIFT: approval bound to scope '{}' but entry scope is '{}'",
            req.expected_scope, actual_scope
        )));
    }

    knowledge::record_promotion_event(
        store,
        KnowledgePromotionEventInput {
            source_entry_id: &req.source_entry_id,
            evidence_refs: &req.evidence_refs,
            approved_by: approver,
            actor: &req.actor,
            reason: &req.reason,
        },
    )
}

// ============================================================================
// 6. Cross-Host Discovery, Diagnosis & Reversible Repair
// ============================================================================

const MANAGED_START: &str = "<!-- decapod-ambient-integration:start -->";
const MANAGED_END: &str = "<!-- decapod-ambient-integration:end -->";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum HostIntegrationTarget {
    ClaudeCode,
    Codex,
    GeminiCli,
    Cursor,
    GenericAgentsMd,
}

impl HostIntegrationTarget {
    pub fn default_rel_path(self) -> &'static str {
        match self {
            Self::ClaudeCode => "CLAUDE.md",
            Self::Codex => "CODEX.md",
            Self::GeminiCli => "GEMINI.md",
            Self::Cursor => ".cursorrules",
            Self::GenericAgentsMd => "AGENTS.md",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HostIntegrationStatus {
    Healthy,
    NeedsRepair { reason: String },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostDiagnostic {
    pub target: HostIntegrationTarget,
    pub path: PathBuf,
    pub status: HostIntegrationStatus,
    pub offline_capable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostRepairReceipt {
    pub target: HostIntegrationTarget,
    pub path: PathBuf,
    pub backup_path: PathBuf,
    pub pre_repair_sha256: String,
    pub post_repair_sha256: String,
    pub existed_before: bool,
}

/// Discover and diagnose host integration entrypoints honestly without failing
/// when a host is unavailable or offline.
pub fn diagnose_host_integrations(
    repo_root: &Path,
    targets: &[HostIntegrationTarget],
    unavailable_hosts: &BTreeSet<HostIntegrationTarget>,
) -> Vec<HostDiagnostic> {
    targets
        .iter()
        .map(|&target| {
            let path = repo_root.join(target.default_rel_path());
            if unavailable_hosts.contains(&target) {
                return HostDiagnostic {
                    target,
                    path,
                    status: HostIntegrationStatus::Unavailable {
                        reason: "host runtime unavailable or not installed; reported honestly"
                            .to_string(),
                    },
                    offline_capable: true,
                };
            }
            let status = match fs::read_to_string(&path) {
                Ok(content) if content.contains(MANAGED_START) && content.contains(MANAGED_END) => {
                    HostIntegrationStatus::Healthy
                }
                Ok(_) => HostIntegrationStatus::NeedsRepair {
                    reason: "managed ambient integration block missing".to_string(),
                },
                Err(_) => HostIntegrationStatus::NeedsRepair {
                    reason: "host entrypoint file absent".to_string(),
                },
            };
            HostDiagnostic {
                target,
                path,
                status,
                offline_capable: true,
            }
        })
        .collect()
}

/// Apply a reversible host integration repair that preserves all custom user
/// instructions and unrelated configuration verbatim.
pub fn repair_host_integration(
    repo_root: &Path,
    backup_dir: &Path,
    target: HostIntegrationTarget,
    managed_snippet: &str,
) -> Result<HostRepairReceipt, DecapodError> {
    let path = repo_root.join(target.default_rel_path());
    fs::create_dir_all(backup_dir).map_err(DecapodError::IoError)?;
    let existed_before = path.exists();
    let original = if existed_before {
        fs::read_to_string(&path).map_err(DecapodError::IoError)?
    } else {
        String::new()
    };
    let pre_repair_sha256 = format!("sha256:{:x}", Sha256::digest(original.as_bytes()));
    let backup_path = backup_dir.join(format!(
        "{}.bak",
        target.default_rel_path().replace('/', "_")
    ));
    fs::write(&backup_path, original.as_bytes()).map_err(DecapodError::IoError)?;

    let block = format!("{MANAGED_START}\n{}\n{MANAGED_END}", managed_snippet.trim());
    let updated =
        if let (Some(s), Some(e)) = (original.find(MANAGED_START), original.find(MANAGED_END)) {
            let end_idx = e + MANAGED_END.len();
            format!("{}{}{}", &original[..s], block, &original[end_idx..])
        } else if original.is_empty() {
            format!("{block}\n")
        } else {
            format!("{}\n\n{block}\n", original.trim_end())
        };
    let post_repair_sha256 = format!("sha256:{:x}", Sha256::digest(updated.as_bytes()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    fs::write(&path, updated.as_bytes()).map_err(DecapodError::IoError)?;

    Ok(HostRepairReceipt {
        target,
        path,
        backup_path,
        pre_repair_sha256,
        post_repair_sha256,
        existed_before,
    })
}

/// Reversibly restore a host entrypoint to its exact pre-repair bytes.
pub fn revert_host_integration(receipt: &HostRepairReceipt) -> Result<(), DecapodError> {
    if !receipt.existed_before {
        if receipt.path.exists() {
            fs::remove_file(&receipt.path).map_err(DecapodError::IoError)?;
        }
        return Ok(());
    }
    let backup_bytes = fs::read(&receipt.backup_path).map_err(DecapodError::IoError)?;
    let actual_sha = format!("sha256:{:x}", Sha256::digest(&backup_bytes));
    if actual_sha != receipt.pre_repair_sha256 {
        return Err(DecapodError::ValidationError(
            "HOST_REPAIR_BACKUP_CORRUPTED: backup checksum mismatch".into(),
        ));
    }
    fs::write(&receipt.path, backup_bytes).map_err(DecapodError::IoError)?;
    Ok(())
}
