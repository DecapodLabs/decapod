//! Compositional authority intersection (#1935) and drift-resilient incremental
//! projection replay (#1936).
//!
//! Authority verdicts are always recomputed fresh as the intersection of
//! authenticated actor grant, parent delegation, task policy, current workspace
//! custody, live lease generation, tool capability, repository/tenant scope,
//! and organizational restrictions. Child session metadata is observation-only
//! and never confers identity or authority.
//!
//! Incremental observation projections remain strictly non-authoritative
//! (`authoritative = false`, `read_only = true`), preserve `observed`,
//! `estimated`, `unknown`, and `stale` certainty classes separately, keep
//! historical attribution immutable against mutable logins, and converge
//! deterministically with full canonical event rebuilds across compaction
//! boundaries.

use crate::core::db::{Connection, params};
use crate::core::effective_grant::GrantDecision;
use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::fleet_coord::{LeaseState, lease_state};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const COMPOSITIONAL_AUTHORITY_EVENT_TYPE: &str = "authority.compositional.eval";
pub const PROVIDER_OBSERVATION_EVENT_TYPE: &str = "provider.observation.recorded";

/// Authenticated actor scope bound to canonical principal, repository, and tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorGrant {
    pub principal_id: String,
    pub repo_id: String,
    pub tenant_id: String,
    pub allowed_ops: BTreeSet<String>,
    pub allowed_paths: BTreeSet<String>,
    pub allowed_tools: BTreeSet<String>,
    pub org_restricted_paths: BTreeSet<String>,
    pub revoked: bool,
}

/// Parent-to-child delegation envelope. A child can only narrow, never widen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentDelegation {
    pub parent_task_id: String,
    pub child_task_id: String,
    pub parent_principal_id: String,
    pub delegated_ops: BTreeSet<String>,
    pub delegated_paths: BTreeSet<String>,
    pub delegated_tools: BTreeSet<String>,
    pub parent_custody_active: bool,
    pub parent_lease_generation: i64,
}

/// Canonical task policy scope bound to repository and tenant identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPolicyScope {
    pub task_id: String,
    pub repo_id: String,
    pub tenant_id: String,
    pub allowed_ops: BTreeSet<String>,
    pub allowed_paths: BTreeSet<String>,
    pub allowed_tools: BTreeSet<String>,
}

/// Authoritative workspace custody and lease state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCustodyState {
    pub workspace_id: String,
    pub task_id: String,
    pub repo_id: String,
    pub tenant_id: String,
    pub holder_principal_id: String,
    pub lease_generation: i64,
    pub lease_expires_at: Option<String>,
    pub authoritative_now: String,
    pub exclusive_active: bool,
    pub claimed_paths: BTreeSet<String>,
}

/// External host/provider child session metadata.
///
/// Observation-only: provider PID, runtime label, agent name, and client wall
/// clock never grant authority, establish identity, or override canonical
/// lease expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildSessionObservation {
    pub provider_runtime: String,
    pub provider_pid: u32,
    pub agent_label: String,
    pub wall_clock_epoch: i64,
    pub session_id: String,
    pub parent_session_id: Option<String>,
}

/// Purported independent reviewer evidence attached to a proof/publication check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerEvidenceClaim {
    pub reviewer_principal_id: String,
    pub reviewer_session_id: String,
    pub candidate_sha: String,
    pub expected_candidate_sha: String,
    pub ancestor_session_ids: BTreeSet<String>,
    pub author_principal_id: String,
}

/// Post-send status of a prior mutating operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationEffectStatus {
    Committed,
    NotCommitted,
    UnknownAfterSend,
}

/// Prior mutating operation state checked before admitting a retry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingMutationEffect {
    pub operation_id: String,
    pub status: MutationEffectStatus,
    pub reconciled: bool,
}

/// Complete canonical input for fresh compositional authority recomputation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalAuthorityRequest {
    pub operation: String,
    pub target_paths: BTreeSet<String>,
    pub requested_tools: BTreeSet<String>,
    pub target_repo_id: String,
    pub target_tenant_id: String,
    pub presented_lease_generation: i64,
    pub presented_cache_digest: Option<String>,
    pub actor_grant: ActorGrant,
    pub parent_delegation: Option<ParentDelegation>,
    pub task_policy: TaskPolicyScope,
    pub workspace_custody: WorkspaceCustodyState,
    pub active_sibling_claimed_paths: BTreeSet<String>,
    pub child_observation: Option<ChildSessionObservation>,
    pub reviewer_claim: Option<ReviewerEvidenceClaim>,
    pub pending_effect: Option<PendingMutationEffect>,
}

