//! Minimal read-only historical decision provenance reader shim (#2766).
//!
//! Preserves offline verification, observability projections, source-provenance
//! tracing, and portable handoff bundle replay for historical `decisions` and
//! `lesson.regression_task.linked` rows in the slim kernel without compiling the
//! full interactive `decide` decision-tree plugin.

use crate::core::error;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod governed_lineage;
pub use governed_lineage::*;

pub const MATERIAL_DECISION_SCHEMA_VERSION: &str = "decapod.material-decision.v1";
pub const MATERIAL_DECISION_MARKER: &str = "<!-- decapod:material-decision:v1 -->\n";
pub const MAX_MATERIAL_DECISION_BYTES: usize = 3_584;

pub const ADOPTED_DECISION_SCHEMA_VERSION: &str = "decapod.adopted-decision.v1";
pub const ADOPTED_DECISION_MARKER: &str = "<!-- decapod:adopted-decision:v1 -->\n";
pub const MAX_ADOPTED_DECISION_BYTES: usize = 8_192;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionRow {
    pub id: String,
    pub session_id: String,
    pub question_id: String,
    pub tree_id: String,
    pub question_text: String,
    pub chosen_value: String,
    pub chosen_label: String,
    pub rationale: String,
    pub user_note: String,
    pub federation_node_id: Option<String>,
    pub created_at: String,
    pub actor: String,
}

/// Explicit epistemic provenance for a delegated decision or assumption (#2053).
/// Never collapses `inferred` or `unknown` into `observed`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionProvenanceClass {
    Observed,
    Inferred,
    Unknown,
}

/// Actual disposition of a material delegated choice (#2053).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaterialDecisionDisposition {
    Accepted,
    BoundedReversibleAlternative,
    Superseded,
    Abandoned,
    DeferredProposal,
}

/// Explicit assumption carried across agent handoffs until verified or refuted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionAssumption {
    pub statement: String,
    pub provenance_class: DecisionProvenanceClass,
    pub verified: bool,
    pub falsifier: String,
}

/// Structured rejected alternative recorded inside an ADR / material decision (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectedAlternative {
    pub option: String,
    pub reason_rejected: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falsifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisit_trigger: Option<String>,
}

/// Closed-loop binding from an institutional lesson / postmortem to a regression task (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonRegressionBinding {
    pub lesson_id: String,
    pub lesson_summary: String,
    pub regression_task_id: String,
    pub status: String,
    pub actor: String,
    pub created_at: String,
}

/// Structured material decision payload persisted inside `decisions.rationale`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionAccount {
    pub schema_version: String,
    pub concise_rationale: String,
    pub alternatives_considered: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_alternatives: Vec<RejectedAlternative>,
    pub provenance_class: DecisionProvenanceClass,
    pub falsifier_or_evidence: String,
    pub disposition: MaterialDecisionDisposition,
    pub within_accepted_scope: bool,
    pub reversible_within_accepted_scope: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default)]
    pub assumptions: Vec<DecisionAssumption>,
    #[serde(default)]
    pub predicted_followups: Vec<String>,
    pub followups_are_proposals_only: bool,
}

/// One materialized decision record paired with its parsed structured accounting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionRecord {
    pub decision_id: String,
    pub session_id: String,
    pub question_id: String,
    pub chosen_value: String,
    pub actor: String,
    pub created_at: String,
    pub superseded_by: Option<String>,
    pub effective_disposition: MaterialDecisionDisposition,
    pub account: MaterialDecisionAccount,
}

/// Upstream visibility policy for a repository-adopted decision (#2494).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamVisibilityPolicy {
    #[default]
    PinnedLocal,
    RevalidationRequiredOnVisibilityLoss,
}

/// Lifecycle status of an authorized repository-adopted decision (#2494).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AdoptedDecisionStatus {
    #[default]
    Active,
    Superseded,
    Revoked,
    ReviewRequired,
    /// Explicitly retired with no replacement rule (#2494 A->B->A extension, #2725).
    Retired,
}

