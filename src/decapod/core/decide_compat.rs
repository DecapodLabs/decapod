//! Minimal read-only historical decision provenance reader shim (#2766).
//!
//! Preserves offline verification, observability projections, source-provenance
//! tracing, and portable handoff bundle replay for historical `decisions` and
//! `lesson.regression_task.linked` rows in the slim kernel without compiling the
//! full interactive `decide` decision-tree plugin.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AdoptedDecisionStatus {
    Active,
    Superseded,
    Revoked,
    ReviewRequired,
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
    pub effective_status: AdoptedDecisionStatus,
    pub account: AdoptedDecisionAccount,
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
    let mut superseded_by: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut parsed: Vec<(DecisionRow, AdoptedDecisionAccount)> = Vec::new();
    for d in rows {
        if let Some(acc) = parse_adopted_decision_rationale(&d.rationale) {
            if let Some(ref prev_id) = acc.supersedes_decision_id {
                superseded_by.insert(
                    prev_id.clone(),
                    (d.id.clone(), acc.decision_version.clone()),
                );
            }
            parsed.push((d, acc));
        }
    }

    parsed
        .into_iter()
        .filter(|(_, acc)| scope_filter.is_none_or(|s| acc.scope == s))
        .map(|(d, acc)| {
            let sup = superseded_by.get(&d.id).cloned();
            let effective_status = if sup.is_some() {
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