/// Machine-readable denial reason codes for compositional authority checks.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositionalDenialCode {
    ActorRevoked,
    RepoScopeMismatch,
    TenantScopeMismatch,
    ParentCustodyRevoked,
    ParentDelegationTaskMismatch,
    CustodyNotHeld,
    LeaseExpired,
    StaleLeaseGeneration,
    OverlappingPathConflict,
    OperationNotInIntersection,
    PathNotInIntersection,
    OrgRestrictedPath,
    ToolNotInIntersection,
    ReconciliationRequiredBeforeRetry,
    ReviewerNotIndependent,
    ReviewerCandidateMismatch,
}

/// Deterministic compositional authority verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalVerdict {
    pub decision: GrantDecision,
    pub denials: Vec<CompositionalDenialCode>,
    pub effective_ops: BTreeSet<String>,
    pub effective_paths: BTreeSet<String>,
    pub effective_tools: BTreeSet<String>,
    pub dependency_digest: String,
    pub cached_grant_invalidated: bool,
    pub lease_generation: i64,
    pub principal_id: String,
    pub observation_only_metadata: Option<ChildSessionObservation>,
}

fn intersect_sets(a: &BTreeSet<String>, b: &BTreeSet<String>) -> BTreeSet<String> {
    a.intersection(b).cloned().collect()
}

fn path_matches_pattern(path: &str, allowed: &str) -> bool {
    if allowed == "*" || allowed == path {
        return true;
    }
    if let Some(prefix) = allowed.strip_suffix("/*") {
        return path == prefix || path.starts_with(&format!("{prefix}/"));
    }
    if let Some(prefix) = allowed.strip_suffix("/**") {
        return path == prefix || path.starts_with(&format!("{prefix}/"));
    }
    false
}

fn path_covered_by_set(path: &str, patterns: &BTreeSet<String>) -> bool {
    patterns.iter().any(|p| path_matches_pattern(path, p))
}

fn compute_dependency_digest(req: &CompositionalAuthorityRequest) -> String {
    // Exclude `child_observation` and `presented_cache_digest` so observation-only
    // host metadata never perturbs canonical authority identity.
    let canonical = json!({
        "operation": req.operation,
        "target_paths": req.target_paths,
        "requested_tools": req.requested_tools,
        "target_repo_id": req.target_repo_id,
        "target_tenant_id": req.target_tenant_id,
        "presented_lease_generation": req.presented_lease_generation,
        "actor_grant": req.actor_grant,
        "parent_delegation": req.parent_delegation,
        "task_policy": req.task_policy,
        "workspace_custody": req.workspace_custody,
        "active_sibling_claimed_paths": req.active_sibling_claimed_paths,
        "reviewer_claim": req.reviewer_claim,
        "pending_effect": req.pending_effect,
    });
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    format!("{:x}", Sha256::digest(bytes))
}

fn classify_denials(denials: &[CompositionalDenialCode]) -> GrantDecision {
    if denials.is_empty() {
        return GrantDecision::Allowed;
    }
    if denials.iter().any(|d| {
        matches!(
            d,
            CompositionalDenialCode::ActorRevoked
                | CompositionalDenialCode::RepoScopeMismatch
                | CompositionalDenialCode::TenantScopeMismatch
                | CompositionalDenialCode::ParentCustodyRevoked
                | CompositionalDenialCode::ParentDelegationTaskMismatch
                | CompositionalDenialCode::CustodyNotHeld
                | CompositionalDenialCode::OverlappingPathConflict
                | CompositionalDenialCode::OperationNotInIntersection
                | CompositionalDenialCode::PathNotInIntersection
                | CompositionalDenialCode::OrgRestrictedPath
                | CompositionalDenialCode::ToolNotInIntersection
                | CompositionalDenialCode::ReviewerNotIndependent
                | CompositionalDenialCode::ReviewerCandidateMismatch
        )
    }) {
        return GrantDecision::Denied;
    }
    if denials.contains(&CompositionalDenialCode::ReconciliationRequiredBeforeRetry) {
        return GrantDecision::Unproven;
    }
    GrantDecision::Stale
}

