//! Production ambient learning, epistemic authority, temporal/dependency
//! evaluation, and tiny-budget pre-ranking resolution over `<repo>/.decapod/memoria/`
//! (`DecapodLabs/decapod#2625`, `#2626`).
//!
//! ## Let the Agent Work (LTAW) Deletion Record
//! - Deleted redundant host-file repair machinery (`diagnose_host_integrations`,
//!   `repair_host_integration`, `revert_host_integration`) — entrypoint generation and
//!   user-edit preservation belong solely to `core/assets.rs` + `core/scaffold.rs` +
//!   `core/entrypoint_integrity.rs`.
//! - Deleted synthetic session signal-policing wrapper (`detect_ambient_signals`,
//!   `AmbientSignalReport`) — agents reason directly from resolved evidence and
//!   reconsideration flags without scripted coaching heuristics.

use crate::core::error::DecapodError;
use crate::core::store::{Store, StoreKind};
use crate::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, KnowledgePromotionEvent,
    KnowledgePromotionEventInput,
};
use crate::plugins::memoria_bridge::{
    self, EpistemicClass, KnowledgeSemanticMeta, MemoriaKnowledgeRecord, RepoMemoriaStore,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const AMBIENT_LEARNING_SCHEMA_VERSION: &str = "decapod.ambient-learning.v2";

/// Non-authoritative marker on every retrieved ambient knowledge item.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetrievedDataTreatment {
    UntrustedDataNotAuthority,
}