/// Optional governed adoption, reversal, and archival metadata carried inside
/// `AdoptedDecisionAccount` (stored in the existing `decisions` table — zero second store).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionGovernanceMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorizing_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_reserved_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permitted_evidence_refs: Vec<String>,
    #[serde(default)]
    pub archived_payload_removed: bool,
}

/// Strictly advisory reference to a local document or external search result (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorySourceRef {
    pub source_namespace: String,
    pub stable_id: String,
    pub observation_granularity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_version_or_digest: Option<String>,
    pub observed_digest: String,
    pub scope: String,
    pub observed_at: String,
    pub authority_class: String,
    #[serde(default)]
    pub partial_observation: bool,
    #[serde(default)]
    pub version_missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Structured repository-adopted decision payload stored inside `decisions.rationale` (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionAccount {
    pub schema_version: String,
    pub repo_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub status: AdoptedDecisionStatus,
    pub effective_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_version: Option<String>,
    pub issuer_principal: String,
    pub authority_domain: String,
    pub criterion_summary: String,
    #[serde(default)]
    pub visibility_policy: UpstreamVisibilityPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_source: Option<AdvisorySourceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_meta: Option<AdoptedDecisionGovernanceMeta>,
}

/// Materialized adopted decision record paired with repository-wide supersession state (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionRecord {
    pub record_id: String,
    pub session_id: String,
    pub question_id: String,
    pub chosen_value: String,
    pub actor: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by_children: Vec<String>,
    pub effective_status: AdoptedDecisionStatus,
    pub account: AdoptedDecisionAccount,
}

/// Independent check execution observation under a specific adopted decision version (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionCheckObservationEvent {
    pub observation_id: String,
    pub check_id: String,
    pub proof_id: String,
    pub obligation_id: String,
    pub decision_record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    pub passed: bool,
    #[serde(default)]
    pub mismatch_details: Vec<String>,
    pub observation_digest: String,
    pub verdict_hash: String,
    pub evidence_ref: String,
    pub observed_at: String,
}

/// Compute the canonical SHA-256 identity digest for an adopted decision version (#2494).
pub fn compute_adopted_decision_digest(
    repo_id: &str,
    decision_id: &str,
    decision_version: &str,
    scope: &str,
    criterion_summary: &str,
) -> String {
    let payload = format!(
        "adopted-decision:v1\nrepo={}\nid={}\nversion={}\nscope={}\ncriterion={}",
        repo_id.trim(),
        decision_id.trim(),
        decision_version.trim(),
        scope.trim(),
        criterion_summary.trim()
    );
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

fn validate_advisory_source_ref(source: &AdvisorySourceRef) -> Result<(), error::DecapodError> {
    if source.authority_class.trim() != "advisory" {
        return Err(error::DecapodError::ValidationError(format!(
            "ADVISORY_SOURCE_AUTHORITY_DENIED: external/document sources must have authority_class='advisory', got '{}'",
            source.authority_class
        )));
    }
    if source.source_namespace.trim().is_empty()
        || source.stable_id.trim().is_empty()
        || source.observation_granularity.trim().is_empty()
        || source.observed_digest.trim().is_empty()
        || source.scope.trim().is_empty()
        || source.observed_at.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "ADVISORY_SOURCE_FIELDS_REQUIRED: source_namespace, stable_id, observation_granularity, observed_digest, scope, and observed_at are required".into(),
        ));
    }
    Ok(())
}