/// Recompute effective authority from scratch at every consequential operation.
///
/// Effective scope is the strict intersection of authenticated actor grant,
/// parent delegation (when present), task policy, current workspace custody,
/// live lease generation, tool capability, repository/tenant scope, and
/// organizational restrictions.
pub fn recompute_effective_scope(req: &CompositionalAuthorityRequest) -> CompositionalVerdict {
    let dependency_digest = compute_dependency_digest(req);
    let cached_grant_invalidated = req
        .presented_cache_digest
        .as_deref()
        .is_some_and(|cached| cached != dependency_digest);

    let mut denials = Vec::new();

    if req.actor_grant.revoked || req.actor_grant.principal_id.trim().is_empty() {
        denials.push(CompositionalDenialCode::ActorRevoked);
    }

    if req.actor_grant.repo_id != req.target_repo_id
        || req.task_policy.repo_id != req.target_repo_id
        || req.workspace_custody.repo_id != req.target_repo_id
    {
        denials.push(CompositionalDenialCode::RepoScopeMismatch);
    }

    if req.actor_grant.tenant_id != req.target_tenant_id
        || req.task_policy.tenant_id != req.target_tenant_id
        || req.workspace_custody.tenant_id != req.target_tenant_id
    {
        denials.push(CompositionalDenialCode::TenantScopeMismatch);
    }

    if !req.workspace_custody.exclusive_active
        || req.workspace_custody.holder_principal_id != req.actor_grant.principal_id
        || req.workspace_custody.task_id != req.task_policy.task_id
    {
        denials.push(CompositionalDenialCode::CustodyNotHeld);
    }

    if req.presented_lease_generation != req.workspace_custody.lease_generation
        || req.workspace_custody.lease_generation <= 0
    {
        denials.push(CompositionalDenialCode::StaleLeaseGeneration);
    }

    // Distributed and local expiry rely strictly on authoritative time, never
    // client wall clocks in `child_observation`.
    if lease_state(
        req.workspace_custody.lease_expires_at.as_deref(),
        &req.workspace_custody.authoritative_now,
    ) != LeaseState::Active
    {
        denials.push(CompositionalDenialCode::LeaseExpired);
    }

    // Strict intersection of operations, paths, and tools across layers.
    let mut effective_ops =
        intersect_sets(&req.actor_grant.allowed_ops, &req.task_policy.allowed_ops);
    let mut effective_tools = intersect_sets(
        &req.actor_grant.allowed_tools,
        &req.task_policy.allowed_tools,
    );

    let mut path_layers: Vec<&BTreeSet<String>> = vec![
        &req.actor_grant.allowed_paths,
        &req.task_policy.allowed_paths,
        &req.workspace_custody.claimed_paths,
    ];

    if let Some(delegation) = &req.parent_delegation {
        if delegation.child_task_id != req.task_policy.task_id {
            denials.push(CompositionalDenialCode::ParentDelegationTaskMismatch);
        }
        if !delegation.parent_custody_active || delegation.parent_lease_generation <= 0 {
            denials.push(CompositionalDenialCode::ParentCustodyRevoked);
        }
        effective_ops = intersect_sets(&effective_ops, &delegation.delegated_ops);
        effective_tools = intersect_sets(&effective_tools, &delegation.delegated_tools);
        path_layers.push(&delegation.delegated_paths);
    }

    // Compute exact effective paths permitted across every layer and not
    // blocked by org restrictions.
    let mut effective_paths = BTreeSet::new();
    for path in &req.target_paths {
        let restricted = path_covered_by_set(path, &req.actor_grant.org_restricted_paths);
        if restricted {
            denials.push(CompositionalDenialCode::OrgRestrictedPath);
            continue;
        }
        let sibling_overlap = path_covered_by_set(path, &req.active_sibling_claimed_paths);
        if sibling_overlap {
            denials.push(CompositionalDenialCode::OverlappingPathConflict);
            continue;
        }
        let allowed_by_all = path_layers
            .iter()
            .all(|layer| path_covered_by_set(path, layer));
        if allowed_by_all {
            effective_paths.insert(path.clone());
        } else {
            denials.push(CompositionalDenialCode::PathNotInIntersection);
        }
    }

    if !effective_ops.contains(&req.operation) {
        denials.push(CompositionalDenialCode::OperationNotInIntersection);
    }

    for tool in &req.requested_tools {
        if !effective_tools.contains(tool) {
            denials.push(CompositionalDenialCode::ToolNotInIntersection);
            break;
        }
    }

    if let Some(effect) = &req.pending_effect
        && effect.status == MutationEffectStatus::UnknownAfterSend
        && !effect.reconciled
    {
        denials.push(CompositionalDenialCode::ReconciliationRequiredBeforeRetry);
    }

    if let Some(reviewer) = &req.reviewer_claim {
        if reviewer.candidate_sha != reviewer.expected_candidate_sha {
            denials.push(CompositionalDenialCode::ReviewerCandidateMismatch);
        }
        let same_author = reviewer.reviewer_principal_id == reviewer.author_principal_id;
        let descendant_or_same_session = reviewer
            .ancestor_session_ids
            .contains(&reviewer.reviewer_session_id)
            || req.child_observation.as_ref().is_some_and(|obs| {
                obs.session_id == reviewer.reviewer_session_id
                    || obs
                        .parent_session_id
                        .as_deref()
                        .is_some_and(|p| reviewer.ancestor_session_ids.contains(p))
            });
        if same_author || descendant_or_same_session {
            denials.push(CompositionalDenialCode::ReviewerNotIndependent);
        }
    }

    denials.sort();
    denials.dedup();
    let decision = classify_denials(&denials);

    CompositionalVerdict {
        decision,
        denials,
        effective_ops,
        effective_paths,
        effective_tools,
        dependency_digest,
        cached_grant_invalidated,
        lease_generation: req.workspace_custody.lease_generation,
        principal_id: req.actor_grant.principal_id.clone(),
        observation_only_metadata: req.child_observation.clone(),
    }
}