/// Request for bounded ambient knowledge resolution at startup, orientation, task claim,
/// or context capsule assembly (#2625 / #2626).
#[derive(Debug, Clone, Default)]
pub struct AmbientResolveRequest<'a> {
    pub query: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub target_scopes: Vec<String>,
    /// Scopes the current caller is authorized to read (empty = standard repo/root scopes only;
    /// restricted scopes are ALWAYS excluded unless explicitly authorized).
    pub authorized_scopes: Vec<String>,
    /// Point-in-time historical query boundary (`<epoch>Z`). Present access controls still apply.
    pub as_of: Option<&'a str>,
    /// Current source revision for dependency/freshness reconsideration flagging.
    pub current_source_revision: Option<&'a str>,
    /// Current active dependency versions/conditions (e.g. `"rust=1.100"`, `"dactyl=0.29"`).
    pub current_dependencies: Vec<String>,
    /// Maximum serialized byte budget for the returned `AmbientKnowledgePacket`.
    pub max_bytes: usize,
    /// Opt-out flag (also honors `DECAPOD_MEMORIA_OPT_OUT=1`).
    pub opt_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReconsiderationFlag {
    pub reason: String,
    pub recorded_value: String,
    pub current_value: String,
    pub auto_invalidated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependencyStatus {
    pub dependency_stale: bool,
    pub stale_or_revoked_upstream_ids: Vec<String>,
    pub missing_upstream_ids: Vec<String>,
    pub cycle_detected: bool,
    pub visited_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientKnowledgeItem {
    pub id: String,
    pub revision_id: String,
    pub title: String,
    pub content: String,
    pub scope: String,
    pub excluded_scopes: Vec<String>,
    pub epistemic_class: EpistemicClass,
    pub status: String,
    pub provenance: String,
    pub proof_ref: Option<String>,
    pub source_revision: Option<String>,
    pub event_time: Option<String>,
    pub recorded_at: String,
    pub decision_effective_at: Option<String>,
    pub decision_revoked_at: Option<String>,
    pub expires_ts: Option<String>,
    pub why_resurfaced: String,
    pub treatment: RetrievedDataTreatment,
    pub non_authoritative_data: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_alternatives: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reconsider_if: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reconsideration_flags: Vec<ReconsiderationFlag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_status: Option<DependencyStatus>,
}

/// Bounded omission diagnostic. NEVER includes unauthorized/restricted item IDs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundedOmissionDiagnostic {
    pub reason: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmbientKnowledgePacket {
    pub schema_version: String,
    /// `advisory_knowledge_selected` | `unresolved_conflict` | `abstained_tiny_budget`
    /// | `no_relevant_advisory_knowledge` | `opted_out` | `tooling_unavailable` | `store_uninitialized`
    pub status: String,
    pub backend: String,
    pub items: Vec<AmbientKnowledgeItem>,
    /// Conflicting eligible entry ID pairs detected BEFORE budget truncation.
    pub conflicts: Vec<Vec<String>>,
    /// Bounded omission diagnostics (zero unauthorized/hidden IDs).
    pub omissions: Vec<BoundedOmissionDiagnostic>,
    pub abstained: bool,
    pub serialized_bytes: usize,
    pub recovery_hint: Option<String>,
}

/// Evaluate dependency invalidation and cycle-bounded traversal for an entry without
/// rewriting history (#2626).
pub fn evaluate_dependency_graph(
    entry_id: &str,
    entries: &BTreeMap<String, MemoriaKnowledgeRecord>,
    revoked_ids: &BTreeMap<String, (String, String, String, bool)>,
    max_hops: usize,
) -> DependencyStatus {
    let mut visited = BTreeSet::new();
    let mut stack = vec![(entry_id.to_string(), 0usize)];
    let mut stale_or_revoked = Vec::new();
    let mut missing = Vec::new();
    let mut cycle_detected = false;

    while let Some((curr, depth)) = stack.pop() {
        if !visited.insert(curr.clone()) {
            cycle_detected = true;
            continue;
        }
        if depth >= max_hops {
            continue;
        }
        let Some(rec) = entries.get(&curr) else {
            if curr != entry_id {
                missing.push(curr);
            }
            continue;
        };
        if let Some(ref sem) = rec.semantic {
            for dep_id in &sem.depends_on_ids {
                if visited.contains(dep_id) {
                    cycle_detected = true;
                    continue;
                }
                match entries.get(dep_id) {
                    None => missing.push(dep_id.clone()),
                    Some(dep_rec) => {
                        if revoked_ids.contains_key(dep_id)
                            || matches!(
                                dep_rec.status.as_str(),
                                "deprecated" | "superseded" | "stale" | "rejected"
                            )
                        {
                            stale_or_revoked.push(dep_id.clone());
                        }
                        stack.push((dep_id.clone(), depth + 1));
                    }
                }
            }
        }
    }

    stale_or_revoked.sort();
    stale_or_revoked.dedup();
    missing.sort();
    missing.dedup();

    DependencyStatus {
        dependency_stale: !stale_or_revoked.is_empty() || !missing.is_empty(),
        stale_or_revoked_upstream_ids: stale_or_revoked,
        missing_upstream_ids: missing,
        cycle_detected,
        visited_count: visited.len(),
    }
}

fn scope_matches_any(scope: &str, target_scopes: &[String]) -> bool {
    if scope == "root" || scope == "repo" {
        return true;
    }
    if target_scopes.is_empty() {
        return true;
    }
    let norm = scope
        .strip_prefix("path:")
        .unwrap_or(scope)
        .trim_matches('/');
    target_scopes.iter().any(|t| {
        let tn = t.strip_prefix("path:").unwrap_or(t).trim_matches('/');
        tn == norm || tn.starts_with(&format!("{norm}/")) || norm.starts_with(&format!("{tn}/"))
    })
}

fn is_scope_excluded(excluded_scopes: &[String], target_scopes: &[String]) -> bool {
    if excluded_scopes.is_empty() || target_scopes.is_empty() {
        return false;
    }
    for ex in excluded_scopes {
        let ex_norm = ex.strip_prefix("path:").unwrap_or(ex).trim_matches('/');
        if ex_norm.is_empty() {
            continue;
        }
        for t in target_scopes {
            let tn = t.strip_prefix("path:").unwrap_or(t).trim_matches('/');
            if tn == ex_norm || tn.starts_with(&format!("{ex_norm}/")) {
                return true;
            }
        }
    }
    false
}

fn parse_epoch_opt(ts: Option<&str>) -> Option<i64> {
    ts.and_then(|s| knowledge::parse_exact_timestamp(s).ok())
}

/// Strict pre-ranking ambient resolution over `<repository-root>/.decapod/memoria/` (#2625/#2626).
///
/// Pipeline order (non-negotiable):
/// 1. Opt-out / store / CLI availability check (honest degraded status, zero `~/.memoria` fallback).
/// 2. Pre-ranking authorization & applicability filter (unauthorized/restricted/excluded records
///    dropped BEFORE ranking, counts, or conflict detection — zero hidden ID leaks!).
/// 3. 4-axis temporal, expiry & revocation filter (`as_of` historical reads still honor present
///    access controls and preserve unknown dates).
/// 4. Relevance match & reconsideration / dependency flagging.
/// 5. Pre-truncation eligible conflict detection.
/// 6. Deterministic order-invariant sort `(authority_rank, id)` + tiny-budget graceful packing or
///    explicit abstention with bounded omission diagnostics.
pub fn resolve_ambient_knowledge(
    repo_root: &Path,
    req: &AmbientResolveRequest<'_>,
) -> Result<AmbientKnowledgePacket, DecapodError> {
    if req.opt_out
        || std::env::var("DECAPOD_MEMORIA_OPT_OUT")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
    {
        return Ok(AmbientKnowledgePacket {
            schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
            status: "opted_out".to_string(),
            backend: "none".to_string(),
            items: Vec::new(),
            conflicts: Vec::new(),
            omissions: Vec::new(),
            abstained: false,
            serialized_bytes: 0,
            recovery_hint: Some(
                "Ambient Memoria resolution disabled by opt-out; unset DECAPOD_MEMORIA_OPT_OUT to re-enable."
                    .to_string(),
            ),
        });
    }

    if crate::core::state_runtime::is_state_project(repo_root) {
        return resolve_ambient_knowledge_state(repo_root, req);
    }

    let is_auth = match RepoMemoriaStore::is_authoritative_for_repo(repo_root) {
        Ok(v) => v,
        Err(e) => {
            return Ok(AmbientKnowledgePacket {
                schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
                status: "tooling_unavailable".to_string(),
                backend: "memoria_unavailable".to_string(),
                items: Vec::new(),
                conflicts: Vec::new(),
                omissions: Vec::new(),
                abstained: false,
                serialized_bytes: 0,
                recovery_hint: Some(format!(
                    "Project Memoria store check failed ({e}); no personal store fallback attempted."
                )),
            });
        }
    };

    if !is_auth {
        // Check legacy SQLite fallback via production `resolve_context` when repo hasn't cut over yet.
        let data_root = repo_root.join(".decapod/data");
        if !knowledge::knowledge_db_path(&data_root).is_file() {
            return Ok(AmbientKnowledgePacket {
                schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
                status: "store_uninitialized".to_string(),
                backend: "uninitialized".to_string(),
                items: Vec::new(),
                conflicts: Vec::new(),
                omissions: Vec::new(),
                abstained: false,
                serialized_bytes: 0,
                recovery_hint: Some(
                    "Initialize repository-owned Memoria at .decapod/memoria/ via `decapod init`."
                        .to_string(),
                ),
            });
        }
        let store = Store {
            kind: StoreKind::Repo,
            root: data_root,
        };
        let legacy = knowledge::resolve_context(
            &store,
            repo_root,
            req.query,
            req.task_id,
            &req.target_scopes,
            req.as_of,
        )?;
        let items: Vec<AmbientKnowledgeItem> = legacy
            .records
            .into_iter()
            .map(|r| AmbientKnowledgeItem {
                id: r.id,
                revision_id: r.source_hash,
                title: r.title,
                content: r.excerpt,
                scope: r.scope,
                excluded_scopes: Vec::new(),
                epistemic_class: EpistemicClass::Observation,
                status: r.status,
                provenance: r.provenance.join(","),
                proof_ref: None,
                source_revision: r.temporal.source_revision,
                event_time: r.temporal.event_time,
                recorded_at: r.temporal.recorded_at.unwrap_or_default(),
                decision_effective_at: r.temporal.decision_effective_at,
                decision_revoked_at: r.temporal.decision_revoked_at,
                expires_ts: None,
                why_resurfaced: r.reasons.join("; "),
                treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
                non_authoritative_data: true,
                rationale: None,
                rejected_alternatives: Vec::new(),
                assumptions: Vec::new(),
                reconsider_if: Vec::new(),
                reconsideration_flags: Vec::new(),
                dependency_status: None,
            })
            .collect();
        let mut pkt = AmbientKnowledgePacket {
            schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
            status: legacy.status,
            backend: "legacy_sqlite".to_string(),
            items,
            conflicts: legacy.conflicts,
            omissions: Vec::new(),
            abstained: false,
            serialized_bytes: 0,
            recovery_hint: None,
        };
        pkt.serialized_bytes = serde_json::to_vec(&pkt).map(|b| b.len()).unwrap_or(0);
        return Ok(pkt);
    }

    let memoria = RepoMemoriaStore::open_project(repo_root)?;
    let mat = match memoria.load_for_resolve_context(req.query) {
        Ok(m) => m,
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("MEMORIA_CLI_") {
                return Ok(AmbientKnowledgePacket {
                    schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
                    status: "tooling_unavailable".to_string(),
                    backend: "memoria_cli_unavailable".to_string(),
                    items: Vec::new(),
                    conflicts: Vec::new(),
                    omissions: Vec::new(),
                    abstained: false,
                    serialized_bytes: 0,
                    recovery_hint: Some(msg),
                });
            }
            return Err(e);
        }
    };

    let as_of_epoch = match req.as_of {
        Some(ts) => Some(knowledge::parse_exact_timestamp(ts)?),
        None => None,
    };
    let now_epoch =
        knowledge::parse_exact_timestamp(&crate::core::time::now_epoch_z()).unwrap_or(i64::MAX);
    let eval_epoch = as_of_epoch.unwrap_or(now_epoch);

    let auth_set: BTreeSet<&str> = req.authorized_scopes.iter().map(String::as_str).collect();
    let query_terms: Vec<String> = req
        .query
        .unwrap_or("")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() >= 2)
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let mut omission_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut eligible: Vec<(EpistemicClass, String, AmbientKnowledgeItem, String)> = Vec::new();

    // 1. Pre-ranking authorization, applicability, temporal & revocation filter
    for rec in mat.entries.values() {
        // Present access controls apply even for historical `as_of` queries!
        if rec.is_restricted_for_git() && !auth_set.contains(rec.scope.as_str()) {
            *omission_counts
                .entry("unauthorized_or_restricted".to_string())
                .or_default() += 1;
            continue;
        }
        if !scope_matches_any(&rec.scope, &req.target_scopes) {
            *omission_counts
                .entry("out_of_scope".to_string())
                .or_default() += 1;
            continue;
        }
        let sem = rec.semantic.as_ref();
        let excluded_scopes = sem.map(|s| s.excluded_scopes.clone()).unwrap_or_default();
        if is_scope_excluded(&excluded_scopes, &req.target_scopes) {
            *omission_counts
                .entry("excluded_scope".to_string())
                .or_default() += 1;
            continue;
        }

        // Temporal axis 2: recorded_at (`created_at`) must be <= `as_of` for historical queries
        if let Some(as_of_s) = as_of_epoch
            && let Some(rec_s) = parse_epoch_opt(Some(&rec.created_at))
            && rec_s > as_of_s
        {
            *omission_counts
                .entry("not_yet_recorded_at_as_of".to_string())
                .or_default() += 1;
            continue;
        }

        // Temporal axis 4: decision_effective_at / decision_revoked_at
        let eff_at = sem.and_then(|s| s.decision_effective_at.as_deref());
        if let Some(eff_s) = parse_epoch_opt(eff_at)
            && eff_s > eval_epoch
        {
            *omission_counts
                .entry("not_yet_effective".to_string())
                .or_default() += 1;
            continue;
        }
        let rev_info = mat.revoked_ids.get(&rec.id);
        let rev_at = rev_info.map(|(ts, _, _, _)| ts.as_str());
        let is_revoked_at_eval = match parse_epoch_opt(rev_at) {
            Some(rev_s) => rev_s <= eval_epoch,
            None => rev_info.is_some(),
        };
        if is_revoked_at_eval {
            *omission_counts.entry("revoked".to_string()).or_default() += 1;
            continue;
        }
        if matches!(rec.status.as_str(), "superseded" | "rejected" | "stale")
            || (rec.status == "deprecated" && rev_info.is_none())
        {
            *omission_counts
                .entry(format!("status_{}", rec.status))
                .or_default() += 1;
            continue;
        }
        // TTL expiry check
        if let Some(exp_s) = parse_epoch_opt(rec.expires_ts.as_deref())
            && exp_s <= eval_epoch
        {
            *omission_counts.entry("expired".to_string()).or_default() += 1;
            continue;
        }

        // Relevance match
        let haystack = format!(
            "{} {} {} {}",
            rec.title,
            rec.content,
            sem.and_then(|s| s.symptom.as_deref()).unwrap_or(""),
            rec.scope
        )
        .to_ascii_lowercase();
        if !query_terms.is_empty() && !query_terms.iter().any(|t| haystack.contains(t)) {
            *omission_counts
                .entry("irrelevant_to_query".to_string())
                .or_default() += 1;
            continue;
        }

        // Reconsideration flags when source_revision or dependency_conditions changed
        let mut reconsideration_flags = Vec::new();
        if let (Some(curr_rev), Some(rec_rev)) = (
            req.current_source_revision,
            sem.and_then(|s| s.source_revision.as_deref()),
        ) && curr_rev != rec_rev
        {
            reconsideration_flags.push(ReconsiderationFlag {
                reason: "source_revision_changed".to_string(),
                recorded_value: rec_rev.to_string(),
                current_value: curr_rev.to_string(),
                auto_invalidated: false,
            });
        }
        if let Some(s) = sem
            && !s.dependency_conditions.is_empty()
            && !req.current_dependencies.is_empty()
        {
            let curr_dep_set: BTreeSet<&str> = req
                .current_dependencies
                .iter()
                .map(String::as_str)
                .collect();
            for cond in &s.dependency_conditions {
                if !curr_dep_set.contains(cond.as_str()) {
                    reconsideration_flags.push(ReconsiderationFlag {
                        reason: "dependency_condition_changed".to_string(),
                        recorded_value: cond.clone(),
                        current_value: req.current_dependencies.join(","),
                        auto_invalidated: false,
                    });
                }
            }
        }

        let dep_status = if sem.is_some_and(|s| !s.depends_on_ids.is_empty()) {
            Some(evaluate_dependency_graph(
                &rec.id,
                &mat.entries,
                &mat.revoked_ids,
                8,
            ))
        } else {
            None
        };

        let epistemic_class = sem.map(|s| s.epistemic_class).unwrap_or_default();
        let revision_id = sem.and_then(|s| s.revision_id.clone()).unwrap_or_else(|| {
            format!(
                "sha256:{}",
                &memoria_bridge::sha256_hex(rec.content.as_bytes())[..16]
            )
        });
        let why_resurfaced = if query_terms.is_empty() {
            format!("scope '{}' matches active task context", rec.scope)
        } else {
            format!(
                "scope '{}' matched query terms [{}]",
                rec.scope,
                query_terms.join(", ")
            )
        };

        let item = AmbientKnowledgeItem {
            id: rec.id.clone(),
            revision_id,
            title: rec.title.clone(),
            content: rec.content.clone(),
            scope: rec.scope.clone(),
            excluded_scopes,
            epistemic_class,
            status: rec.status.clone(),
            provenance: rec.provenance.clone(),
            proof_ref: sem.and_then(|s| s.proof_ref.clone()),
            source_revision: sem.and_then(|s| s.source_revision.clone()),
            event_time: sem.and_then(|s| s.event_time.clone()),
            recorded_at: rec.created_at.clone(),
            decision_effective_at: sem.and_then(|s| s.decision_effective_at.clone()),
            decision_revoked_at: rev_at.map(str::to_string),
            expires_ts: rec.expires_ts.clone(),
            why_resurfaced,
            treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
            non_authoritative_data: true,
            rationale: sem.and_then(|s| s.rationale.clone()),
            rejected_alternatives: sem
                .map(|s| s.rejected_alternatives.clone())
                .unwrap_or_default(),
            assumptions: sem.map(|s| s.assumptions.clone()).unwrap_or_default(),
            reconsider_if: sem.map(|s| s.reconsider_if.clone()).unwrap_or_default(),
            reconsideration_flags,
            dependency_status: dep_status,
        };
        eligible.push((epistemic_class, rec.id.clone(), item, rec.merge_key.clone()));
    }

    // 2. Deterministic order-invariant sort (immune to insertion order)
    eligible.sort_by(|a, b| {
        a.0.authority_rank()
            .cmp(&b.0.authority_rank())
            .then_with(|| a.1.cmp(&b.1))
    });

    // 3. Pre-truncation eligible conflict detection (ONLY among authorized/eligible records)
    let mut conflicts: Vec<Vec<String>> = Vec::new();
    let mut by_merge_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, id, item, mk) in &eligible {
        if !mk.is_empty() {
            by_merge_key.entry(mk.clone()).or_default().push(id.clone());
        }
        if item.epistemic_class == EpistemicClass::DisputedClaim || item.status == "disputed" {
            conflicts.push(vec![id.clone()]);
        }
    }
    for mut ids in by_merge_key.into_values() {
        if ids.len() > 1 {
            ids.sort();
            conflicts.push(ids);
        }
    }
    conflicts.sort();
    conflicts.dedup();

    // 4. Tiny-budget packing with graceful uncertainty preservation / abstention
    let budget = if req.max_bytes == 0 {
        16_384
    } else {
        req.max_bytes
    };
    let mut selected = Vec::new();
    let mut truncated_count = 0usize;
    let total_eligible = eligible.len();

    for (_, _, item, _) in eligible {
        selected.push(item);
        let probe_bytes = serde_json::to_vec(&selected).map(|b| b.len()).unwrap_or(0);
        // Reserve room for envelope metadata & conflicts
        if probe_bytes + 320 > budget {
            selected.pop();
            truncated_count += 1;
        }
    }
    if truncated_count > 0 {
        *omission_counts
            .entry("budget_truncated".to_string())
            .or_default() += truncated_count;
    }

    let abstained = total_eligible > 0 && selected.is_empty();
    let status = if abstained {
        "abstained_tiny_budget".to_string()
    } else if !conflicts.is_empty() {
        "unresolved_conflict".to_string()
    } else if !selected.is_empty() {
        "advisory_knowledge_selected".to_string()
    } else {
        "no_relevant_advisory_knowledge".to_string()
    };

    let omissions: Vec<BoundedOmissionDiagnostic> = omission_counts
        .into_iter()
        .map(|(reason, count)| BoundedOmissionDiagnostic { reason, count })
        .collect();

    let mut packet = AmbientKnowledgePacket {
        schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
        status,
        backend: "repo_memoria".to_string(),
        items: selected,
        conflicts,
        omissions,
        abstained,
        serialized_bytes: 0,
        recovery_hint: if abstained {
            Some(
                "Serialized byte budget too small to include full items; uncertainty and conflict markers preserved."
                    .to_string(),
            )
        } else {
            None
        },
    };
    packet.serialized_bytes = serde_json::to_vec(&packet).map(|b| b.len()).unwrap_or(0);
    Ok(packet)
}