pub fn validate_adopted_decision_account(
    account: &AdoptedDecisionAccount,
) -> Result<String, error::DecapodError> {
    if account.schema_version != ADOPTED_DECISION_SCHEMA_VERSION {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_SCHEMA_UNSUPPORTED: expected '{ADOPTED_DECISION_SCHEMA_VERSION}', got '{}'",
            account.schema_version
        )));
    }
    if account.repo_id.trim().is_empty()
        || account.decision_id.trim().is_empty()
        || account.decision_version.trim().is_empty()
        || account.scope.trim().is_empty()
        || account.effective_at.trim().is_empty()
        || account.issuer_principal.trim().is_empty()
        || account.authority_domain.trim().is_empty()
        || account.criterion_summary.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "ADOPTED_DECISION_FIELDS_REQUIRED: repo_id, decision_id, decision_version, scope, effective_at, issuer_principal, authority_domain, and criterion_summary are required".into(),
        ));
    }
    let expected_digest = compute_adopted_decision_digest(
        &account.repo_id,
        &account.decision_id,
        &account.decision_version,
        &account.scope,
        &account.criterion_summary,
    );
    if account.decision_digest != expected_digest {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_DIGEST_MISMATCH: expected '{expected_digest}', got '{}'",
            account.decision_digest
        )));
    }
    if let Some(ref src) = account.advisory_source {
        validate_advisory_source_ref(src)?;
    }
    let serialized = serde_json::to_string(account).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize adopted decision: {e}"))
    })?;
    if serialized.len() > MAX_ADOPTED_DECISION_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_BUDGET_EXCEEDED: serialized payload ({} bytes) exceeds {} byte limit",
            serialized.len(),
            MAX_ADOPTED_DECISION_BYTES
        )));
    }
    Ok(format!("{ADOPTED_DECISION_MARKER}{serialized}"))
}

/// Persist an adopted decision record to `SidecarStateRepo` Plane 2 `ControlPlane`
/// (`adopted_decisions` stream) for local sidecar repositories operating without legacy SQLite (#2737).
pub fn record_adopted_decision_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    session_id: &str,
    actor: &str,
    account: &AdoptedDecisionAccount,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
    let _ = validate_adopted_decision_account(account)?;
    let record_id = format!("DD_{}", crate::core::ulid::new_ulid());
    let now = crate::core::time::now_epoch_z();
    let rec = AdoptedDecisionRecord {
        record_id: record_id.clone(),
        session_id: session_id.to_string(),
        question_id: account.decision_id.clone(),
        chosen_value: account.decision_version.clone(),
        actor: actor.to_string(),
        created_at: now,
        superseded_by_record_id: None,
        superseded_by_version: None,
        superseded_by_children: Vec::new(),
        effective_status: account.status,
        account: account.clone(),
    };
    let payload_json = serde_json::to_string(&rec).map_err(|e| {
        error::DecapodError::ValidationError(format!("serialize sidecar adopted decision: {e}"))
    })?;
    let audit = GovernanceAuditRecord {
        stream: "adopted_decisions".to_string(),
        event_id: format!("ev_sad_{}", crate::core::ulid::new_ulid()),
        actor: actor.to_string(),
        op: "decision.adopted".to_string(),
        subject_id: Some(record_id),
        recorded_at_secs: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        payload_json,
        metadata: BTreeMap::new(),
    };
    let _ = sidecar.append_control_record(&audit)?;
    Ok(rec)
}

/// Strictly read-only read of adopted decision records from `SidecarStateRepo` Plane 2
/// (`adopted_decisions` stream) with zero SQLite fallback (#2737).
pub fn read_adopted_decisions_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    scope_filter: Option<&str>,
) -> Result<Vec<AdoptedDecisionRecord>, error::DecapodError> {
    use crate::core::state_backend::AuditDatasetLog;
    let raw = sidecar.list_control_records("adopted_decisions", 512)?;
    let mut parsed: Vec<AdoptedDecisionRecord> = Vec::new();
    let mut children_by_prev: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for entry in raw {
        if let Ok(rec) = serde_json::from_str::<AdoptedDecisionRecord>(&entry.payload_json) {
            if let Some(ref prev_id) = rec.account.supersedes_decision_id {
                children_by_prev
                    .entry(prev_id.clone())
                    .or_default()
                    .push((rec.record_id.clone(), rec.account.decision_version.clone()));
            }
            parsed.push(rec);
        }
    }
    Ok(parsed
        .into_iter()
        .filter(|r| scope_filter.is_none_or(|s| r.account.scope == s))
        .map(|mut r| {
            let children = children_by_prev
                .get(&r.record_id)
                .cloned()
                .unwrap_or_default();
            let single_sup = (children.len() == 1).then(|| children[0].clone());
            r.superseded_by_record_id = single_sup.as_ref().map(|(id, _)| id.clone());
            r.superseded_by_version = single_sup.map(|(_, ver)| ver);
            r.superseded_by_children = children.into_iter().map(|(id, _)| id).collect();
            if !r.superseded_by_children.is_empty() {
                r.effective_status = AdoptedDecisionStatus::Superseded;
            }
            r
        })
        .collect())
}