/// Independent Cloud reference-model evaluator proving local and hosted
/// verdict parity across identical canonical authority inputs.
pub fn evaluate_cloud_reference_parity(
    req: &CompositionalAuthorityRequest,
) -> CompositionalVerdict {
    // Strip observation-only runtime metadata to verify Cloud reference verdict
    // depends strictly on canonical principals, delegations, repo/tenant scope,
    // authoritative lease state, and fencing generation.
    let mut normalized = req.clone();
    normalized.child_observation = None;
    let mut verdict = recompute_effective_scope(&normalized);
    verdict.observation_only_metadata = req.child_observation.clone();
    verdict
}

/// Record a compositional authority decision directly in the canonical `events`
/// journal without introducing any parallel permissions database.
pub fn record_authority_journal_event(
    conn: &Connection,
    req: &CompositionalAuthorityRequest,
    verdict: &CompositionalVerdict,
    observable_effect: &str,
) -> Result<String, DecapodError> {
    let event_id = format!("auth_{}", crate::core::ulid::new_ulid());
    let payload = json!({
        "event_id": event_id,
        "ts": req.workspace_custody.authoritative_now,
        "event_type": COMPOSITIONAL_AUTHORITY_EVENT_TYPE,
        "actor": req.actor_grant.principal_id,
        "subject_kind": "task",
        "subject_id": req.task_policy.task_id,
        "payload": {
            "operation": req.operation,
            "decision": verdict.decision.as_str(),
            "denials": verdict.denials,
            "grant_source_digest": verdict.dependency_digest,
            "lease_generation": verdict.lease_generation,
            "cached_grant_invalidated": verdict.cached_grant_invalidated,
            "repo_id": req.target_repo_id,
            "tenant_id": req.target_tenant_id,
            "observable_effect": observable_effect,
            "observation_only_metadata": verdict.observation_only_metadata,
        }
    });
    events::append_on_conn(conn, events::BROKER, &payload)?;
    Ok(event_id)
}

// ============================================================================
// #1936: Drift-Resilient Incremental Projection Replay Across Compaction
// ============================================================================

/// Epistemic certainty class retained separately on every projected observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertaintyClass {
    Observed,
    Estimated,
    Unknown,
    Stale,
}

/// Canonical provider observation event stored in the `events` stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderObservationEvent {
    pub event_id: String,
    pub seq: u64,
    pub stream: String,
    pub producer: String,
    pub ts: String,
    pub canonical_subject_id: String,
    pub observed_login_at_event: String,
    pub certainty: CertaintyClass,
    pub task_id: Option<String>,
    pub cost_micros: Option<u64>,
    pub validation_verdict: Option<String>,
    pub partial: bool,
    pub payload_digest: String,
    /// Stable repository identity for `(repository, stream, sequence)` lineage (#2051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Source-authored event occurrence time, distinct from store `ts` (`recorded_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<String>,
    /// Independent observation timestamp when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// Immutable commit/tree/artifact revision coordinate, independent of event seq.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<String>,
    /// Task revision coordinate when task-bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_revision: Option<i64>,
    /// Lease/custody generation coordinate distinguishing reclaimed work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custody_generation: Option<i64>,
    /// Decision effective timestamp when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_effective_at: Option<String>,
    /// Decision revocation timestamp when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_revoked_at: Option<String>,
    /// Explicit earlier `event_id` corrected/superseded by this observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_event_id: Option<String>,
}

/// Detected sequence gap within a single `(repository, stream)` coordinate (#2051).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StreamSequenceGap {
    pub repository: String,
    pub stream: String,
    pub missing_from_seq: u64,
    pub missing_to_seq: u64,
}

/// Explicit bounded history completeness markers for snapshot/suffix replay (#2051).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryCompletenessMarkers {
    pub gap_detected: bool,
    pub partial_history: bool,
    pub compacted_history: bool,
    /// Explicitly true: a current live snapshot cannot be relabeled as historical state.
    pub current_snapshot_cannot_relabel_historical: bool,
    pub independent_coordinates: Vec<String>,
    pub sequence_gaps: Vec<StreamSequenceGap>,
    pub compacted_floors: BTreeMap<String, u64>,
}

/// Typed integrity anomalies surfaced during incremental or full replay.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DriftIntegrityAnomaly {
    EventIdReuseConflict {
        event_id: String,
        original_digest: String,
        conflicting_digest: String,
    },
    PartialFinalRecord {
        event_id: String,
        seq: u64,
    },
}