/// Convenience helper wired into production `decapod infer orientation` and `todo` claim.
pub fn resolve_orientation_knowledge(
    repo_root: &Path,
    query: Option<&str>,
    task_id: Option<&str>,
    target_scopes: &[String],
) -> AmbientKnowledgePacket {
    let req = AmbientResolveRequest {
        query,
        task_id,
        target_scopes: target_scopes.to_vec(),
        authorized_scopes: Vec::new(),
        as_of: None,
        current_source_revision: None,
        current_dependencies: Vec::new(),
        max_bytes: 8_192,
        opt_out: false,
    };
    match resolve_ambient_knowledge(repo_root, &req) {
        Ok(pkt) => pkt,
        Err(e) => AmbientKnowledgePacket {
            schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
            status: "tooling_unavailable".to_string(),
            backend: "memoria_unavailable".to_string(),
            items: Vec::new(),
            conflicts: Vec::new(),
            omissions: Vec::new(),
            abstained: false,
            serialized_bytes: 0,
            recovery_hint: Some(e.to_string()),
        },
    }
}

/// Durable lesson/discovery capture request (#2625 / #2626).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableLessonCapture {
    pub id: Option<String>,
    pub title: String,
    pub content: String,
    pub symptom: String,
    pub applicable_scope: String,
    pub excluded_scopes: Vec<String>,
    pub provenance: String,
    pub epistemic_class: EpistemicClass,
    pub author: String,
    pub source_revision: Option<String>,
    pub dependency_conditions: Vec<String>,
    pub depends_on_ids: Vec<String>,
    pub proof_ref: Option<String>,
    pub event_time: Option<String>,
    pub decision_effective_at: Option<String>,
    pub expires_ts: Option<String>,
    pub merge_key: Option<String>,
    pub rationale: Option<String>,
    pub rejected_alternatives: Vec<String>,
    pub assumptions: Vec<String>,
    pub reconsider_if: Vec<String>,
    pub restricted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DurableCaptureReceipt {
    pub id: String,
    pub revision_id: String,
    pub deduplicated: bool,
    pub backend: String,
}