/// Persist an independent check observation to `SidecarStateRepo` Plane 2 (`decision_checks` stream)
/// for local sidecar repositories without legacy SQLite (#2737).
pub fn record_decision_check_observation_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    observation: &DecisionCheckObservationEvent,
    actor: &str,
) -> Result<String, error::DecapodError> {
    use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
    let event_id = format!("ev_sdco_{}", crate::core::ulid::new_ulid());
    let payload_json = serde_json::to_string(observation).map_err(|e| {
        error::DecapodError::ValidationError(format!("serialize sidecar check observation: {e}"))
    })?;
    let audit = GovernanceAuditRecord {
        stream: "decision_checks".to_string(),
        event_id: event_id.clone(),
        actor: actor.to_string(),
        op: "decision.check.observed".to_string(),
        subject_id: Some(observation.decision_record_id.clone()),
        recorded_at_secs: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        payload_json,
        metadata: BTreeMap::new(),
    };
    let _ = sidecar.append_control_record(&audit)?;
    Ok(event_id)
}

/// Strictly read-only read of check observations from `SidecarStateRepo` Plane 2 (`decision_checks`).
pub fn read_decision_check_observations_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
) -> Result<Vec<(String, DecisionCheckObservationEvent)>, error::DecapodError> {
    use crate::core::state_backend::AuditDatasetLog;
    let raw = sidecar.list_control_records("decision_checks", 2048)?;
    let mut out = Vec::new();
    for entry in raw {
        if let Ok(obs) = serde_json::from_str::<DecisionCheckObservationEvent>(&entry.payload_json)
        {
            out.push((entry.event_id, obs));
        }
    }
    Ok(out)
}

pub fn parse_adopted_decision_rationale(rationale: &str) -> Option<AdoptedDecisionAccount> {
    let raw = rationale.strip_prefix(ADOPTED_DECISION_MARKER)?;
    serde_json::from_str::<AdoptedDecisionAccount>(raw).ok()
}

pub fn parse_material_decision_rationale(rationale: &str) -> Option<MaterialDecisionAccount> {
    let raw = rationale.strip_prefix(MATERIAL_DECISION_MARKER)?;
    serde_json::from_str::<MaterialDecisionAccount>(raw).ok()
}