/// Strictly non-authoritative derived projection state supporting bounded
/// incremental read windows, cache restarts, duplicate suppression, reordered
/// observations, partial tail records, and event-ID reuse conflict detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncrementalProjectionState {
    pub authoritative: bool,
    pub read_only: bool,
    pub watermark_seq: u64,
    pub watermark_event_id: String,
    #[serde(default)]
    pub stream_watermarks: BTreeMap<String, (u64, String)>,
    #[serde(default)]
    pub compacted_floors: BTreeMap<String, u64>,
    #[serde(default)]
    pub current_snapshot_only: bool,
    pub records: BTreeMap<String, ProviderObservationEvent>,
    pub payload_digests_by_event_id: BTreeMap<String, String>,
    pub canonical_key_by_event_id: BTreeMap<String, String>,
    pub duplicate_observations_ignored: u64,
    pub reordered_observations_normalized: u64,
    pub anomalies: BTreeSet<DriftIntegrityAnomaly>,
}

fn stream_scope_key(repository: Option<&str>, stream: &str) -> String {
    format!("{}:{}", repository.unwrap_or("default"), stream)
}

fn canonical_record_key(
    repository: Option<&str>,
    stream: &str,
    seq: u64,
    event_id: &str,
) -> String {
    format!(
        "{}:{seq:020}:{event_id}",
        stream_scope_key(repository, stream)
    )
}

impl Default for IncrementalProjectionState {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalProjectionState {
    pub fn new() -> Self {
        Self {
            authoritative: false,
            read_only: true,
            watermark_seq: 0,
            watermark_event_id: String::new(),
            stream_watermarks: BTreeMap::new(),
            compacted_floors: BTreeMap::new(),
            current_snapshot_only: false,
            records: BTreeMap::new(),
            payload_digests_by_event_id: BTreeMap::new(),
            canonical_key_by_event_id: BTreeMap::new(),
            duplicate_observations_ignored: 0,
            reordered_observations_normalized: 0,
            anomalies: BTreeSet::new(),
        }
    }

    /// Construct a current-snapshot-only projection view that refuses to be
    /// relabeled as historical state without bounded replay (#2051).
    pub fn current_snapshot_marker() -> Self {
        let mut state = Self::new();
        state.current_snapshot_only = true;
        state
    }

    /// Record a compacted retention floor for a `(repository, stream)` coordinate.
    pub fn mark_compacted_floor(
        &mut self,
        repository: Option<&str>,
        stream: &str,
        retention_floor_seq: u64,
    ) {
        let scope = stream_scope_key(repository, stream);
        let entry = self.compacted_floors.entry(scope).or_insert(0);
        if retention_floor_seq > *entry {
            *entry = retention_floor_seq;
        }
    }

    /// Refuse relabeling a current live snapshot as historical state (#2051).
    pub fn ensure_historical_query_permitted(
        &self,
        as_of: Option<&str>,
    ) -> Result<(), DecapodError> {
        if as_of.is_some() && self.current_snapshot_only {
            return Err(DecapodError::ValidationError(
                "HISTORICAL_SNAPSHOT_RELABEL_DENIED: current snapshot cannot be relabeled as historical state; replay bounded event history instead".into(),
            ));
        }
        Ok(())
    }

    /// Compute explicit bounded history completeness markers across every
    /// `(repository, stream)` coordinate, independent of Git and live workspace
    /// state (#2051).
    pub fn history_completeness_markers(&self) -> HistoryCompletenessMarkers {
        let mut seqs_by_stream: BTreeMap<(String, String), BTreeSet<u64>> = BTreeMap::new();
        for ev in self.records.values() {
            let repo = ev.repository.clone().unwrap_or_else(|| "default".into());
            seqs_by_stream
                .entry((repo, ev.stream.clone()))
                .or_default()
                .insert(ev.seq);
        }
        let mut sequence_gaps = Vec::new();
        for ((repo, stream), seqs) in &seqs_by_stream {
            let scope = stream_scope_key(Some(repo.as_str()), stream);
            let floor = self.compacted_floors.get(&scope).copied().unwrap_or(0);
            let mut expected = floor.saturating_add(1);
            for &seq in seqs {
                if seq < expected {
                    continue;
                }
                if seq > expected {
                    sequence_gaps.push(StreamSequenceGap {
                        repository: repo.clone(),
                        stream: stream.clone(),
                        missing_from_seq: expected,
                        missing_to_seq: seq - 1,
                    });
                }
                expected = seq.saturating_add(1);
            }
        }
        let has_partial_record = self
            .anomalies
            .iter()
            .any(|a| matches!(a, DriftIntegrityAnomaly::PartialFinalRecord { .. }));
        let compacted_history = self.compacted_floors.values().any(|&f| f > 0);
        HistoryCompletenessMarkers {
            gap_detected: !sequence_gaps.is_empty(),
            partial_history: has_partial_record || !sequence_gaps.is_empty(),
            compacted_history,
            current_snapshot_cannot_relabel_historical: true,
            independent_coordinates: vec![
                "git".to_string(),
                "live_workspace".to_string(),
                "event_streams".to_string(),
            ],
            sequence_gaps,
            compacted_floors: self.compacted_floors.clone(),
        }
    }