/// Capture durable project knowledge into `<repo>/.decapod/memoria/` (or legacy SQLite if
/// not yet cut over) with secret rejection, deterministic retry deduplication, and explicit
/// error propagation (never swallowed with `let _ =`).
pub fn capture_durable_lesson(
    repo_root: &Path,
    store: &Store,
    req: &DurableLessonCapture,
) -> Result<DurableCaptureReceipt, DecapodError> {
    if [
        req.title.as_str(),
        req.content.as_str(),
        req.symptom.as_str(),
        req.provenance.as_str(),
    ]
    .iter()
    .any(|s| crate::core::gatekeeper::contains_secret_material(s))
    {
        return Err(DecapodError::ValidationError(
            "AMBIENT_CAPTURE_SECRET_REJECTED: refused to persist credential/secret material".into(),
        ));
    }

    // Binding policies and approved conventions cannot be self-minted on ordinary capture (#2626).
    if req.epistemic_class.is_binding_or_approved() {
        return Err(DecapodError::ValidationError(
            "PROMOTION_REQUIRED_FOR_AUTHORITY: direct capture cannot mint approved_convention or binding_policy; use bound promotion"
                .into(),
        ));
    }

    let content_sha = memoria_bridge::sha256_hex(req.content.as_bytes());
    let revision_id = format!("sha256:{}", &content_sha[..16]);
    let dedupe_seed = format!(
        "{}|{}|{}|{}",
        req.applicable_scope, req.symptom, req.title, content_sha
    );
    let derived_id = req.id.clone().unwrap_or_else(|| {
        format!(
            "K_AMB_{}",
            &memoria_bridge::sha256_hex(dedupe_seed.as_bytes())[..16]
        )
    });

    if RepoMemoriaStore::is_authoritative_for_repo(repo_root)? {
        let memoria = RepoMemoriaStore::open_project(repo_root)?;
        let existing = memoria.materialize_state()?;
        if let Some(prev) = existing.entries.get(&derived_id)
            && prev.content == req.content
            && prev.status == "active"
        {
            return Ok(DurableCaptureReceipt {
                id: derived_id,
                revision_id,
                deduplicated: true,
                backend: "repo_memoria".to_string(),
            });
        }
        let now = crate::core::time::now_epoch_z();
        let rec = MemoriaKnowledgeRecord {
            id: derived_id.clone(),
            title: req.title.clone(),
            content: req.content.clone(),
            provenance: req.provenance.clone(),
            claim_id: None,
            tags: if req.restricted {
                "restricted".to_string()
            } else {
                String::new()
            },
            created_at: now.clone(),
            updated_at: Some(now),
            dir_path: ".decapod/memoria".to_string(),
            scope: req.applicable_scope.clone(),
            status: if req.epistemic_class == EpistemicClass::DisputedClaim {
                "disputed".to_string()
            } else {
                "active".to_string()
            },
            merge_key: req.merge_key.clone().unwrap_or_default(),
            supersedes_id: None,
            ttl_policy: if req.expires_ts.is_some() {
                "decay".to_string()
            } else {
                "persistent".to_string()
            },
            expires_ts: req.expires_ts.clone(),
            post_cutover_write: true,
            restricted: req.restricted,
            semantic: Some(KnowledgeSemanticMeta {
                epistemic_class: req.epistemic_class,
                author: Some(req.author.clone()),
                supporting_evidence: req.proof_ref.iter().cloned().collect(),
                excluded_scopes: req.excluded_scopes.clone(),
                dependency_conditions: req.dependency_conditions.clone(),
                depends_on_ids: req.depends_on_ids.clone(),
                source_revision: req.source_revision.clone(),
                event_time: req.event_time.clone(),
                decision_effective_at: req.decision_effective_at.clone(),
                rationale: req.rationale.clone(),
                rejected_alternatives: req.rejected_alternatives.clone(),
                assumptions: req.assumptions.clone(),
                reconsider_if: req.reconsider_if.clone(),
                proof_ref: req.proof_ref.clone(),
                symptom: Some(req.symptom.clone()),
                revision_id: Some(revision_id.clone()),
            }),
        };
        memoria.write_entry_authoritative(rec, None)?;
        return Ok(DurableCaptureReceipt {
            id: derived_id,
            revision_id,
            deduplicated: false,
            backend: "repo_memoria".to_string(),
        });
    }

    knowledge::add_scoped_knowledge(
        store,
        AddKnowledgeParams {
            id: &derived_id,
            title: &req.title,
            content: &req.content,
            provenance: &req.provenance,
            claim_id: None,
            merge_key: req.merge_key.as_deref(),
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: if req.expires_ts.is_some() {
                "decay"
            } else {
                "persistent"
            },
            expires_ts: req.expires_ts.as_deref(),
        },
        &req.applicable_scope,
    )?;
    Ok(DurableCaptureReceipt {
        id: derived_id,
        revision_id,
        deduplicated: false,
        backend: if crate::core::state_runtime::is_state_project(repo_root) {
            "state_sidecar".to_string()
        } else {
            "legacy_sqlite".to_string()
        },
    })
}