fn read_decision_rows_readonly(conn: &crate::core::db::Connection) -> Vec<DecisionRow> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decisions' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label,
                COALESCE(rationale, ''), COALESCE(user_note, ''), federation_node_id, created_at, actor
         FROM decisions ORDER BY created_at ASC, id ASC LIMIT 512",
    ) else {
        return Vec::new();
    };
    stmt.query_map([], |row| {
        Ok(DecisionRow {
            id: row.get(0)?,
            session_id: row.get(1)?,
            question_id: row.get(2)?,
            tree_id: row.get(3)?,
            question_text: row.get(4)?,
            chosen_value: row.get(5)?,
            chosen_label: row.get(6)?,
            rationale: row.get(7)?,
            user_note: row.get(8)?,
            federation_node_id: row.get(9)?,
            created_at: row.get(10)?,
            actor: row.get(11)?,
        })
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

/// Strictly read-only reconstruction of repository-adopted decisions across all sessions
/// from an open `PRAGMA query_only = ON` SQLite snapshot (#2494, #2766).
pub fn read_adopted_decisions_readonly(
    conn: &crate::core::db::Connection,
    scope_filter: Option<&str>,
) -> Vec<AdoptedDecisionRecord> {
    let rows = read_decision_rows_readonly(conn);
    let mut children_by_prev: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut parsed: Vec<(DecisionRow, AdoptedDecisionAccount)> = Vec::new();
    for d in rows {
        if let Some(acc) = parse_adopted_decision_rationale(&d.rationale) {
            if let Some(ref prev_id) = acc.supersedes_decision_id {
                children_by_prev
                    .entry(prev_id.clone())
                    .or_default()
                    .push((d.id.clone(), acc.decision_version.clone()));
            }
            parsed.push((d, acc));
        }
    }

    parsed
        .into_iter()
        .filter(|(_, acc)| scope_filter.is_none_or(|s| acc.scope == s))
        .map(|(d, acc)| {
            let children = children_by_prev.get(&d.id).cloned().unwrap_or_default();
            let sup = (children.len() == 1).then(|| children[0].clone());
            let superseded_by_children: Vec<String> =
                children.into_iter().map(|(id, _)| id).collect();
            let effective_status = if !superseded_by_children.is_empty() {
                AdoptedDecisionStatus::Superseded
            } else {
                acc.status
            };
            AdoptedDecisionRecord {
                record_id: d.id,
                session_id: d.session_id,
                question_id: d.question_id,
                chosen_value: d.chosen_value,
                actor: d.actor,
                created_at: d.created_at,
                superseded_by_record_id: sup.as_ref().map(|(id, _)| id.clone()),
                superseded_by_version: sup.map(|(_, ver)| ver),
                superseded_by_children,
                effective_status,
                account: acc,
            }
        })
        .collect()
}

/// Strictly read-only reconstruction of material decisions and rejected ADR
/// alternatives from an open `PRAGMA query_only = ON` SQLite snapshot (#2447, #2766).
pub fn read_material_decisions_readonly(
    conn: &crate::core::db::Connection,
    session_id: Option<&str>,
) -> Vec<MaterialDecisionRecord> {
    let rows = read_decision_rows_readonly(conn);
    let mut superseded_by = BTreeMap::<String, String>::new();
    let mut parsed = Vec::new();
    for d in rows {
        if let Some(acc) = parse_material_decision_rationale(&d.rationale) {
            if let Some(prev) = &acc.supersedes_decision_id {
                superseded_by.insert(prev.clone(), d.id.clone());
            }
            parsed.push((d, acc));
        }
    }
    parsed
        .into_iter()
        .filter(|(d, _)| session_id.is_none_or(|sid| d.session_id == sid))
        .map(|(d, acc)| {
            let sup = superseded_by.get(&d.id).cloned();
            let eff = if sup.is_some() {
                MaterialDecisionDisposition::Superseded
            } else {
                acc.disposition
            };
            MaterialDecisionRecord {
                decision_id: d.id,
                session_id: d.session_id,
                question_id: d.question_id,
                chosen_value: d.chosen_value,
                actor: d.actor,
                created_at: d.created_at,
                superseded_by: sup,
                effective_disposition: eff,
                account: acc,
            }
        })
        .collect()
}

/// Strictly read-only reader for `lesson -> regression_task` loop-closure bindings (#2447, #2766).
pub fn read_lesson_regression_bindings_readonly(
    conn: &crate::core::db::Connection,
) -> Vec<LessonRegressionBinding> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'events' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT payload, ts, actor FROM events WHERE event_type = 'lesson.regression_task.linked' ORDER BY seq ASC LIMIT 128",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (payload_str, ts, actor) in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload_str) {
            let lesson_id = v
                .get("lesson_id")
                .or_else(|| v.pointer("/payload/lesson_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let lesson_summary = v
                .get("lesson_summary")
                .or_else(|| v.pointer("/payload/lesson_summary"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let regression_task_id = v
                .get("regression_task_id")
                .or_else(|| v.pointer("/payload/regression_task_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let status = v
                .get("status")
                .or_else(|| v.pointer("/payload/status"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("linked")
                .to_string();
            if !lesson_id.is_empty() && !regression_task_id.is_empty() {
                out.push(LessonRegressionBinding {
                    lesson_id,
                    lesson_summary,
                    regression_task_id,
                    status,
                    actor,
                    created_at: ts,
                });
            }
        }
    }
    out
}