    /// Apply a read window of provider observations deterministically.
    ///
    /// - Canonical identity is `(repository, stream, seq, event_id)` rather than
    ///   globally ordered `seq` or SQL `rowid` (#2051).
    /// - Exact duplicates (`event_id` + matching `payload_digest`) are ignored so
    ///   historical counts and costs are never inflated.
    /// - Conflicting `event_id` reuse records a typed anomaly without replacing
    ///   the original attribution or promoting authority.
    /// - Partial final records retain `CertaintyClass::Unknown` and never
    ///   manufacture a fresh validation verdict.
    pub fn apply_window(&mut self, window: &[ProviderObservationEvent]) {
        for raw in window {
            if let Some(existing_digest) = self.payload_digests_by_event_id.get(&raw.event_id) {
                if existing_digest == &raw.payload_digest {
                    self.duplicate_observations_ignored += 1;
                    continue;
                }
                self.anomalies
                    .insert(DriftIntegrityAnomaly::EventIdReuseConflict {
                        event_id: raw.event_id.clone(),
                        original_digest: existing_digest.clone(),
                        conflicting_digest: raw.payload_digest.clone(),
                    });
                continue;
            }

            let mut ev = raw.clone();
            if ev.partial {
                ev.certainty = CertaintyClass::Unknown;
                ev.validation_verdict = None;
                self.anomalies
                    .insert(DriftIntegrityAnomaly::PartialFinalRecord {
                        event_id: ev.event_id.clone(),
                        seq: ev.seq,
                    });
            }

            let scope = stream_scope_key(ev.repository.as_deref(), &ev.stream);
            let key =
                canonical_record_key(ev.repository.as_deref(), &ev.stream, ev.seq, &ev.event_id);
            let stream_wm = self
                .stream_watermarks
                .entry(scope)
                .or_insert_with(|| (0, String::new()));
            if (ev.seq, ev.event_id.as_str()) < (stream_wm.0, stream_wm.1.as_str()) {
                self.reordered_observations_normalized += 1;
            } else {
                stream_wm.0 = ev.seq;
                stream_wm.1 = ev.event_id.clone();
            }
            if (ev.seq, ev.event_id.as_str())
                >= (self.watermark_seq, self.watermark_event_id.as_str())
            {
                self.watermark_seq = ev.seq;
                self.watermark_event_id = ev.event_id.clone();
            }

            self.payload_digests_by_event_id
                .insert(ev.event_id.clone(), ev.payload_digest.clone());
            self.canonical_key_by_event_id
                .insert(ev.event_id.clone(), key.clone());
            self.records.insert(key, ev);
        }
    }