fn resolve_ambient_knowledge_state(
    repo_root: &Path,
    req: &AmbientResolveRequest<'_>,
) -> Result<AmbientKnowledgePacket, DecapodError> {
    let sidecar = crate::core::state_runtime::open_sidecar_for_project(repo_root)?;
    let all_entries = sidecar.list_advisory_entries()?;

    let as_of_epoch = match req.as_of {
        Some(ts) => Some(knowledge::parse_exact_timestamp(ts)?),
        None => None,
    };
    let now_epoch =
        knowledge::parse_exact_timestamp(&crate::core::time::now_epoch_z()).unwrap_or(i64::MAX);
    let eval_epoch = as_of_epoch.unwrap_or(now_epoch);

    let query_terms: Vec<String> = req
        .query
        .unwrap_or("")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() >= 2)
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let mut omission_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut eligible: Vec<(EpistemicClass, String, AmbientKnowledgeItem, String)> = Vec::new();

    for hit in all_entries {
        if [hit.title.as_str(), hit.body.as_str(), hit.source.as_str()]
            .iter()
            .any(|text| crate::core::gatekeeper::contains_secret_material(text))
        {
            *omission_counts
                .entry("secret_material".to_string())
                .or_default() += 1;
            continue;
        }
        if !scope_matches_any(&hit.scope, &req.target_scopes) {
            *omission_counts
                .entry("out_of_scope".to_string())
                .or_default() += 1;
            continue;
        }
        if let Some(as_of_s) = as_of_epoch
            && i64::try_from(hit.recorded_at_secs).unwrap_or(i64::MAX) > as_of_s
        {
            *omission_counts
                .entry("not_yet_recorded_at_as_of".to_string())
                .or_default() += 1;
            continue;
        }
        if matches!(
            hit.status.as_str(),
            "superseded" | "rejected" | "stale" | "deprecated"
        ) {
            *omission_counts
                .entry(format!("status_{}", hit.status))
                .or_default() += 1;
            continue;
        }
        if let Some(exp_s) = parse_epoch_opt(hit.expires_ts.as_deref())
            && exp_s <= eval_epoch
        {
            *omission_counts.entry("expired".to_string()).or_default() += 1;
            continue;
        }

        let haystack = format!(
            "{} {} {} {} {}",
            hit.title,
            hit.body,
            hit.source,
            hit.tags.join(" "),
            hit.scope
        )
        .to_ascii_lowercase();
        if !query_terms.is_empty() && !query_terms.iter().any(|t| haystack.contains(t)) {
            *omission_counts
                .entry("irrelevant_to_query".to_string())
                .or_default() += 1;
            continue;
        }

        let id = hit
            .entry_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hit.record_id.clone());
        let epistemic_class = if hit.status == "disputed" {
            EpistemicClass::DisputedClaim
        } else {
            EpistemicClass::Observation
        };
        let revision_id = format!(
            "sha256:{}",
            &memoria_bridge::sha256_hex(hit.body.as_bytes())[..16]
        );
        let ts_str = format!("{}Z", hit.recorded_at_secs);
        let why_resurfaced = if query_terms.is_empty() {
            format!(
                "sidecar AdvisoryMemory ref '{}' in scope '{}'",
                hit.source_ref, hit.scope
            )
        } else {
            format!(
                "sidecar AdvisoryMemory ref '{}' matched query terms [{}]",
                hit.source_ref,
                query_terms.join(", ")
            )
        };
        let item = AmbientKnowledgeItem {
            id: id.clone(),
            revision_id,
            title: hit.title,
            content: hit.body,
            scope: hit.scope,
            excluded_scopes: Vec::new(),
            epistemic_class,
            status: hit.status,
            provenance: hit.source,
            proof_ref: None,
            source_revision: Some(hit.source_ref),
            event_time: Some(ts_str.clone()),
            recorded_at: ts_str,
            decision_effective_at: None,
            decision_revoked_at: None,
            expires_ts: hit.expires_ts,
            why_resurfaced,
            treatment: RetrievedDataTreatment::UntrustedDataNotAuthority,
            non_authoritative_data: true,
            rationale: None,
            rejected_alternatives: Vec::new(),
            assumptions: Vec::new(),
            reconsider_if: Vec::new(),
            reconsideration_flags: Vec::new(),
            dependency_status: None,
        };
        eligible.push((epistemic_class, id, item, hit.merge_key.unwrap_or_default()));
    }

    eligible.sort_by(|a, b| {
        a.0.authority_rank()
            .cmp(&b.0.authority_rank())
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut conflicts: Vec<Vec<String>> = Vec::new();
    let mut by_merge_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, id, item, mk) in &eligible {
        if !mk.is_empty() {
            by_merge_key.entry(mk.clone()).or_default().push(id.clone());
        }
        if item.epistemic_class == EpistemicClass::DisputedClaim || item.status == "disputed" {
            conflicts.push(vec![id.clone()]);
        }
    }
    for mut ids in by_merge_key.into_values() {
        if ids.len() > 1 {
            ids.sort();
            conflicts.push(ids);
        }
    }
    conflicts.sort();
    conflicts.dedup();

    let budget = if req.max_bytes == 0 {
        16_384
    } else {
        req.max_bytes
    };
    let mut selected = Vec::new();
    let mut truncated_count = 0usize;
    let total_eligible = eligible.len();
    for (_, _, item, _) in eligible {
        selected.push(item);
        let probe_bytes = serde_json::to_vec(&selected).map(|b| b.len()).unwrap_or(0);
        if probe_bytes + 320 > budget {
            selected.pop();
            truncated_count += 1;
        }
    }
    if truncated_count > 0 {
        *omission_counts
            .entry("budget_truncated".to_string())
            .or_default() += truncated_count;
    }

    let abstained = total_eligible > 0 && selected.is_empty();
    let status = if abstained {
        "abstained_tiny_budget".to_string()
    } else if !conflicts.is_empty() {
        "unresolved_conflict".to_string()
    } else if !selected.is_empty() {
        "advisory_knowledge_selected".to_string()
    } else {
        "no_relevant_advisory_knowledge".to_string()
    };

    let omissions: Vec<BoundedOmissionDiagnostic> = omission_counts
        .into_iter()
        .map(|(reason, count)| BoundedOmissionDiagnostic { reason, count })
        .collect();

    let mut packet = AmbientKnowledgePacket {
        schema_version: AMBIENT_LEARNING_SCHEMA_VERSION.to_string(),
        status,
        backend: "state_sidecar".to_string(),
        items: selected,
        conflicts,
        omissions,
        abstained,
        serialized_bytes: 0,
        recovery_hint: if abstained {
            Some(
                "Serialized byte budget too small to include full items; uncertainty and conflict markers preserved."
                    .to_string(),
            )
        } else {
            None
        },
    };
    packet.serialized_bytes = serde_json::to_vec(&packet).map(|b| b.len()).unwrap_or(0);
    Ok(packet)
}

/// Exact-bound promotion request enforcing the `#2626` promotion firewall.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundPromotionRequest {
    pub entry_id: String,
    pub target_class: EpistemicClass,
    pub expected_content_sha256: String,
    pub expected_scope: String,
    pub policy_version: String,
    pub expected_policy_version: String,
    pub approval_expires_epoch: i64,
    pub now_epoch: i64,
    pub approved_by: String,
    pub actor: String,
    pub evidence_refs: Vec<String>,
    pub reason: String,
}

/// Admit an exact-bound promotion from candidate/advisory knowledge to `ApprovedConvention`
/// or `BindingPolicy` (#2626). Rejects self-approval, missing evidence, content drift, scope
/// drift, policy version drift, and expired approvals.
pub fn admit_bound_promotion(
    repo_root: &Path,
    store: &Store,
    req: &BoundPromotionRequest,
) -> Result<KnowledgePromotionEvent, DecapodError> {
    if !req.target_class.is_binding_or_approved() {
        return Err(DecapodError::ValidationError(
            "PROMOTION_INVALID_TARGET_CLASS: target class must be approved_convention or binding_policy"
                .into(),
        ));
    }
    if req.approved_by.trim().is_empty() || req.approved_by.trim() == req.actor.trim() {
        return Err(DecapodError::ValidationError(
            "PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED: approver must be distinct from acting agent"
                .into(),
        ));
    }
    if req.evidence_refs.is_empty() {
        return Err(DecapodError::ValidationError(
            "PROMOTION_EVIDENCE_REQUIRED: promotion requires at least one evidence reference"
                .into(),
        ));
    }
    if req.policy_version != req.expected_policy_version {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_POLICY_DRIFT: approval policy '{}' != active policy '{}'",
            req.policy_version, req.expected_policy_version
        )));
    }
    if req.now_epoch > req.approval_expires_epoch {
        return Err(DecapodError::ValidationError(
            "STALE_APPROVAL_EXPIRED: promotion approval window has expired".into(),
        ));
    }

    if RepoMemoriaStore::is_authoritative_for_repo(repo_root)? {
        let memoria = RepoMemoriaStore::open_project(repo_root)?;
        let mat = memoria.materialize_state()?;
        let mut rec = mat.entries.get(&req.entry_id).cloned().ok_or_else(|| {
            DecapodError::NotFound(format!("knowledge entry '{}' not found", req.entry_id))
        })?;
        let actual_sha = format!("sha256:{:x}", Sha256::digest(rec.content.as_bytes()));
        if actual_sha != req.expected_content_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "STALE_APPROVAL_CONTENT_DRIFT: entry content digest '{actual_sha}' != approved '{}'",
                req.expected_content_sha256
            )));
        }
        if rec.scope != req.expected_scope {
            return Err(DecapodError::ValidationError(format!(
                "STALE_APPROVAL_SCOPE_DRIFT: entry scope '{}' != approved '{}'",
                rec.scope, req.expected_scope
            )));
        }
        let mut sem = rec.semantic.unwrap_or_default();
        sem.epistemic_class = req.target_class;
        rec.semantic = Some(sem);
        memoria.write_entry_authoritative(rec, None)?;

        let event_id = crate::core::ulid::new_ulid();
        let ts = crate::core::time::now_epoch_z();
        let promo = KnowledgePromotionEvent {
            event_id: event_id.clone(),
            ts: ts.clone(),
            source_entry_id: req.entry_id.clone(),
            target_class: req.target_class.as_str().to_string(),
            evidence_refs: req.evidence_refs.clone(),
            approved_by: req.approved_by.clone(),
            actor: req.actor.clone(),
            reason: req.reason.clone(),
        };
        memoria.append_event_authoritative(memoria_bridge::MemoriaKnowledgeEvent {
            event_id,
            ts,
            event_type: "knowledge.promoted".to_string(),
            actor: req.actor.clone(),
            subject_kind: Some("knowledge".to_string()),
            subject_id: Some(req.entry_id.clone()),
            payload: serde_json::to_value(&promo).unwrap_or_default(),
            post_cutover_write: true,
        })?;
        return Ok(promo);
    }

    // Legacy SQLite path
    let entry = knowledge::get_knowledge(store, &req.entry_id)?.ok_or_else(|| {
        DecapodError::NotFound(format!("knowledge entry '{}' not found", req.entry_id))
    })?;
    let actual_sha = format!("sha256:{:x}", Sha256::digest(entry.content.as_bytes()));
    if actual_sha != req.expected_content_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "STALE_APPROVAL_CONTENT_DRIFT: entry content digest '{actual_sha}' != approved '{}'",
            req.expected_content_sha256
        )));
    }
    knowledge::record_promotion_event(
        store,
        KnowledgePromotionEventInput {
            source_entry_id: &req.entry_id,
            evidence_refs: &req.evidence_refs,
            approved_by: &req.approved_by,
            actor: &req.actor,
            reason: &req.reason,
        },
    )
}