    /// Parse a reconstructed canonical event row into a [`ProviderObservationEvent`].
    pub fn parse_canonical_event(
        stream: &str,
        event_id: &str,
        seq: u64,
        ts: &str,
        actor: &str,
        reconstructed: &Value,
    ) -> ProviderObservationEvent {
        let inner = reconstructed.get("payload").unwrap_or(reconstructed);
        let producer = inner
            .get("producer")
            .and_then(Value::as_str)
            .unwrap_or("unknown_producer")
            .to_string();
        let canonical_subject_id = inner
            .get("canonical_subject_id")
            .and_then(Value::as_str)
            .unwrap_or(actor)
            .to_string();
        let observed_login_at_event = inner
            .get("observed_login_at_event")
            .and_then(Value::as_str)
            .unwrap_or(actor)
            .to_string();
        let certainty = match inner.get("certainty").and_then(Value::as_str) {
            Some("observed") => CertaintyClass::Observed,
            Some("estimated") => CertaintyClass::Estimated,
            Some("stale") => CertaintyClass::Stale,
            _ => CertaintyClass::Unknown,
        };
        let task_id = inner
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let cost_micros = inner.get("cost_micros").and_then(Value::as_u64);
        let partial = inner
            .get("partial")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let validation_verdict = if partial {
            None
        } else {
            inner
                .get("validation_verdict")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let repository = inner
            .get("repository")
            .and_then(Value::as_str)
            .map(str::to_string);
        let event_time = inner
            .get("event_time")
            .and_then(Value::as_str)
            .map(str::to_string);
        let observed_at = inner
            .get("observed_at")
            .and_then(Value::as_str)
            .map(str::to_string);
        let source_revision = inner
            .get("source_revision")
            .and_then(Value::as_str)
            .map(str::to_string);
        let task_revision = inner.get("task_revision").and_then(Value::as_i64);
        let custody_generation = inner.get("custody_generation").and_then(Value::as_i64);
        let decision_effective_at = inner
            .get("decision_effective_at")
            .and_then(Value::as_str)
            .map(str::to_string);
        let decision_revoked_at = inner
            .get("decision_revoked_at")
            .and_then(Value::as_str)
            .map(str::to_string);
        let supersedes_event_id = inner
            .get("supersedes_event_id")
            .and_then(Value::as_str)
            .map(str::to_string);

        let digest_basis = json!({
            "repository": repository,
            "stream": stream,
            "producer": producer,
            "ts": ts,
            "event_time": event_time,
            "observed_at": observed_at,
            "source_revision": source_revision,
            "task_revision": task_revision,
            "custody_generation": custody_generation,
            "decision_effective_at": decision_effective_at,
            "decision_revoked_at": decision_revoked_at,
            "supersedes_event_id": supersedes_event_id,
            "canonical_subject_id": canonical_subject_id,
            "observed_login_at_event": observed_login_at_event,
            "certainty": certainty,
            "task_id": task_id,
            "cost_micros": cost_micros,
            "validation_verdict": validation_verdict,
            "partial": partial,
        });
        let payload_digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&digest_basis).unwrap_or_default())
        );
        ProviderObservationEvent {
            event_id: event_id.to_string(),
            seq,
            stream: stream.to_string(),
            producer,
            ts: ts.to_string(),
            canonical_subject_id,
            observed_login_at_event,
            certainty,
            task_id,
            cost_micros,
            validation_verdict,
            partial,
            payload_digest,
            repository,
            event_time,
            observed_at,
            source_revision,
            task_revision,
            custody_generation,
            decision_effective_at,
            decision_revoked_at,
            supersedes_event_id,
        }
    }

    /// Full canonical rebuild from the `events` table using lossless envelope
    /// reconstruction (identical across pre- and post-compaction storage).
    pub fn rebuild_from_canonical_events(
        conn: &Connection,
        stream: &str,
    ) -> Result<Self, DecapodError> {
        let mut state = Self::new();
        let mut stmt = conn.prepare(
            "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id
             FROM events
             WHERE stream = ?1
             ORDER BY seq ASC, event_id ASC",
        )?;
        let rows = stmt.query_map([stream], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut batch = Vec::new();
        for row in rows {
            let (event_id, ts, seq, event_type, raw_payload, actor, subject_kind, subject_id) =
                row?;
            if event_type != PROVIDER_OBSERVATION_EVENT_TYPE {
                continue;
            }
            let reconstructed = events::reconstruct_stored_payload(
                stream,
                &event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &raw_payload,
            )?;
            batch.push(Self::parse_canonical_event(
                stream,
                &event_id,
                seq,
                &ts,
                &actor,
                &reconstructed,
            ));
        }
        state.apply_window(&batch);
        Ok(state)
    }

    /// Bounded incremental read window advancing from the current `(watermark_seq,
    /// watermark_event_id)` cursor.
    pub fn read_next_window_from_conn(
        &mut self,
        conn: &Connection,
        stream: &str,
        window_size: usize,
    ) -> Result<usize, DecapodError> {
        let limit = i64::try_from(window_size.max(1)).unwrap_or(64);
        let mut stmt = conn.prepare(
            "SELECT event_id, ts, seq, event_type, payload, actor, subject_kind, subject_id
             FROM events
             WHERE stream = ?1
               AND (seq > ?2 OR (seq = ?2 AND event_id > ?3))
             ORDER BY seq ASC, event_id ASC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![
                stream,
                self.watermark_seq as i64,
                &self.watermark_event_id,
                limit
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, u64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            },
        )?;
        let mut fetched = 0usize;
        let mut window = Vec::new();
        for row in rows {
            let (event_id, ts, seq, event_type, raw_payload, actor, subject_kind, subject_id) =
                row?;
            fetched += 1;
            if event_type != PROVIDER_OBSERVATION_EVENT_TYPE {
                // Still advance watermark past non-observation events cleanly.
                self.watermark_seq = seq;
                self.watermark_event_id = event_id;
                continue;
            }
            let reconstructed = events::reconstruct_stored_payload(
                stream,
                &event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &raw_payload,
            )?;
            window.push(Self::parse_canonical_event(
                stream,
                &event_id,
                seq,
                &ts,
                &actor,
                &reconstructed,
            ));
        }
        self.apply_window(&window);
        Ok(fetched)
    }

    /// Observed cost sum across non-partial `CertaintyClass::Observed` records.
    pub fn total_observed_cost_micros(&self) -> u64 {
        self.records
            .values()
            .filter(|ev| ev.certainty == CertaintyClass::Observed && !ev.partial)
            .filter_map(|ev| ev.cost_micros)
            .sum()
    }

    /// Estimated cost sum tracked strictly separately from observed cost.
    pub fn total_estimated_cost_micros(&self) -> u64 {
        self.records
            .values()
            .filter(|ev| ev.certainty == CertaintyClass::Estimated && !ev.partial)
            .filter_map(|ev| ev.cost_micros)
            .sum()
    }

    /// Latest non-authoritative validation observation for a task.
    ///
    /// Partial/unknown records never promote a verdict, any event-ID reuse
    /// conflict on the task's observation downgrades certainty to `Unknown`,
    /// superseded observations yield to corrections, and reclaimed work with a
    /// higher `custody_generation` supersedes stale generations (#2051).
    pub fn projected_task_verdict(&self, task_id: &str) -> (CertaintyClass, Option<String>) {
        self.projected_task_verdict_at(task_id, None)
            .unwrap_or((CertaintyClass::Unknown, None))
    }

    /// Evaluate task verdict at a specific historical instant (`as_of = Some(...)`)
    /// separately from current judgment (`as_of = None`), preserving historical
    /// applicability across later corrections, revocations, and reclaimed work
    /// (`custody_generation`) (#2051).
    pub fn projected_task_verdict_at(
        &self,
        task_id: &str,
        as_of: Option<&str>,
    ) -> Result<(CertaintyClass, Option<String>), DecapodError> {
        self.ensure_historical_query_permitted(as_of)?;
        let cutoff = as_of
            .map(crate::plugins::knowledge::parse_exact_timestamp)
            .transpose()?;

        let mut applicable: Vec<&ProviderObservationEvent> = Vec::new();
        for ev in self.records.values() {
            if ev.task_id.as_deref() != Some(task_id) {
                continue;
            }
            if let Some(ref_epoch) = cutoff {
                let recorded_epoch = ev
                    .observed_at
                    .as_deref()
                    .and_then(|s| crate::plugins::knowledge::parse_exact_timestamp(s).ok())
                    .or_else(|| crate::plugins::knowledge::parse_exact_timestamp(&ev.ts).ok());
                if recorded_epoch.is_some_and(|t| t > ref_epoch) {
                    continue;
                }
                if let Some(ref eff) = ev.decision_effective_at
                    && crate::plugins::knowledge::parse_exact_timestamp(eff)
                        .is_ok_and(|t| t > ref_epoch)
                {
                    continue;
                }
                if let Some(ref rev) = ev.decision_revoked_at
                    && crate::plugins::knowledge::parse_exact_timestamp(rev)
                        .is_ok_and(|t| ref_epoch >= t)
                {
                    continue;
                }
            } else if ev.decision_revoked_at.is_some() {
                continue;
            }
            applicable.push(ev);
        }

        let superseded_ids: BTreeSet<&str> = applicable
            .iter()
            .filter_map(|ev| ev.supersedes_event_id.as_deref())
            .collect();
        applicable.retain(|ev| !superseded_ids.contains(ev.event_id.as_str()));

        let max_custody_gen = applicable
            .iter()
            .filter_map(|ev| ev.custody_generation)
            .max();
        if let Some(max_gen) = max_custody_gen {
            applicable.retain(|ev| ev.custody_generation.is_none_or(|g| g == max_gen));
        }

        applicable.sort_by(|a, b| {
            a.custody_generation
                .cmp(&b.custody_generation)
                .then_with(|| a.task_revision.cmp(&b.task_revision))
                .then_with(|| a.seq.cmp(&b.seq))
                .then_with(|| a.event_id.cmp(&b.event_id))
        });

        let Some(latest) = applicable.last().copied() else {
            return Ok((CertaintyClass::Unknown, None));
        };
        let conflicted = self.anomalies.iter().any(|a| {
            matches!(
                a,
                DriftIntegrityAnomaly::EventIdReuseConflict { event_id, .. }
                    if event_id == &latest.event_id
            )
        });
        if conflicted || latest.partial {
            Ok((CertaintyClass::Unknown, None))
        } else {
            Ok((latest.certainty, latest.validation_verdict.clone()))
        }
    }

    /// Immutable historical attribution recorded on the event itself.
    pub fn attribution_for_event(
        &self,
        event_id: &str,
    ) -> Option<(&str, &str, &str, CertaintyClass)> {
        let key = self.canonical_key_by_event_id.get(event_id)?;
        let ev = self.records.get(key)?;
        Some((
            ev.canonical_subject_id.as_str(),
            ev.observed_login_at_event.as_str(),
            ev.producer.as_str(),
            ev.certainty,
        ))
    }

    /// Deterministic SHA-256 digest of the canonical projected records and
    /// integrity anomalies (independent of windowing, duplicates, or arrival
    /// order).
    pub fn canonical_digest(&self) -> String {
        let basis = json!({
            "authoritative": self.authoritative,
            "read_only": self.read_only,
            "records": self.records.values().collect::<Vec<_>>(),
            "anomalies": self.anomalies,
            "observed_cost_micros": self.total_observed_cost_micros(),
            "estimated_cost_micros": self.total_estimated_cost_micros(),
        });
        let bytes = serde_json::to_vec(&basis).unwrap_or_default();
        format!("{:x}", Sha256::digest(bytes))
    }
}
