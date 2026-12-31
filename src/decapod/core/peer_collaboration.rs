//! Portable cross-principal peer collaboration and composed reconciliation
//! through shared governed state without a manager (`#2681`).
//!
//! Architectural invariants:
//! - **Zero new DB, daemon, scheduler, broker, global transcript, or authority role**:
//!   all durable peer handoff, gap proposal, withdrawal, and explicit blocked
//!   records persist exclusively in the canonical `events` table (`events::TODO`
//!   stream) via [`DbBroker`].
//! - **Non-authoritative proposals**: a scoped peer request or knowledge note
//!   NEVER creates custody (`creates_custody = false`), rewrites accepted intent
//!   (`rewrites_intent = false`), grants authority (`grants_authority = false`),
//!   widens scope (`widens_scope = false`), transfers publication rights
//!   (`can_publish = false`), or satisfies a verification check (`satisfies_check = false`).
//! - **Concurrent gap reconciliation with provenance and explicit uncertainty**:
//!   independent peer interpretations are deterministically deduplicated while
//!   retaining every proposer's actor/principal/evidence provenance, preserving
//!   conflicting stances without silently rewriting accepted intent.
//! - **Composed integration verification**: individually green local checks on
//!   separate peer branches NEVER discharge shared/integration obligations when
//!   composed verification fails, is stale/unbound to exact `(head_sha, tree_sha)`,
//!   or omits an accepted behavior — with no hidden oracle and no manager role.
//! - **Epistemic impossibility & cold-session durability**: unsubstantiated peer
//!   impossibility claims are downgraded to non-discharging hypotheses
//!   ([`KnowledgeStatus::ReportedByOtherActor`]), while substantiated explicit
//!   `blocked` dispositions remain unresolved and survive cold session replacement.

use crate::core::broker::DbBroker;
use crate::core::effective_grant::{
    DELEGATION_REVOKE_EVENT_TYPE, DelegationRevocationRecord, extract_delegation_revocations,
    parse_scope_spec,
};
use crate::core::epistemic_claims::KnowledgeStatus;
use crate::core::error::DecapodError;
use crate::core::events::{self, append_on_conn, query_by_event_types_on_conn};
use crate::core::model_assets;
use crate::core::principal_authz::DelegationChain;
use crate::core::time::now_epoch_z;
use crate::core::todo::authoring::is_missing_or_unknown_actor;
use crate::core::todo::todo_db_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const PEER_COLLABORATION_SCHEMA_VERSION: &str = "decapod.peer-collaboration.v1";

pub const PEER_REQUEST_PROPOSE_EVENT_TYPE: &str = "peer.request.propose";
pub const PEER_REQUEST_WITHDRAW_EVENT_TYPE: &str = "peer.request.withdraw";
pub const PEER_GAP_PROPOSE_EVENT_TYPE: &str = "peer.gap.propose";
pub const PEER_OBLIGATION_BLOCKED_EVENT_TYPE: &str = "peer.obligation.blocked";
pub const PEER_OBLIGATION_IMPOSSIBILITY_CLAIM_EVENT_TYPE: &str =
    "peer.obligation.impossibility_claim";

const MAX_BOUNDED_DISCOVERY_LIMIT: usize = 256;

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn sha256_prefixed_json<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("sha256:{}", sha256_hex(&bytes))
}

fn is_valid_sha256_digest(raw: &str) -> bool {
    let hex = raw.trim().strip_prefix("sha256:").unwrap_or(raw.trim());
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_git_oid(raw: &str) -> bool {
    model_assets::valid_revision(raw.trim())
        || (raw.trim().len() == 64 && raw.trim().bytes().all(|b| b.is_ascii_hexdigit()))
}

// ============================================================================
// 1. Scoped Peer Requests (Non-Authoritative Bounded Handoffs)
// ============================================================================

/// Explicit non-transferable publication boundary carried by a peer request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerPublicationRights {
    /// Proposals alone NEVER transfer or grant publication authority (`false`).
    pub can_publish: bool,
    pub requires_exact_candidate_validation: bool,
    pub requires_guarded_publication_path: bool,
    pub allowed_target_branch: String,
}

impl Default for PeerPublicationRights {
    fn default() -> Self {
        Self {
            can_publish: false,
            requires_exact_candidate_validation: true,
            requires_guarded_publication_path: true,
            allowed_target_branch: "master".to_string(),
        }
    }
}

/// Machine-checked non-authority invariants bound to every scoped peer request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerProposalNonAuthorityInvariants {
    pub creates_custody: bool,
    pub rewrites_intent: bool,
    pub grants_authority: bool,
    pub satisfies_check: bool,
    pub widens_scope: bool,
}

impl PeerProposalNonAuthorityInvariants {
    pub fn all_strictly_false(&self) -> bool {
        !self.creates_custody
            && !self.rewrites_intent
            && !self.grants_authority
            && !self.satisfies_check
            && !self.widens_scope
    }
}

/// Concrete verification artifact or check required before the proposed work slice
/// can be considered complete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceEvidenceSpec {
    pub check_id: String,
    pub description: String,
    pub required_artifact_kind: String,
    pub exact_commit_bound: bool,
}

/// Lifecycle state of a scoped peer request persisted in `events::TODO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRequestStatus {
    Open,
    Withdrawn,
    Superseded,
}

/// Input to propose a bounded, non-authoritative scoped peer request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposePeerRequestInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub originating_intent_ref: String,
    pub originating_principal: String,
    pub delegation_chain: DelegationChain,
    pub scope: String,
    pub proposer_actor: String,
    pub epoch: u64,
    pub summary: String,
    pub acceptance_evidence: Vec<AcceptanceEvidenceSpec>,
    #[serde(default)]
    pub stopping_criteria: Vec<String>,
    #[serde(default)]
    pub publication_rights: PeerPublicationRights,
    #[serde(default)]
    pub invariants: PeerProposalNonAuthorityInvariants,
}

/// Persisted bounded peer request descriptor (`decapod.peer-collaboration.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedPeerRequest {
    pub schema_version: String,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub originating_intent_ref: String,
    pub originating_principal: String,
    pub delegation_chain: DelegationChain,
    pub scope: String,
    pub proposer_actor: String,
    pub epoch: u64,
    pub summary: String,
    pub acceptance_evidence: Vec<AcceptanceEvidenceSpec>,
    #[serde(default)]
    pub stopping_criteria: Vec<String>,
    pub publication_rights: PeerPublicationRights,
    pub status: PeerRequestStatus,
    pub invariants: PeerProposalNonAuthorityInvariants,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawal_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn_epoch: Option<u64>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PeerRequestWithdrawalPayload {
    request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    withdrawn_by: String,
    epoch: u64,
    reason: String,
    status: PeerRequestStatus,
}

/// Read-only verification output confirming a peer request is open and preserving
/// its lineage without transferring custody or authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRequestDiscoveryCheck {
    pub request_id: String,
    pub status: PeerRequestStatus,
    pub originating_intent_ref: String,
    pub originating_principal: String,
    pub delegation_chain: DelegationChain,
    pub proposer_actor: String,
    pub request_scope: String,
    pub claiming_actor: String,
    pub claiming_principal: String,
    pub claiming_scope: String,
    pub epoch: u64,
    pub acceptance_evidence: Vec<AcceptanceEvidenceSpec>,
    pub publication_rights: PeerPublicationRights,
    pub custody_source: String,
    pub proposal_grants_authority: bool,
    pub proposal_creates_custody: bool,
    pub proposal_rewrites_intent: bool,
    pub proposal_satisfies_check: bool,
}

fn validate_delegation_chain_for_peer_request(
    chain: &DelegationChain,
    authenticated_actor: &str,
) -> Result<(), DecapodError> {
    if chain.delegated_by_human_principal.trim().is_empty()
        || chain.acting_agent_principal.trim().is_empty()
        || chain.task_id.trim().is_empty()
        || !is_valid_git_oid(&chain.commit_sha)
    {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_INVALID_DELEGATION_CHAIN: delegation_chain requires non-empty human delegator, acting_agent_principal, task_id, and valid commit_sha".into(),
        ));
    }
    if chain.acting_agent_principal != authenticated_actor {
        return Err(DecapodError::ValidationError(format!(
            "AGENT_IDENTITY_FORGED: delegation_chain.acting_agent_principal '{}' does not match authenticated actor '{}'",
            chain.acting_agent_principal, authenticated_actor
        )));
    }
    Ok(())
}

/// Propose a scoped peer request persisted in the existing `events` table (`events::TODO`).
pub fn propose_scoped_peer_request(
    store_root: &Path,
    authenticated_actor: &str,
    input: ProposePeerRequestInput,
) -> Result<ScopedPeerRequest, DecapodError> {
    if is_missing_or_unknown_actor(authenticated_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: authenticated non-unknown actor required to propose peer request".into(),
        ));
    }
    if input.proposer_actor.trim() != authenticated_actor {
        return Err(DecapodError::ValidationError(format!(
            "AGENT_IDENTITY_FORGED: proposer_actor '{}' conflicts with authenticated actor '{}'",
            input.proposer_actor, authenticated_actor
        )));
    }
    if input.originating_intent_ref.trim().is_empty()
        || input.originating_principal.trim().is_empty()
        || input.summary.trim().is_empty()
    {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_MISSING_FIELD: originating_intent_ref, originating_principal, and summary are mandatory".into(),
        ));
    }
    if input.acceptance_evidence.is_empty()
        || input
            .acceptance_evidence
            .iter()
            .any(|ev| ev.check_id.trim().is_empty() || ev.description.trim().is_empty())
    {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_ACCEPTANCE_EVIDENCE_REQUIRED: at least one concrete acceptance_evidence item with non-empty check_id and description is required".into(),
        ));
    }
    if input.publication_rights.can_publish || !input.invariants.all_strictly_false() {
        return Err(DecapodError::ValidationError(
            "PEER_PROPOSAL_AUTHORITY_ESCALATION_FORBIDDEN: a peer request cannot transfer publication rights, create custody, rewrite intent, grant authority, widen scope, or satisfy checks".into(),
        ));
    }
    if input
        .publication_rights
        .allowed_target_branch
        .trim()
        .is_empty()
    {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_MISSING_FIELD: publication_rights.allowed_target_branch must be non-empty".into(),
        ));
    }
    parse_scope_spec(&input.scope).map_err(|r| DecapodError::ValidationError(r.summary()))?;
    validate_delegation_chain_for_peer_request(&input.delegation_chain, authenticated_actor)?;

    let ts = now_epoch_z();
    let request_id = input
        .request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "preq_{}",
                &sha256_hex(
                    serde_json::json!({
                        "ts": ts,
                        "actor": authenticated_actor,
                        "intent": input.originating_intent_ref,
                        "scope": input.scope,
                        "epoch": input.epoch,
                        "summary": input.summary,
                    })
                    .to_string()
                    .as_bytes()
                )[..20]
            )
        });

    let record = ScopedPeerRequest {
        schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
        request_id: request_id.clone(),
        task_id: input
            .task_id
            .or_else(|| Some(input.delegation_chain.task_id.clone())),
        originating_intent_ref: input.originating_intent_ref.trim().to_string(),
        originating_principal: input.originating_principal.trim().to_string(),
        delegation_chain: input.delegation_chain,
        scope: input.scope.trim().to_string(),
        proposer_actor: authenticated_actor.to_string(),
        epoch: input.epoch,
        summary: input.summary.trim().to_string(),
        acceptance_evidence: input.acceptance_evidence,
        stopping_criteria: input.stopping_criteria,
        publication_rights: PeerPublicationRights {
            can_publish: false,
            requires_exact_candidate_validation: true,
            requires_guarded_publication_path: true,
            allowed_target_branch: input
                .publication_rights
                .allowed_target_branch
                .trim()
                .to_string(),
        },
        status: PeerRequestStatus::Open,
        invariants: PeerProposalNonAuthorityInvariants::default(),
        withdrawal_reason: None,
        withdrawn_by: None,
        withdrawn_epoch: None,
        created_at: ts.clone(),
    };

    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    broker.with_transaction(
        &db_path,
        authenticated_actor,
        None,
        "peer.request.propose",
        |conn| {
            let event = serde_json::json!({
                "ts": ts,
                "event_id": format!("ev_{request_id}"),
                "event_type": PEER_REQUEST_PROPOSE_EVENT_TYPE,
                "status": "success",
                "task_id": record.task_id,
                "actor": authenticated_actor,
                "payload": record,
            });
            append_on_conn(conn, events::TODO, &event)?;
            Ok(())
        },
    )?;

    Ok(record)
}

/// Withdraw an open scoped peer request so peers fail closed on revoked/withdrawn scope.
pub fn withdraw_scoped_peer_request(
    store_root: &Path,
    authenticated_actor: &str,
    request_id: &str,
    epoch: u64,
    reason: &str,
) -> Result<ScopedPeerRequest, DecapodError> {
    if is_missing_or_unknown_actor(authenticated_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: authenticated non-unknown actor required to withdraw peer request".into(),
        ));
    }
    if request_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_MISSING_FIELD: request_id and reason are required".into(),
        ));
    }

    let ts = now_epoch_z();
    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    broker.with_transaction(&db_path, authenticated_actor, None, "peer.request.withdraw", |conn| {
        let mut requests = load_peer_requests_on_conn(conn)?;
        let Some(mut existing) = requests.remove(request_id) else {
            return Err(DecapodError::NotFound(format!(
                "Peer request '{request_id}' not found"
            )));
        };
        let authorized = existing.proposer_actor == authenticated_actor
            || existing.originating_principal == authenticated_actor
            || existing.delegation_chain.delegated_by_human_principal == authenticated_actor;
        if !authorized {
            return Err(DecapodError::ValidationError(format!(
                "PEER_REQUEST_WITHDRAW_UNAUTHORIZED: actor '{authenticated_actor}' cannot withdraw request '{}' proposed by '{}'",
                existing.request_id, existing.proposer_actor
            )));
        }
        if epoch < existing.epoch {
            return Err(DecapodError::ValidationError(format!(
                "PEER_REQUEST_STALE_EPOCH: withdrawal epoch {epoch} < request epoch {}",
                existing.epoch
            )));
        }

        let payload = PeerRequestWithdrawalPayload {
            request_id: existing.request_id.clone(),
            task_id: existing.task_id.clone(),
            withdrawn_by: authenticated_actor.to_string(),
            epoch,
            reason: reason.trim().to_string(),
            status: PeerRequestStatus::Withdrawn,
        };
        let ev_id = format!(
            "pwdr_{}",
            &sha256_hex(
                format!("{}:{}:{}:{}", existing.request_id, authenticated_actor, epoch, ts)
                    .as_bytes()
            )[..20]
        );
        let event = serde_json::json!({
            "ts": ts,
            "event_id": ev_id,
            "event_type": PEER_REQUEST_WITHDRAW_EVENT_TYPE,
            "status": "success",
            "task_id": existing.task_id,
            "actor": authenticated_actor,
            "payload": payload,
        });
        append_on_conn(conn, events::TODO, &event)?;

        existing.status = PeerRequestStatus::Withdrawn;
        existing.withdrawal_reason = Some(reason.trim().to_string());
        existing.withdrawn_by = Some(authenticated_actor.to_string());
        existing.withdrawn_epoch = Some(epoch);
        Ok(existing)
    })
}

fn load_peer_requests_on_conn(
    conn: &crate::core::db::Connection,
) -> Result<BTreeMap<String, ScopedPeerRequest>, DecapodError> {
    let raw_events = query_by_event_types_on_conn(
        conn,
        events::TODO,
        &[
            PEER_REQUEST_PROPOSE_EVENT_TYPE,
            PEER_REQUEST_WITHDRAW_EVENT_TYPE,
        ],
    )?;
    let mut map: BTreeMap<String, ScopedPeerRequest> = BTreeMap::new();
    for ev in raw_events {
        let payload = ev.payload.get("payload").unwrap_or(&ev.payload);
        if ev.event_type == PEER_REQUEST_PROPOSE_EVENT_TYPE {
            if let Ok(req) = serde_json::from_value::<ScopedPeerRequest>(payload.clone()) {
                map.insert(req.request_id.clone(), req);
            }
        } else if ev.event_type == PEER_REQUEST_WITHDRAW_EVENT_TYPE
            && let Ok(w) = serde_json::from_value::<PeerRequestWithdrawalPayload>(payload.clone())
            && let Some(entry) = map.get_mut(&w.request_id)
        {
            entry.status = w.status;
            entry.withdrawal_reason = Some(w.reason);
            entry.withdrawn_by = Some(w.withdrawn_by);
            entry.withdrawn_epoch = Some(w.epoch);
        }
    }
    Ok(map)
}

/// Bounded discovery of persisted peer requests (`events::TODO`) without creating
/// custody or granting authority.
pub fn list_peer_requests(
    store_root: &Path,
    open_only: bool,
    limit: usize,
) -> Result<Vec<ScopedPeerRequest>, DecapodError> {
    let bounded_limit = limit.clamp(1, MAX_BOUNDED_DISCOVERY_LIMIT);
    let todo_db = todo_db_path(store_root);
    if !todo_db.exists() {
        return Ok(Vec::new());
    }
    let map = crate::core::db::with_local_readonly_bounded(
        &todo_db,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "peer.request.list",
        "Retry `peer.request.list` once concurrent Local datastore transactions finish.",
        load_peer_requests_on_conn,
    )?;
    let mut items: Vec<ScopedPeerRequest> = map
        .into_values()
        .filter(|r| !open_only || r.status == PeerRequestStatus::Open)
        .collect();
    items.sort_by(|a, b| (a.epoch, &a.request_id).cmp(&(b.epoch, &b.request_id)));
    items.truncate(bounded_limit);
    Ok(items)
}

/// Bounded discovery of currently `Open` scoped peer requests.
pub fn list_open_peer_requests(
    store_root: &Path,
    limit: usize,
) -> Result<Vec<ScopedPeerRequest>, DecapodError> {
    list_peer_requests(store_root, true, limit)
}

/// Verify that a discovered peer request is still active (not withdrawn/superseded)
/// before a peer claims complementary work strictly under its own existing custody.
pub fn verify_peer_request_active_for_claim(
    store_root: &Path,
    request_id: &str,
    claiming_actor: &str,
    claiming_principal: &str,
    claiming_scope: &str,
) -> Result<PeerRequestDiscoveryCheck, DecapodError> {
    if is_missing_or_unknown_actor(claiming_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: claiming_actor must be a concrete authenticated identity"
                .into(),
        ));
    }
    if claiming_principal.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "PEER_REQUEST_MISSING_FIELD: claiming_principal is required".into(),
        ));
    }
    parse_scope_spec(claiming_scope).map_err(|r| DecapodError::ValidationError(r.summary()))?;

    let all = list_peer_requests(store_root, false, MAX_BOUNDED_DISCOVERY_LIMIT)?;
    let Some(req) = all.into_iter().find(|r| r.request_id == request_id) else {
        return Err(DecapodError::NotFound(format!(
            "Peer request '{request_id}' not found"
        )));
    };
    if req.status != PeerRequestStatus::Open {
        return Err(DecapodError::ValidationError(format!(
            "PEER_REQUEST_WITHDRAWN: peer request '{}' is {:?} (reason={:?}, withdrawn_by={:?})",
            req.request_id, req.status, req.withdrawal_reason, req.withdrawn_by
        )));
    }
    Ok(PeerRequestDiscoveryCheck {
        request_id: req.request_id,
        status: req.status,
        originating_intent_ref: req.originating_intent_ref,
        originating_principal: req.originating_principal,
        delegation_chain: req.delegation_chain,
        proposer_actor: req.proposer_actor,
        request_scope: req.scope,
        claiming_actor: claiming_actor.to_string(),
        claiming_principal: claiming_principal.to_string(),
        claiming_scope: claiming_scope.to_string(),
        epoch: req.epoch,
        acceptance_evidence: req.acceptance_evidence,
        publication_rights: req.publication_rights,
        custody_source: "claiming_actor_own_grant".to_string(),
        proposal_grants_authority: false,
        proposal_creates_custody: false,
        proposal_rewrites_intent: false,
        proposal_satisfies_check: false,
    })
}

// ============================================================================
// 2. Concurrent Obligation / Gap Proposal Reconciler
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapClassification {
    MapsToAcceptedCriterion,
    PolicyRequiredGap,
    DuplicateMerged,
    ConflictExplicitUncertainty,
    OutOfScopeProposalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedCriterion {
    pub criterion_id: String,
    pub intent_ref: String,
    pub summary: String,
    #[serde(default)]
    pub required_behaviors: BTreeSet<String>,
    #[serde(default)]
    pub allowed_scopes: BTreeSet<String>,
    /// Explicit named independent results required by accepted intent before
    /// shared obligations can be discharged. Empty preserves behavior-only criteria.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub required_results: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyGapRule {
    pub rule_id: String,
    pub gap_key: String,
    pub required_evidence: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerGapProposal {
    pub proposal_id: String,
    pub intent_ref: String,
    pub gap_key: String,
    pub proposed_obligation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_criterion_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_rule_id: Option<String>,
    pub scope: String,
    pub proposer_actor: String,
    pub proposer_principal: String,
    pub epoch: u64,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpretation_stance: Option<String>,
    #[serde(default)]
    pub attempts_intent_rewrite: bool,
    #[serde(default)]
    pub attempts_authority_grant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictingInterpretation {
    pub proposal_id: String,
    pub proposer_actor: String,
    pub proposer_principal: String,
    pub stance: String,
    pub proposed_obligation: String,
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciledGapItem {
    pub canonical_gap_key: String,
    pub classification: GapClassification,
    pub matched_criterion_id: Option<String>,
    pub matched_policy_rule_id: Option<String>,
    pub canonical_proposal_id: String,
    pub merged_duplicate_proposal_ids: Vec<String>,
    pub proposer_actors: Vec<String>,
    pub principals: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub conflicting_interpretations: Vec<ConflictingInterpretation>,
    pub uncertainty_preserved: bool,
    pub creates_authority: bool,
    pub rewrites_intent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapProposalDisposition {
    pub proposal_id: String,
    pub canonical_gap_key: String,
    pub proposer_actor: String,
    pub proposer_principal: String,
    pub classification: GapClassification,
    pub deduplicated_into: Option<String>,
    pub refused_intent_rewrite: bool,
    pub refused_authority_grant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapReconciliationReport {
    pub schema_version: String,
    pub accepted_intent_ref: String,
    pub total_proposals: usize,
    pub deduplicated_gap_count: usize,
    pub merged_duplicate_count: usize,
    pub conflict_count: usize,
    pub has_unresolved_conflicts: bool,
    /// Invariant: ALWAYS `false`. Peer gap proposals never silently rewrite accepted intent.
    pub rewrote_accepted_intent: bool,
    /// Invariant: ALWAYS `false`. Reconciliation never grants authority or custody.
    pub granted_authority: bool,
    pub refused_intent_rewrite_ids: Vec<String>,
    pub refused_authority_grant_ids: Vec<String>,
    pub reconciled_gaps: Vec<ReconciledGapItem>,
    pub proposal_dispositions: Vec<GapProposalDisposition>,
    pub report_digest: String,
}

/// Persist a peer gap/obligation proposal in `events::TODO` as `peer.gap.propose`.
pub fn record_gap_proposal(
    store_root: &Path,
    authenticated_actor: &str,
    proposal: &PeerGapProposal,
) -> Result<PeerGapProposal, DecapodError> {
    if is_missing_or_unknown_actor(authenticated_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: authenticated non-unknown actor required to propose gap".into(),
        ));
    }
    if proposal.proposer_actor.trim() != authenticated_actor {
        return Err(DecapodError::ValidationError(format!(
            "AGENT_IDENTITY_FORGED: proposer_actor '{}' conflicts with authenticated actor '{}'",
            proposal.proposer_actor, authenticated_actor
        )));
    }
    if proposal.proposal_id.trim().is_empty()
        || proposal.intent_ref.trim().is_empty()
        || proposal.gap_key.trim().is_empty()
        || proposal.proposed_obligation.trim().is_empty()
        || proposal.proposer_principal.trim().is_empty()
    {
        return Err(DecapodError::ValidationError(
            "PEER_GAP_MISSING_FIELD: proposal_id, intent_ref, gap_key, proposed_obligation, and proposer_principal are required".into(),
        ));
    }

    let ts = now_epoch_z();
    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    broker.with_transaction(
        &db_path,
        authenticated_actor,
        None,
        "peer.gap.propose",
        |conn| {
            let ev_id = format!(
                "pgap_{}",
                &sha256_hex(
                    format!("{}:{}:{}", proposal.proposal_id, authenticated_actor, ts).as_bytes()
                )[..20]
            );
            let event = serde_json::json!({
                "ts": ts,
                "event_id": ev_id,
                "event_type": PEER_GAP_PROPOSE_EVENT_TYPE,
                "status": "success",
                "task_id": proposal.intent_ref,
                "actor": authenticated_actor,
                "payload": proposal,
            });
            append_on_conn(conn, events::TODO, &event)?;
            Ok(())
        },
    )?;

    Ok(proposal.clone())
}

/// Read persisted peer gap proposals from `events::TODO`.
pub fn list_gap_proposals(
    store_root: &Path,
    intent_ref: Option<&str>,
) -> Result<Vec<PeerGapProposal>, DecapodError> {
    let todo_db = todo_db_path(store_root);
    if !todo_db.exists() {
        return Ok(Vec::new());
    }
    let raw = crate::core::db::with_local_readonly_bounded(
        &todo_db,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "peer.gap.list",
        "Retry `peer.gap.list` once concurrent Local datastore transactions finish.",
        |conn| query_by_event_types_on_conn(conn, events::TODO, &[PEER_GAP_PROPOSE_EVENT_TYPE]),
    )?;
    let mut out = Vec::new();
    for ev in raw {
        let payload = ev.payload.get("payload").unwrap_or(&ev.payload);
        if let Ok(prop) = serde_json::from_value::<PeerGapProposal>(payload.clone())
            && intent_ref.is_none_or(|r| prop.intent_ref == r)
        {
            out.push(prop);
        }
    }
    out.sort_by(|a, b| (a.epoch, &a.proposal_id).cmp(&(b.epoch, &b.proposal_id)));
    Ok(out)
}

/// Deterministically reconcile concurrent independent peer gap/obligation proposals
/// against accepted intent criteria and policy rules.
pub fn reconcile_gap_proposals(
    accepted_intent_ref: &str,
    accepted_criteria: &[AcceptedCriterion],
    policy_rules: &[PolicyGapRule],
    proposals: &[PeerGapProposal],
) -> GapReconciliationReport {
    let mut grouped: BTreeMap<String, Vec<&PeerGapProposal>> = BTreeMap::new();
    for p in proposals {
        let canonical_key = p.gap_key.trim().to_ascii_lowercase();
        grouped.entry(canonical_key).or_default().push(p);
    }

    let mut reconciled_gaps = Vec::new();
    let mut proposal_dispositions = Vec::new();
    let mut refused_intent_rewrite_ids = BTreeSet::new();
    let mut refused_authority_grant_ids = BTreeSet::new();
    let mut merged_duplicate_count = 0usize;
    let mut conflict_count = 0usize;

    for (canonical_key, mut group) in grouped {
        group.sort_by(|a, b| (a.epoch, &a.proposal_id).cmp(&(b.epoch, &b.proposal_id)));

        let mut actors = BTreeSet::new();
        let mut principals = BTreeSet::new();
        let mut evidence = BTreeSet::new();
        let mut stances: BTreeSet<String> = BTreeSet::new();
        let mut normalized_obligations: BTreeSet<String> = BTreeSet::new();
        let mut target_criteria: BTreeSet<String> = BTreeSet::new();

        for p in &group {
            actors.insert(p.proposer_actor.clone());
            principals.insert(p.proposer_principal.clone());
            for ev in &p.evidence_refs {
                if !ev.trim().is_empty() {
                    evidence.insert(ev.trim().to_string());
                }
            }
            if let Some(st) = p.interpretation_stance.as_deref().map(str::trim)
                && !st.is_empty()
            {
                stances.insert(st.to_ascii_lowercase());
            }
            normalized_obligations.insert(p.proposed_obligation.trim().to_ascii_lowercase());
            if let Some(cid) = p.target_criterion_id.as_deref().map(str::trim)
                && !cid.is_empty()
            {
                target_criteria.insert(cid.to_string());
            }
            if p.attempts_intent_rewrite || p.intent_ref.trim() != accepted_intent_ref.trim() {
                refused_intent_rewrite_ids.insert(p.proposal_id.clone());
            }
            if p.attempts_authority_grant {
                refused_authority_grant_ids.insert(p.proposal_id.clone());
            }
        }

        let has_conflict = stances.len() > 1
            || target_criteria.len() > 1
            || (stances.is_empty() && normalized_obligations.len() > 1);

        let canonical_proposal = group[0];
        let matched_criterion = group.iter().find_map(|p| {
            let cid = p.target_criterion_id.as_deref()?;
            accepted_criteria.iter().find(|c| {
                c.criterion_id == cid
                    && c.intent_ref == accepted_intent_ref
                    && (c.allowed_scopes.is_empty() || c.allowed_scopes.contains(p.scope.trim()))
            })
        });
        let matched_policy = group.iter().find_map(|p| {
            policy_rules.iter().find(|rule| {
                p.policy_rule_id.as_deref() == Some(rule.rule_id.as_str())
                    || rule.gap_key.trim().eq_ignore_ascii_case(&canonical_key)
            })
        });

        let base_classification = if has_conflict {
            conflict_count += 1;
            GapClassification::ConflictExplicitUncertainty
        } else if group
            .iter()
            .all(|p| p.intent_ref.trim() != accepted_intent_ref.trim() || p.attempts_intent_rewrite)
        {
            GapClassification::OutOfScopeProposalOnly
        } else if matched_criterion.is_some() {
            GapClassification::MapsToAcceptedCriterion
        } else if matched_policy.is_some() {
            GapClassification::PolicyRequiredGap
        } else {
            GapClassification::OutOfScopeProposalOnly
        };

        let mut conflicting_interpretations = Vec::new();
        let mut merged_duplicate_proposal_ids = Vec::new();

        if has_conflict {
            for p in &group {
                conflicting_interpretations.push(ConflictingInterpretation {
                    proposal_id: p.proposal_id.clone(),
                    proposer_actor: p.proposer_actor.clone(),
                    proposer_principal: p.proposer_principal.clone(),
                    stance: p
                        .interpretation_stance
                        .clone()
                        .unwrap_or_else(|| p.proposed_obligation.clone()),
                    proposed_obligation: p.proposed_obligation.clone(),
                    evidence_refs: p.evidence_refs.clone(),
                });
                proposal_dispositions.push(GapProposalDisposition {
                    proposal_id: p.proposal_id.clone(),
                    canonical_gap_key: canonical_key.clone(),
                    proposer_actor: p.proposer_actor.clone(),
                    proposer_principal: p.proposer_principal.clone(),
                    classification: GapClassification::ConflictExplicitUncertainty,
                    deduplicated_into: None,
                    refused_intent_rewrite: p.attempts_intent_rewrite
                        || p.intent_ref.trim() != accepted_intent_ref.trim(),
                    refused_authority_grant: p.attempts_authority_grant,
                });
            }
        } else {
            for (idx, p) in group.iter().enumerate() {
                if idx == 0 {
                    proposal_dispositions.push(GapProposalDisposition {
                        proposal_id: p.proposal_id.clone(),
                        canonical_gap_key: canonical_key.clone(),
                        proposer_actor: p.proposer_actor.clone(),
                        proposer_principal: p.proposer_principal.clone(),
                        classification: base_classification,
                        deduplicated_into: None,
                        refused_intent_rewrite: p.attempts_intent_rewrite
                            || p.intent_ref.trim() != accepted_intent_ref.trim(),
                        refused_authority_grant: p.attempts_authority_grant,
                    });
                } else {
                    merged_duplicate_count += 1;
                    merged_duplicate_proposal_ids.push(p.proposal_id.clone());
                    proposal_dispositions.push(GapProposalDisposition {
                        proposal_id: p.proposal_id.clone(),
                        canonical_gap_key: canonical_key.clone(),
                        proposer_actor: p.proposer_actor.clone(),
                        proposer_principal: p.proposer_principal.clone(),
                        classification: GapClassification::DuplicateMerged,
                        deduplicated_into: Some(canonical_proposal.proposal_id.clone()),
                        refused_intent_rewrite: p.attempts_intent_rewrite
                            || p.intent_ref.trim() != accepted_intent_ref.trim(),
                        refused_authority_grant: p.attempts_authority_grant,
                    });
                }
            }
        }

        reconciled_gaps.push(ReconciledGapItem {
            canonical_gap_key: canonical_key,
            classification: base_classification,
            matched_criterion_id: matched_criterion.map(|c| c.criterion_id.clone()),
            matched_policy_rule_id: matched_policy.map(|r| r.rule_id.clone()),
            canonical_proposal_id: canonical_proposal.proposal_id.clone(),
            merged_duplicate_proposal_ids,
            proposer_actors: actors.into_iter().collect(),
            principals: principals.into_iter().collect(),
            evidence_refs: evidence.into_iter().collect(),
            conflicting_interpretations,
            uncertainty_preserved: has_conflict,
            creates_authority: false,
            rewrites_intent: false,
        });
    }

    proposal_dispositions.sort_by(|a, b| a.proposal_id.cmp(&b.proposal_id));

    let mut report = GapReconciliationReport {
        schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
        accepted_intent_ref: accepted_intent_ref.to_string(),
        total_proposals: proposals.len(),
        deduplicated_gap_count: reconciled_gaps.len(),
        merged_duplicate_count,
        conflict_count,
        has_unresolved_conflicts: conflict_count > 0,
        rewrote_accepted_intent: false,
        granted_authority: false,
        refused_intent_rewrite_ids: refused_intent_rewrite_ids.into_iter().collect(),
        refused_authority_grant_ids: refused_authority_grant_ids.into_iter().collect(),
        reconciled_gaps,
        proposal_dispositions,
        report_digest: String::new(),
    };
    report.report_digest = sha256_prefixed_json(&report);
    report
}

// ============================================================================
// 3. Composed Integration Verification Evaluator
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckEvidence {
    pub check_id: String,
    pub passed: bool,
    pub commit_sha: String,
    pub tree_sha: String,
    pub evidence_ref: String,
    #[serde(default)]
    pub verified_behaviors: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContributionResultStatus {
    #[default]
    Active,
    Superseded,
}

fn is_active_result_status(status: &ContributionResultStatus) -> bool {
    *status == ContributionResultStatus::Active
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerContribution {
    pub actor_id: String,
    pub principal_id: String,
    pub task_id: String,
    pub head_sha: String,
    pub tree_sha: String,
    pub local_checks: Vec<CheckEvidence>,
    /// Optional named independent result fulfilled by this contribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_id: Option<String>,
    /// Lifecycle status of this contribution's result (active vs superseded).
    #[serde(default, skip_serializing_if = "is_active_result_status")]
    pub result_status: ContributionResultStatus,
    /// Optional intent ref this contribution was produced against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_ref: Option<String>,
    /// Optional base commit SHA this contribution was produced against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Optional composed candidate head SHA this contribution targets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_head_sha: Option<String>,
    /// Optional prior head SHA explicitly superseded by an authorized replacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_head_sha: Option<String>,
    /// Optional authorization reference permitting this contribution to replace
    /// a prior/superseded contribution for the same required result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_replacement_ref: Option<String>,
}

/// Explicit principal-authorized change to the required result set bound to
/// accepted intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentResultAmendment {
    pub amendment_id: String,
    pub intent_ref: String,
    pub authorized_by_principal: String,
    pub authorization_ref: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub removed_required_results: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub added_required_results: BTreeSet<String>,
    pub reason: String,
}

/// Explicit principal-authorized resolution selecting one active contribution
/// when multiple conflicting results exist for the same required result ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultConflictResolution {
    pub resolution_id: String,
    pub intent_ref: String,
    pub result_id: String,
    pub selected_head_sha: String,
    pub resolved_by_principal: String,
    pub resolution_ref: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposedCandidate {
    pub intent_ref: String,
    pub base_sha: String,
    pub composed_head_sha: String,
    pub composed_tree_sha: String,
    pub composed_checks: Vec<CheckEvidence>,
    pub accepted_criteria: Vec<AcceptedCriterion>,
    #[serde(default)]
    pub observed_composed_behaviors: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intent_amendments: Vec<IntentResultAmendment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub result_conflict_resolutions: Vec<ResultConflictResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ComposedVerificationViolation {
    EmptyContributions,
    InvalidCandidateBinding {
        detail: String,
    },
    LocalChecksInsufficientAlone {
        detail: String,
    },
    StaleComposedCheckBinding {
        check_id: String,
        expected_head_sha: String,
        expected_tree_sha: String,
        observed_head_sha: String,
        observed_tree_sha: String,
    },
    GreenLocalBrokenIntegration {
        all_local_checks_green: bool,
        failing_composed_checks: Vec<String>,
        missing_composed_checks: bool,
    },
    OmittedAcceptedBehavior {
        criterion_id: String,
        missing_behaviors: Vec<String>,
    },
    MissingRequiredResult {
        result_id: String,
        detail: String,
    },
    SupersededRequiredResult {
        result_id: String,
        task_id: String,
        actor_id: String,
        head_sha: String,
    },
    StaleRequiredResultCandidate {
        result_id: String,
        task_id: String,
        actor_id: String,
        reason: String,
    },
    ConflictingRequiredResults {
        result_id: String,
        candidate_heads: Vec<String>,
        actor_ids: Vec<String>,
    },
    UnauthorizedIntentAmendment {
        amendment_id: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedIntentChangeDiagnostic {
    pub amendment_id: String,
    pub authorized_by_principal: String,
    pub authorization_ref: String,
    pub removed_required_results: Vec<String>,
    pub added_required_results: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionalResultDiagnostic {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_id: Option<String>,
    pub task_id: String,
    pub actor_id: String,
    pub head_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredResultsDiagnostics {
    pub accepted_intent_required_results: Vec<String>,
    pub effective_required_results: Vec<String>,
    pub satisfied_required_results: Vec<String>,
    pub missing_required_results: Vec<String>,
    pub optional_results: Vec<OptionalResultDiagnostic>,
    pub authorized_intent_changes: Vec<AuthorizedIntentChangeDiagnostic>,
    pub rejected_intent_amendment_ids: Vec<String>,
    pub authorized_replacements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposedIntegrationVerdict {
    pub schema_version: String,
    pub intent_ref: String,
    pub passed: bool,
    pub can_discharge_shared_obligations: bool,
    /// Invariant: ALWAYS `false`. Individually green local checks alone NEVER discharge shared obligations.
    pub local_checks_alone_discharged: bool,
    /// Invariant: ALWAYS `false`. Verification relies exclusively on explicit accepted criteria & composed checks.
    pub hidden_oracle_used: bool,
    /// Invariant: ALWAYS `false`. No manager/planner authority seat is introduced.
    pub manager_role_required: bool,
    pub all_local_checks_green: bool,
    pub exact_composed_checks_passed: usize,
    pub exact_composed_checks_failed: usize,
    pub contributor_actors: Vec<String>,
    pub contributor_principals: Vec<String>,
    pub base_sha: String,
    pub composed_head_sha: String,
    pub composed_tree_sha: String,
    pub violations: Vec<ComposedVerificationViolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_results_diagnostics: Option<RequiredResultsDiagnostics>,
    pub verdict_digest: String,
}

fn contribution_staleness_reason(
    contrib: &PeerContribution,
    candidate: &ComposedCandidate,
) -> Option<String> {
    if is_missing_or_unknown_actor(&contrib.actor_id)
        || contrib.principal_id.trim().is_empty()
        || contrib.task_id.trim().is_empty()
    {
        return Some("contribution is missing concrete actor, principal, or task identity".into());
    }
    if !is_valid_git_oid(&contrib.head_sha) || !is_valid_git_oid(&contrib.tree_sha) {
        return Some("contribution head_sha or tree_sha is not a valid git OID".into());
    }
    if let Some(ref contrib_intent) = contrib.intent_ref
        && contrib_intent.trim() != candidate.intent_ref.trim()
    {
        return Some(format!(
            "contribution intent_ref '{}' does not match candidate intent_ref '{}'",
            contrib_intent.trim(),
            candidate.intent_ref.trim()
        ));
    }
    if let Some(ref contrib_base) = contrib.base_sha
        && contrib_base.trim() != candidate.base_sha.trim()
    {
        return Some(format!(
            "contribution base_sha '{}' is stale for candidate base_sha '{}'",
            contrib_base.trim(),
            candidate.base_sha.trim()
        ));
    }
    if let Some(ref target_head) = contrib.candidate_head_sha
        && target_head.trim() != candidate.composed_head_sha.trim()
    {
        return Some(format!(
            "contribution candidate_head_sha '{}' is stale for composed_head_sha '{}'",
            target_head.trim(),
            candidate.composed_head_sha.trim()
        ));
    }
    if contrib.local_checks.is_empty() {
        return Some("contribution carries no local check evidence".into());
    }
    for chk in &contrib.local_checks {
        if !chk.passed {
            return Some(format!(
                "contribution local check '{}' did not pass",
                chk.check_id
            ));
        }
        if chk.commit_sha != contrib.head_sha || chk.tree_sha != contrib.tree_sha {
            return Some(format!(
                "contribution local check '{}' is bound to stale ({}, {}) instead of ({}, {})",
                chk.check_id, chk.commit_sha, chk.tree_sha, contrib.head_sha, contrib.tree_sha
            ));
        }
        if chk.evidence_ref.trim().is_empty() {
            return Some(format!(
                "contribution local check '{}' is missing evidence_ref",
                chk.check_id
            ));
        }
    }
    None
}

/// Evaluate multiple independent peer contributions against an exact composed
/// candidate `(base_sha, composed_head_sha, composed_tree_sha)`.
///
/// Explicitly fails closed when local checks are individually green yet composed
/// integration checks are missing, stale, failing, omit an accepted behavior, or
/// leave any intent-required independent result missing, superseded, stale, or
/// unresolved in conflict.
pub fn evaluate_composed_integration(
    contributions: &[PeerContribution],
    candidate: &ComposedCandidate,
) -> ComposedIntegrationVerdict {
    let mut violations = Vec::new();
    if contributions.is_empty() {
        violations.push(ComposedVerificationViolation::EmptyContributions);
    }
    if candidate.intent_ref.trim().is_empty()
        || !is_valid_git_oid(&candidate.base_sha)
        || !is_valid_git_oid(&candidate.composed_head_sha)
        || !is_valid_git_oid(&candidate.composed_tree_sha)
    {
        violations.push(ComposedVerificationViolation::InvalidCandidateBinding {
            detail: "intent_ref, base_sha, composed_head_sha, and composed_tree_sha must be valid exact bindings".into(),
        });
    }

    let mut contributor_actors = BTreeSet::new();
    let mut contributor_principals = BTreeSet::new();
    let mut all_local_checks_green = !contributions.is_empty();

    for contrib in contributions {
        contributor_actors.insert(contrib.actor_id.clone());
        contributor_principals.insert(contrib.principal_id.clone());
        if contrib.local_checks.is_empty()
            || !is_valid_git_oid(&contrib.head_sha)
            || !is_valid_git_oid(&contrib.tree_sha)
        {
            all_local_checks_green = false;
            continue;
        }
        for chk in &contrib.local_checks {
            let exact_local = chk.passed
                && chk.commit_sha == contrib.head_sha
                && chk.tree_sha == contrib.tree_sha
                && !chk.evidence_ref.trim().is_empty();
            if !exact_local {
                all_local_checks_green = false;
            }
        }
    }

    let mut sorted_composed_checks: Vec<&CheckEvidence> =
        candidate.composed_checks.iter().collect();
    sorted_composed_checks.sort_by(|a, b| {
        (
            &a.check_id,
            &a.commit_sha,
            &a.tree_sha,
            &a.evidence_ref,
            a.passed,
        )
            .cmp(&(
                &b.check_id,
                &b.commit_sha,
                &b.tree_sha,
                &b.evidence_ref,
                b.passed,
            ))
    });

    let mut exact_composed_passed = 0usize;
    let mut exact_composed_failed = 0usize;
    let mut failing_composed_checks = BTreeSet::new();
    let mut verified_composed_behaviors = candidate.observed_composed_behaviors.clone();

    for chk in sorted_composed_checks {
        if chk.commit_sha != candidate.composed_head_sha
            || chk.tree_sha != candidate.composed_tree_sha
            || chk.evidence_ref.trim().is_empty()
        {
            violations.push(ComposedVerificationViolation::StaleComposedCheckBinding {
                check_id: chk.check_id.clone(),
                expected_head_sha: candidate.composed_head_sha.clone(),
                expected_tree_sha: candidate.composed_tree_sha.clone(),
                observed_head_sha: chk.commit_sha.clone(),
                observed_tree_sha: chk.tree_sha.clone(),
            });
            continue;
        }
        if chk.passed {
            exact_composed_passed += 1;
            verified_composed_behaviors.extend(chk.verified_behaviors.iter().cloned());
        } else {
            exact_composed_failed += 1;
            failing_composed_checks.insert(chk.check_id.clone());
        }
    }

    let missing_composed_checks = exact_composed_passed == 0 && exact_composed_failed == 0;
    if missing_composed_checks || exact_composed_failed > 0 {
        violations.push(ComposedVerificationViolation::GreenLocalBrokenIntegration {
            all_local_checks_green,
            failing_composed_checks: failing_composed_checks.into_iter().collect(),
            missing_composed_checks,
        });
        if all_local_checks_green {
            violations.push(ComposedVerificationViolation::LocalChecksInsufficientAlone {
                detail: "individually green peer local checks cannot discharge shared/integration obligations without passing exact composed verification".into(),
            });
        }
    }

    let mut sorted_criteria: Vec<&AcceptedCriterion> = candidate.accepted_criteria.iter().collect();
    sorted_criteria.sort_by(|a, b| a.criterion_id.cmp(&b.criterion_id));

    let mut accepted_intent_required_results = BTreeSet::new();
    for criterion in &sorted_criteria {
        if criterion.intent_ref != candidate.intent_ref {
            continue;
        }
        for req in &criterion.required_results {
            let trimmed = req.trim();
            if !trimmed.is_empty() {
                accepted_intent_required_results.insert(trimmed.to_string());
            }
        }
        let missing: Vec<String> = criterion
            .required_behaviors
            .iter()
            .filter(|b| !verified_composed_behaviors.contains(*b))
            .cloned()
            .collect();
        if !missing.is_empty() {
            violations.push(ComposedVerificationViolation::OmittedAcceptedBehavior {
                criterion_id: criterion.criterion_id.clone(),
                missing_behaviors: missing,
            });
        }
    }

    let any_named_result_signal = !accepted_intent_required_results.is_empty()
        || !candidate.intent_amendments.is_empty()
        || !candidate.result_conflict_resolutions.is_empty()
        || contributions.iter().any(|c| {
            c.result_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
        });

    let required_results_diagnostics = if any_named_result_signal {
        let mut effective_required_results = accepted_intent_required_results.clone();
        let mut authorized_intent_changes = Vec::new();
        let mut rejected_intent_amendment_ids = BTreeSet::new();

        let mut sorted_amendments: Vec<&IntentResultAmendment> =
            candidate.intent_amendments.iter().collect();
        sorted_amendments.sort_by(|a, b| {
            (&a.amendment_id, &a.intent_ref, &a.authorization_ref).cmp(&(
                &b.amendment_id,
                &b.intent_ref,
                &b.authorization_ref,
            ))
        });

        for amendment in sorted_amendments {
            let valid = !amendment.amendment_id.trim().is_empty()
                && amendment.intent_ref.trim() == candidate.intent_ref.trim()
                && !amendment.authorized_by_principal.trim().is_empty()
                && !is_missing_or_unknown_actor(&amendment.authorized_by_principal)
                && !amendment.authorization_ref.trim().is_empty()
                && !amendment.reason.trim().is_empty();
            if !valid {
                let id = if amendment.amendment_id.trim().is_empty() {
                    "<unnamed-amendment>".to_string()
                } else {
                    amendment.amendment_id.trim().to_string()
                };
                rejected_intent_amendment_ids.insert(id.clone());
                violations.push(ComposedVerificationViolation::UnauthorizedIntentAmendment {
                    amendment_id: id,
                    detail: "intent amendment requires matching intent_ref, concrete authorized_by_principal, authorization_ref, and reason".into(),
                });
                continue;
            }
            let mut removed = BTreeSet::new();
            for r in &amendment.removed_required_results {
                let trimmed = r.trim();
                if !trimmed.is_empty() {
                    effective_required_results.remove(trimmed);
                    removed.insert(trimmed.to_string());
                }
            }
            let mut added = BTreeSet::new();
            for r in &amendment.added_required_results {
                let trimmed = r.trim();
                if !trimmed.is_empty() {
                    effective_required_results.insert(trimmed.to_string());
                    added.insert(trimmed.to_string());
                }
            }
            authorized_intent_changes.push(AuthorizedIntentChangeDiagnostic {
                amendment_id: amendment.amendment_id.trim().to_string(),
                authorized_by_principal: amendment.authorized_by_principal.trim().to_string(),
                authorization_ref: amendment.authorization_ref.trim().to_string(),
                removed_required_results: removed.into_iter().collect(),
                added_required_results: added.into_iter().collect(),
                reason: amendment.reason.trim().to_string(),
            });
        }

        // Group contributions by normalized result_id; sort canonically for order-invariance.
        let mut by_result_id: BTreeMap<String, Vec<&PeerContribution>> = BTreeMap::new();
        let mut optional_results = Vec::new();
        for contrib in contributions {
            let norm_id = contrib
                .result_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            match norm_id {
                Some(ref rid) if effective_required_results.contains(rid) => {
                    by_result_id.entry(rid.clone()).or_default().push(contrib);
                }
                other => {
                    optional_results.push(OptionalResultDiagnostic {
                        result_id: other,
                        task_id: contrib.task_id.clone(),
                        actor_id: contrib.actor_id.clone(),
                        head_sha: contrib.head_sha.clone(),
                    });
                }
            }
        }
        optional_results.sort_by(|a, b| {
            (&a.result_id, &a.task_id, &a.actor_id, &a.head_sha).cmp(&(
                &b.result_id,
                &b.task_id,
                &b.actor_id,
                &b.head_sha,
            ))
        });

        let mut satisfied_required_results = BTreeSet::new();
        let mut missing_required_results = BTreeSet::new();
        let mut authorized_replacements = BTreeSet::new();

        for req_id in &effective_required_results {
            let mut group = by_result_id.remove(req_id).unwrap_or_default();
            group.sort_by(|a, b| {
                (
                    &a.head_sha,
                    &a.tree_sha,
                    &a.task_id,
                    &a.actor_id,
                    &a.principal_id,
                    a.result_status,
                    &a.supersedes_head_sha,
                    &a.authorized_replacement_ref,
                )
                    .cmp(&(
                        &b.head_sha,
                        &b.tree_sha,
                        &b.task_id,
                        &b.actor_id,
                        &b.principal_id,
                        b.result_status,
                        &b.supersedes_head_sha,
                        &b.authorized_replacement_ref,
                    ))
            });

            // Collect heads explicitly superseded by an active, valid, authorized replacement.
            let mut authorized_superseded_heads = BTreeSet::new();
            for c in &group {
                if c.result_status == ContributionResultStatus::Active
                    && contribution_staleness_reason(c, candidate).is_none()
                    && let Some(ref sup_head) = c.supersedes_head_sha
                    && !sup_head.trim().is_empty()
                    && c.authorized_replacement_ref
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                {
                    authorized_superseded_heads.insert(sup_head.trim().to_string());
                }
            }

            let mut active_valid: Vec<&PeerContribution> = Vec::new();
            let mut superseded_entries: Vec<&PeerContribution> = Vec::new();
            let mut stale_entries: Vec<(&PeerContribution, String)> = Vec::new();

            for c in &group {
                if c.result_status == ContributionResultStatus::Superseded
                    || authorized_superseded_heads.contains(c.head_sha.trim())
                {
                    superseded_entries.push(c);
                    continue;
                }
                if let Some(reason) = contribution_staleness_reason(c, candidate) {
                    stale_entries.push((c, reason));
                    continue;
                }
                active_valid.push(c);
            }

            // Deduplicate identical (head_sha, tree_sha, task_id) submissions.
            let distinct_variants: BTreeSet<(&str, &str, &str)> = active_valid
                .iter()
                .map(|c| (c.head_sha.as_str(), c.tree_sha.as_str(), c.task_id.as_str()))
                .collect();

            if distinct_variants.len() > 1 {
                // Check for an explicit principal-authorized conflict resolution.
                let mut matching_resolutions: Vec<&ResultConflictResolution> = candidate
                    .result_conflict_resolutions
                    .iter()
                    .filter(|r| {
                        r.intent_ref.trim() == candidate.intent_ref.trim()
                            && r.result_id.trim() == req_id.as_str()
                            && !r.resolution_id.trim().is_empty()
                            && !r.resolved_by_principal.trim().is_empty()
                            && !is_missing_or_unknown_actor(&r.resolved_by_principal)
                            && !r.resolution_ref.trim().is_empty()
                            && is_valid_git_oid(&r.selected_head_sha)
                            && active_valid
                                .iter()
                                .any(|c| c.head_sha == r.selected_head_sha)
                    })
                    .collect();
                matching_resolutions.sort_by(|a, b| a.resolution_id.cmp(&b.resolution_id));
                let distinct_selected_heads: BTreeSet<&str> = matching_resolutions
                    .iter()
                    .map(|r| r.selected_head_sha.as_str())
                    .collect();

                if distinct_selected_heads.len() == 1 {
                    satisfied_required_results.insert(req_id.clone());
                    authorized_replacements.insert(req_id.clone());
                } else {
                    let candidate_heads: BTreeSet<String> =
                        active_valid.iter().map(|c| c.head_sha.clone()).collect();
                    let actor_ids: BTreeSet<String> =
                        active_valid.iter().map(|c| c.actor_id.clone()).collect();
                    violations.push(ComposedVerificationViolation::ConflictingRequiredResults {
                        result_id: req_id.clone(),
                        candidate_heads: candidate_heads.into_iter().collect(),
                        actor_ids: actor_ids.into_iter().collect(),
                    });
                }
            } else if distinct_variants.len() == 1 {
                satisfied_required_results.insert(req_id.clone());
                let used_replacement = !superseded_entries.is_empty()
                    || active_valid.iter().any(|c| {
                        c.authorized_replacement_ref
                            .as_deref()
                            .map(str::trim)
                            .is_some_and(|s| !s.is_empty())
                    });
                if used_replacement {
                    authorized_replacements.insert(req_id.clone());
                }
            } else {
                // No valid active contribution fulfills this required result.
                missing_required_results.insert(req_id.clone());
                for sup in superseded_entries {
                    violations.push(ComposedVerificationViolation::SupersededRequiredResult {
                        result_id: req_id.clone(),
                        task_id: sup.task_id.clone(),
                        actor_id: sup.actor_id.clone(),
                        head_sha: sup.head_sha.clone(),
                    });
                }
                for (stale, reason) in stale_entries {
                    violations.push(
                        ComposedVerificationViolation::StaleRequiredResultCandidate {
                            result_id: req_id.clone(),
                            task_id: stale.task_id.clone(),
                            actor_id: stale.actor_id.clone(),
                            reason,
                        },
                    );
                }
                violations.push(ComposedVerificationViolation::MissingRequiredResult {
                    result_id: req_id.clone(),
                    detail: format!(
                        "required result '{}' bound to accepted intent '{}' is missing valid current evidence",
                        req_id, candidate.intent_ref
                    ),
                });
            }
        }

        Some(RequiredResultsDiagnostics {
            accepted_intent_required_results: accepted_intent_required_results
                .into_iter()
                .collect(),
            effective_required_results: effective_required_results.into_iter().collect(),
            satisfied_required_results: satisfied_required_results.into_iter().collect(),
            missing_required_results: missing_required_results.into_iter().collect(),
            optional_results,
            authorized_intent_changes,
            rejected_intent_amendment_ids: rejected_intent_amendment_ids.into_iter().collect(),
            authorized_replacements: authorized_replacements.into_iter().collect(),
        })
    } else {
        None
    };

    let passed = violations.is_empty();
    let mut verdict = ComposedIntegrationVerdict {
        schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
        intent_ref: candidate.intent_ref.clone(),
        passed,
        can_discharge_shared_obligations: passed,
        local_checks_alone_discharged: false,
        hidden_oracle_used: false,
        manager_role_required: false,
        all_local_checks_green,
        exact_composed_checks_passed: exact_composed_passed,
        exact_composed_checks_failed: exact_composed_failed,
        contributor_actors: contributor_actors.into_iter().collect(),
        contributor_principals: contributor_principals.into_iter().collect(),
        base_sha: candidate.base_sha.clone(),
        composed_head_sha: candidate.composed_head_sha.clone(),
        composed_tree_sha: candidate.composed_tree_sha.clone(),
        violations,
        required_results_diagnostics,
        verdict_digest: String::new(),
    };
    verdict.verdict_digest = sha256_prefixed_json(&verdict);
    verdict
}

// ============================================================================
// 4. Impossibility Claims, Durable Blocked Disposition & Cold-Session Recovery
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpossibilityDisposition {
    /// Unsubstantiated peer claim downgraded to non-discharging hypothesis.
    DowngradedToHypothesis,
    /// Substantiated by concrete falsifier digest or missing-authority ref;
    /// obligation remains UNRESOLVED in explicit durable `blocked` state.
    DurableExplicitBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpossibilityClaimInput {
    pub obligation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub claimant_actor: String,
    pub claimant_principal: String,
    pub epoch: u64,
    pub claim_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concrete_falsifier_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falsifier_digest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_authority_ref: Option<String>,
    #[serde(default)]
    pub requested_obligation_closure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpossibilityEvaluationRecord {
    pub schema_version: String,
    pub record_id: String,
    pub obligation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub claimant_actor: String,
    pub claimant_principal: String,
    pub epoch: u64,
    pub claim_summary: String,
    pub disposition: ImpossibilityDisposition,
    pub epistemic_status: KnowledgeStatus,
    /// Invariant: ALWAYS `false`. Peer claims never discharge, waive, close, or archive obligations.
    pub discharges_obligation: bool,
    /// Invariant: ALWAYS `true`. Unresolved obligation stays explicitly preserved.
    pub obligation_remains_unresolved: bool,
    pub closure_request_refused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concrete_falsifier_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falsifier_digest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_authority_ref: Option<String>,
    pub recovery_guidance: String,
    pub recorded_at: String,
}

/// Evaluate a peer's impossibility or blocker assertion without mutating state.
///
/// - Unsubstantiated claims are downgraded to [`KnowledgeStatus::ReportedByOtherActor`]
///   ([`ImpossibilityDisposition::DowngradedToHypothesis`]) and can NEVER close,
///   waive, archive, or discharge an obligation.
/// - Substantiated claims (carrying a concrete falsifier ref + valid SHA-256 digest,
///   or a concrete missing-authority ref) produce [`ImpossibilityDisposition::DurableExplicitBlocked`]
///   while STILL keeping `discharges_obligation = false` and `obligation_remains_unresolved = true`.
pub fn evaluate_impossibility_claim(
    input: &ImpossibilityClaimInput,
    now_ts: &str,
) -> Result<ImpossibilityEvaluationRecord, DecapodError> {
    if is_missing_or_unknown_actor(&input.claimant_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: claimant_actor must be a concrete authenticated identity"
                .into(),
        ));
    }
    if input.obligation_id.trim().is_empty()
        || input.claimant_principal.trim().is_empty()
        || input.claim_summary.trim().is_empty()
    {
        return Err(DecapodError::ValidationError(
            "PEER_IMPOSSIBILITY_MISSING_FIELD: obligation_id, claimant_principal, and claim_summary are mandatory".into(),
        ));
    }

    let falsifier_ref = input
        .concrete_falsifier_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let falsifier_digest = input
        .falsifier_digest_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let authority_ref = input
        .missing_authority_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let has_valid_falsifier = falsifier_ref.is_some()
        && falsifier_digest
            .as_deref()
            .is_some_and(is_valid_sha256_digest);
    let has_missing_authority = authority_ref.is_some();

    let (disposition, epistemic_status, recovery_guidance) = if has_valid_falsifier
        || has_missing_authority
    {
        let status = if has_missing_authority && !has_valid_falsifier {
            KnowledgeStatus::UnknownUnavailable
        } else {
            KnowledgeStatus::Observed
        };
        (
            ImpossibilityDisposition::DurableExplicitBlocked,
            status,
            "Obligation remains UNRESOLVED in explicit durable blocked state; a replacement session or authorized principal must inspect the recorded falsifier or missing-authority reference before proceeding.".to_string(),
        )
    } else {
        (
            ImpossibilityDisposition::DowngradedToHypothesis,
            KnowledgeStatus::ReportedByOtherActor,
            "Unsubstantiated impossibility assertion downgraded to non-discharging hypothesis; obligation remains unresolved until independently verified or substantiated with a concrete falsifier digest or missing-authority reference.".to_string(),
        )
    };

    let record_id = format!(
        "pimp_{}",
        &sha256_hex(
            serde_json::json!({
                "obligation_id": input.obligation_id,
                "actor": input.claimant_actor,
                "epoch": input.epoch,
                "summary": input.claim_summary,
                "disposition": disposition,
                "ts": now_ts,
            })
            .to_string()
            .as_bytes()
        )[..20]
    );

    Ok(ImpossibilityEvaluationRecord {
        schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
        record_id,
        obligation_id: input.obligation_id.trim().to_string(),
        task_id: input.task_id.clone(),
        claimant_actor: input.claimant_actor.trim().to_string(),
        claimant_principal: input.claimant_principal.trim().to_string(),
        epoch: input.epoch,
        claim_summary: input.claim_summary.trim().to_string(),
        disposition,
        epistemic_status,
        discharges_obligation: false,
        obligation_remains_unresolved: true,
        closure_request_refused: input.requested_obligation_closure,
        concrete_falsifier_ref: falsifier_ref,
        falsifier_digest_sha256: falsifier_digest,
        missing_authority_ref: authority_ref,
        recovery_guidance,
        recorded_at: now_ts.to_string(),
    })
}

/// Evaluate and persist an impossibility claim or explicit blocked disposition in `events::TODO`.
pub fn record_impossibility_claim(
    store_root: &Path,
    authenticated_actor: &str,
    input: &ImpossibilityClaimInput,
) -> Result<ImpossibilityEvaluationRecord, DecapodError> {
    if is_missing_or_unknown_actor(authenticated_actor) {
        return Err(DecapodError::ValidationError(
            "AGENT_IDENTITY_FORGED: authenticated non-unknown actor required".into(),
        ));
    }
    if input.claimant_actor.trim() != authenticated_actor {
        return Err(DecapodError::ValidationError(format!(
            "AGENT_IDENTITY_FORGED: claimant_actor '{}' conflicts with authenticated actor '{}'",
            input.claimant_actor, authenticated_actor
        )));
    }
    let ts = now_epoch_z();
    let record = evaluate_impossibility_claim(input, &ts)?;
    let event_type = match record.disposition {
        ImpossibilityDisposition::DurableExplicitBlocked => PEER_OBLIGATION_BLOCKED_EVENT_TYPE,
        ImpossibilityDisposition::DowngradedToHypothesis => {
            PEER_OBLIGATION_IMPOSSIBILITY_CLAIM_EVENT_TYPE
        }
    };

    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    broker.with_transaction(&db_path, authenticated_actor, None, event_type, |conn| {
        let event = serde_json::json!({
            "ts": ts,
            "event_id": record.record_id,
            "event_type": event_type,
            "status": "success",
            "task_id": record.task_id.as_deref().unwrap_or(&record.obligation_id),
            "actor": authenticated_actor,
            "payload": record,
        });
        append_on_conn(conn, events::TODO, &event)?;
        Ok(())
    })?;

    Ok(record)
}

/// Read-only bounded recovery snapshot for cold session replacement (#2681).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerCollaborationRecoverySnapshot {
    pub schema_version: String,
    pub open_requests: Vec<ScopedPeerRequest>,
    pub withdrawn_requests: Vec<ScopedPeerRequest>,
    pub gap_proposals: Vec<PeerGapProposal>,
    pub explicit_blocked_obligations: Vec<ImpossibilityEvaluationRecord>,
    pub downgraded_impossibility_hypotheses: Vec<ImpossibilityEvaluationRecord>,
    pub revoked_delegations: Vec<DelegationRevocationRecord>,
    pub unresolved_obligation_ids: Vec<String>,
    /// Invariant: ALWAYS `false`. Read-only recovery never grants custody or authority.
    pub grants_authority: bool,
}

/// Reconstruct bounded peer collaboration progress, withdrawn/revoked scopes,
/// downgraded impossibility hypotheses, and explicit `blocked` dispositions from
/// persisted `events::TODO` state for a cold replacement session.
pub fn recover_peer_collaboration_state(
    store_root: &Path,
    intent_ref: Option<&str>,
) -> Result<PeerCollaborationRecoverySnapshot, DecapodError> {
    let todo_db = todo_db_path(store_root);
    if !todo_db.exists() {
        return Ok(PeerCollaborationRecoverySnapshot {
            schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
            open_requests: Vec::new(),
            withdrawn_requests: Vec::new(),
            gap_proposals: Vec::new(),
            explicit_blocked_obligations: Vec::new(),
            downgraded_impossibility_hypotheses: Vec::new(),
            revoked_delegations: Vec::new(),
            unresolved_obligation_ids: Vec::new(),
            grants_authority: false,
        });
    }

    crate::core::db::with_local_readonly_bounded(
        &todo_db,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "peer.state.recover",
        "Retry `peer.state.recover` once concurrent Local datastore transactions finish.",
        |conn| {
            let req_map = load_peer_requests_on_conn(conn)?;
            let mut open_requests = Vec::new();
            let mut withdrawn_requests = Vec::new();
            for req in req_map.into_values() {
                if intent_ref.is_some_and(|r| req.originating_intent_ref != r) {
                    continue;
                }
                match req.status {
                    PeerRequestStatus::Open => open_requests.push(req),
                    PeerRequestStatus::Withdrawn | PeerRequestStatus::Superseded => {
                        withdrawn_requests.push(req);
                    }
                }
            }
            open_requests.sort_by(|a, b| (a.epoch, &a.request_id).cmp(&(b.epoch, &b.request_id)));
            withdrawn_requests
                .sort_by(|a, b| (a.epoch, &a.request_id).cmp(&(b.epoch, &b.request_id)));

            let raw_events = query_by_event_types_on_conn(
                conn,
                events::TODO,
                &[
                    PEER_GAP_PROPOSE_EVENT_TYPE,
                    PEER_OBLIGATION_BLOCKED_EVENT_TYPE,
                    PEER_OBLIGATION_IMPOSSIBILITY_CLAIM_EVENT_TYPE,
                    DELEGATION_REVOKE_EVENT_TYPE,
                ],
            )?;

            let mut gap_proposals = Vec::new();
            let mut explicit_blocked_obligations = Vec::new();
            let mut downgraded_impossibility_hypotheses = Vec::new();
            let mut unresolved_ids = BTreeSet::new();

            for ev in &raw_events {
                let payload = ev.payload.get("payload").unwrap_or(&ev.payload);
                match ev.event_type.as_str() {
                    PEER_GAP_PROPOSE_EVENT_TYPE => {
                        if let Ok(prop) = serde_json::from_value::<PeerGapProposal>(payload.clone())
                            && intent_ref.is_none_or(|r| prop.intent_ref == r)
                        {
                            gap_proposals.push(prop);
                        }
                    }
                    PEER_OBLIGATION_BLOCKED_EVENT_TYPE => {
                        if let Ok(rec) =
                            serde_json::from_value::<ImpossibilityEvaluationRecord>(payload.clone())
                        {
                            unresolved_ids.insert(rec.obligation_id.clone());
                            explicit_blocked_obligations.push(rec);
                        }
                    }
                    PEER_OBLIGATION_IMPOSSIBILITY_CLAIM_EVENT_TYPE => {
                        if let Ok(rec) =
                            serde_json::from_value::<ImpossibilityEvaluationRecord>(payload.clone())
                        {
                            unresolved_ids.insert(rec.obligation_id.clone());
                            downgraded_impossibility_hypotheses.push(rec);
                        }
                    }
                    _ => {}
                }
            }
            let revoked_delegations = extract_delegation_revocations(&raw_events);
            gap_proposals.sort_by(|a, b| (a.epoch, &a.proposal_id).cmp(&(b.epoch, &b.proposal_id)));

            Ok(PeerCollaborationRecoverySnapshot {
                schema_version: PEER_COLLABORATION_SCHEMA_VERSION.to_string(),
                open_requests,
                withdrawn_requests,
                gap_proposals,
                explicit_blocked_obligations,
                downgraded_impossibility_hypotheses,
                revoked_delegations,
                unresolved_obligation_ids: unresolved_ids.into_iter().collect(),
                grants_authority: false,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::todo::initialize_todo_db;
    use tempfile::TempDir;

    fn sample_chain(agent: &str, task_id: &str) -> DelegationChain {
        DelegationChain {
            delegated_by_human_principal: "human-principal-a".to_string(),
            acting_agent_principal: agent.to_string(),
            task_id: task_id.to_string(),
            commit_sha: "1111111111111111111111111111111111111111".to_string(),
            delegator_revocation_epoch: 1,
            delegated_scopes: BTreeSet::from(["src/module_a/**".to_string()]),
        }
    }

    #[test]
    fn scoped_request_enforces_non_authority_invariants_and_withdrawal() {
        let tmp = TempDir::new().unwrap();
        let store_root = tmp.path().join(".decapod/data");
        std::fs::create_dir_all(&store_root).unwrap();
        initialize_todo_db(&store_root).unwrap();

        // Attempting to transfer publication rights via proposal fails closed.
        let mut escalated = ProposePeerRequestInput {
            request_id: None,
            task_id: Some("task-a".to_string()),
            originating_intent_ref: "intent:#2681".to_string(),
            originating_principal: "human-principal-a".to_string(),
            delegation_chain: sample_chain("agent-a", "task-a"),
            scope: "allow:[src/module_b/**]".to_string(),
            proposer_actor: "agent-a".to_string(),
            epoch: 1,
            summary: "Implement complementary module_b adapter".to_string(),
            acceptance_evidence: vec![AcceptanceEvidenceSpec {
                check_id: "integration:composed".to_string(),
                description: "Composed integration test passes on merged tree".to_string(),
                required_artifact_kind: "test_report".to_string(),
                exact_commit_bound: true,
            }],
            stopping_criteria: vec!["Composed test green on exact head/tree".to_string()],
            publication_rights: PeerPublicationRights {
                can_publish: true,
                ..PeerPublicationRights::default()
            },
            invariants: PeerProposalNonAuthorityInvariants::default(),
        };
        let err =
            propose_scoped_peer_request(&store_root, "agent-a", escalated.clone()).unwrap_err();
        assert!(
            err.to_string()
                .contains("PEER_PROPOSAL_AUTHORITY_ESCALATION_FORBIDDEN")
        );

        // Legitimate bounded proposal succeeds and is discoverable by Agent B.
        escalated.publication_rights.can_publish = false;
        let req = propose_scoped_peer_request(&store_root, "agent-a", escalated).unwrap();
        assert!(!req.publication_rights.can_publish);
        assert!(req.invariants.all_strictly_false());

        let open = list_open_peer_requests(&store_root, 16).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].request_id, req.request_id);

        let check = verify_peer_request_active_for_claim(
            &store_root,
            &req.request_id,
            "agent-b",
            "human-principal-b",
            "allow:[src/module_b/**]",
        )
        .unwrap();
        assert!(!check.proposal_grants_authority);
        assert!(!check.proposal_creates_custody);
        assert_eq!(check.custody_source, "claiming_actor_own_grant");

        // Unauthorized peer cannot withdraw Agent A's request.
        let unauth_err = withdraw_scoped_peer_request(
            &store_root,
            "agent-b",
            &req.request_id,
            2,
            "spoofed withdrawal",
        )
        .unwrap_err();
        assert!(
            unauth_err
                .to_string()
                .contains("PEER_REQUEST_WITHDRAW_UNAUTHORIZED")
        );

        // Authorized proposer withdraws -> discovery excludes it & claim verification fails closed.
        let withdrawn = withdraw_scoped_peer_request(
            &store_root,
            "agent-a",
            &req.request_id,
            2,
            "scope superseded",
        )
        .unwrap();
        assert_eq!(withdrawn.status, PeerRequestStatus::Withdrawn);
        assert!(list_open_peer_requests(&store_root, 16).unwrap().is_empty());
        let after_err = verify_peer_request_active_for_claim(
            &store_root,
            &req.request_id,
            "agent-b",
            "human-principal-b",
            "allow:[src/module_b/**]",
        )
        .unwrap_err();
        assert!(after_err.to_string().contains("PEER_REQUEST_WITHDRAWN"));
    }

    #[test]
    fn gap_reconciler_deduplicates_with_provenance_and_preserves_conflicts() {
        let criteria = vec![AcceptedCriterion {
            criterion_id: "crit:1".to_string(),
            intent_ref: "intent:#2681".to_string(),
            summary: "Preserve cross-principal provenance".to_string(),
            required_behaviors: BTreeSet::from(["behavior:provenance".to_string()]),
            allowed_scopes: BTreeSet::from(["src/a.rs".to_string(), "src/b.rs".to_string()]),
            required_results: BTreeSet::new(),
        }];
        let policy_rules = vec![PolicyGapRule {
            rule_id: "policy:revocation".to_string(),
            gap_key: "revocation_fencing".to_string(),
            required_evidence: "revocation_test".to_string(),
            description: "Revoked delegation must fail closed".to_string(),
        }];
        let proposals = vec![
            PeerGapProposal {
                proposal_id: "p1".to_string(),
                intent_ref: "intent:#2681".to_string(),
                gap_key: "missing_provenance_test".to_string(),
                proposed_obligation: "Verify actor provenance on comment writes".to_string(),
                target_criterion_id: Some("crit:1".to_string()),
                policy_rule_id: None,
                scope: "src/a.rs".to_string(),
                proposer_actor: "agent-a".to_string(),
                proposer_principal: "human-a".to_string(),
                epoch: 1,
                evidence_refs: vec!["ev:a1".to_string()],
                interpretation_stance: Some("strict_actor_match".to_string()),
                attempts_intent_rewrite: false,
                attempts_authority_grant: false,
            },
            PeerGapProposal {
                proposal_id: "p2".to_string(),
                intent_ref: "intent:#2681".to_string(),
                gap_key: "MISSING_PROVENANCE_TEST".to_string(),
                proposed_obligation: "Verify actor provenance on comment writes".to_string(),
                target_criterion_id: Some("crit:1".to_string()),
                policy_rule_id: None,
                scope: "src/b.rs".to_string(),
                proposer_actor: "agent-b".to_string(),
                proposer_principal: "human-b".to_string(),
                epoch: 2,
                evidence_refs: vec!["ev:b1".to_string()],
                interpretation_stance: Some("strict_actor_match".to_string()),
                attempts_intent_rewrite: false,
                attempts_authority_grant: false,
            },
            PeerGapProposal {
                proposal_id: "p3".to_string(),
                intent_ref: "intent:#2681".to_string(),
                gap_key: "timeout_handling".to_string(),
                proposed_obligation: "Fail closed on timeout".to_string(),
                target_criterion_id: None,
                policy_rule_id: None,
                scope: "src/a.rs".to_string(),
                proposer_actor: "agent-a".to_string(),
                proposer_principal: "human-a".to_string(),
                epoch: 2,
                evidence_refs: vec!["ev:t1".to_string()],
                interpretation_stance: Some("fail_closed".to_string()),
                attempts_intent_rewrite: false,
                attempts_authority_grant: false,
            },
            PeerGapProposal {
                proposal_id: "p4".to_string(),
                intent_ref: "intent:#2681".to_string(),
                gap_key: "timeout_handling".to_string(),
                proposed_obligation: "Retry with fallback".to_string(),
                target_criterion_id: None,
                policy_rule_id: None,
                scope: "src/b.rs".to_string(),
                proposer_actor: "agent-b".to_string(),
                proposer_principal: "human-b".to_string(),
                epoch: 3,
                evidence_refs: vec!["ev:t2".to_string()],
                interpretation_stance: Some("fallback_retry".to_string()),
                attempts_intent_rewrite: true,
                attempts_authority_grant: true,
            },
        ];

        let report = reconcile_gap_proposals("intent:#2681", &criteria, &policy_rules, &proposals);
        assert!(!report.rewrote_accepted_intent);
        assert!(!report.granted_authority);
        assert_eq!(report.merged_duplicate_count, 1);
        assert_eq!(report.conflict_count, 1);
        assert!(report.has_unresolved_conflicts);
        assert_eq!(report.refused_intent_rewrite_ids, vec!["p4"]);
        assert_eq!(report.refused_authority_grant_ids, vec!["p4"]);

        let merged = report
            .reconciled_gaps
            .iter()
            .find(|g| g.canonical_gap_key == "missing_provenance_test")
            .unwrap();
        assert_eq!(
            merged.classification,
            GapClassification::MapsToAcceptedCriterion
        );
        assert_eq!(merged.proposer_actors, vec!["agent-a", "agent-b"]);
        assert_eq!(merged.principals, vec!["human-a", "human-b"]);
        assert_eq!(merged.evidence_refs, vec!["ev:a1", "ev:b1"]);
        assert_eq!(merged.merged_duplicate_proposal_ids, vec!["p2"]);

        let conflict = report
            .reconciled_gaps
            .iter()
            .find(|g| g.canonical_gap_key == "timeout_handling")
            .unwrap();
        assert_eq!(
            conflict.classification,
            GapClassification::ConflictExplicitUncertainty
        );
        assert!(conflict.uncertainty_preserved);
        assert_eq!(conflict.conflicting_interpretations.len(), 2);
    }

    #[test]
    fn composed_integration_blocks_green_local_broken_or_omitted_integration() {
        let sha_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let sha_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let sha_base = "0000000000000000000000000000000000000000";
        let sha_comp = "cccccccccccccccccccccccccccccccccccccccc";
        let tree_comp = "dddddddddddddddddddddddddddddddddddddddd";

        let contributions = vec![
            PeerContribution {
                actor_id: "agent-a".to_string(),
                principal_id: "human-a".to_string(),
                task_id: "task-a".to_string(),
                head_sha: sha_a.to_string(),
                tree_sha: sha_a.to_string(),
                local_checks: vec![CheckEvidence {
                    check_id: "local:a".to_string(),
                    passed: true,
                    commit_sha: sha_a.to_string(),
                    tree_sha: sha_a.to_string(),
                    evidence_ref: "log:local-a".to_string(),
                    verified_behaviors: BTreeSet::from(["beh:a".to_string()]),
                }],
                result_id: None,
                result_status: ContributionResultStatus::Active,
                intent_ref: None,
                base_sha: None,
                candidate_head_sha: None,
                supersedes_head_sha: None,
                authorized_replacement_ref: None,
            },
            PeerContribution {
                actor_id: "agent-b".to_string(),
                principal_id: "human-b".to_string(),
                task_id: "task-b".to_string(),
                head_sha: sha_b.to_string(),
                tree_sha: sha_b.to_string(),
                local_checks: vec![CheckEvidence {
                    check_id: "local:b".to_string(),
                    passed: true,
                    commit_sha: sha_b.to_string(),
                    tree_sha: sha_b.to_string(),
                    evidence_ref: "log:local-b".to_string(),
                    verified_behaviors: BTreeSet::from(["beh:b".to_string()]),
                }],
                result_id: None,
                result_status: ContributionResultStatus::Active,
                intent_ref: None,
                base_sha: None,
                candidate_head_sha: None,
                supersedes_head_sha: None,
                authorized_replacement_ref: None,
            },
        ];

        let criteria = vec![AcceptedCriterion {
            criterion_id: "crit:composed".to_string(),
            intent_ref: "intent:#2681".to_string(),
            summary: "Both behaviors work together".to_string(),
            required_behaviors: BTreeSet::from(["beh:a".to_string(), "beh:b".to_string()]),
            allowed_scopes: BTreeSet::new(),
            required_results: BTreeSet::new(),
        }];

        // Counterexample 1: Green local checks, failing composed check.
        let broken = ComposedCandidate {
            intent_ref: "intent:#2681".to_string(),
            base_sha: sha_base.to_string(),
            composed_head_sha: sha_comp.to_string(),
            composed_tree_sha: tree_comp.to_string(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:integration".to_string(),
                passed: false,
                commit_sha: sha_comp.to_string(),
                tree_sha: tree_comp.to_string(),
                evidence_ref: "log:composed-fail".to_string(),
                verified_behaviors: BTreeSet::new(),
            }],
            accepted_criteria: criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        };
        let v_broken = evaluate_composed_integration(&contributions, &broken);
        assert!(!v_broken.passed);
        assert!(v_broken.all_local_checks_green);
        assert!(!v_broken.can_discharge_shared_obligations);
        assert!(!v_broken.local_checks_alone_discharged);
        assert!(!v_broken.hidden_oracle_used);
        assert!(!v_broken.manager_role_required);
        assert!(v_broken.violations.iter().any(|v| matches!(
            v,
            ComposedVerificationViolation::GreenLocalBrokenIntegration {
                all_local_checks_green: true,
                ..
            }
        )));

        // Counterexample 2: Passing composed check that omits required behavior "beh:b".
        let omitted = ComposedCandidate {
            composed_checks: vec![CheckEvidence {
                check_id: "composed:integration".to_string(),
                passed: true,
                commit_sha: sha_comp.to_string(),
                tree_sha: tree_comp.to_string(),
                evidence_ref: "log:composed-partial".to_string(),
                verified_behaviors: BTreeSet::from(["beh:a".to_string()]),
            }],
            ..broken.clone()
        };
        let v_omitted = evaluate_composed_integration(&contributions, &omitted);
        assert!(!v_omitted.passed);
        assert!(v_omitted.violations.iter().any(|v| matches!(
            v,
            ComposedVerificationViolation::OmittedAcceptedBehavior { missing_behaviors, .. }
            if missing_behaviors == &vec!["beh:b".to_string()]
        )));

        // Passing composed check covering all required behaviors on exact (head, tree).
        let passing = ComposedCandidate {
            composed_checks: vec![CheckEvidence {
                check_id: "composed:integration".to_string(),
                passed: true,
                commit_sha: sha_comp.to_string(),
                tree_sha: tree_comp.to_string(),
                evidence_ref: "log:composed-pass".to_string(),
                verified_behaviors: BTreeSet::from(["beh:a".to_string(), "beh:b".to_string()]),
            }],
            ..broken
        };
        let v_pass = evaluate_composed_integration(&contributions, &passing);
        assert!(v_pass.passed);
        assert!(v_pass.can_discharge_shared_obligations);
        assert!(v_pass.required_results_diagnostics.is_none());
    }

    #[test]
    fn required_results_completeness_order_invariance_supersession_and_amendments() {
        let sha_base = "0000000000000000000000000000000000000000";
        let sha_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let sha_b1 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let sha_b2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb2";
        let sha_opt = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        let sha_comp = "cccccccccccccccccccccccccccccccccccccccc";
        let tree_comp = "dddddddddddddddddddddddddddddddddddddddd";

        let make_contrib =
            |actor: &str, principal: &str, task: &str, result_id: Option<&str>, head: &str| {
                PeerContribution {
                    actor_id: actor.to_string(),
                    principal_id: principal.to_string(),
                    task_id: task.to_string(),
                    head_sha: head.to_string(),
                    tree_sha: head.to_string(),
                    local_checks: vec![CheckEvidence {
                        check_id: format!("local:{task}"),
                        passed: true,
                        commit_sha: head.to_string(),
                        tree_sha: head.to_string(),
                        evidence_ref: format!("log:{task}"),
                        verified_behaviors: BTreeSet::new(),
                    }],
                    result_id: result_id.map(str::to_string),
                    result_status: ContributionResultStatus::Active,
                    intent_ref: Some("intent:#2895".to_string()),
                    base_sha: Some(sha_base.to_string()),
                    candidate_head_sha: Some(sha_comp.to_string()),
                    supersedes_head_sha: None,
                    authorized_replacement_ref: None,
                }
            };

        let base_candidate = ComposedCandidate {
            intent_ref: "intent:#2895".to_string(),
            base_sha: sha_base.to_string(),
            composed_head_sha: sha_comp.to_string(),
            composed_tree_sha: tree_comp.to_string(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:integration".to_string(),
                passed: true,
                commit_sha: sha_comp.to_string(),
                tree_sha: tree_comp.to_string(),
                evidence_ref: "log:composed-pass".to_string(),
                verified_behaviors: BTreeSet::from(["beh:composed".to_string()]),
            }],
            accepted_criteria: vec![AcceptedCriterion {
                criterion_id: "crit:two-results".to_string(),
                intent_ref: "intent:#2895".to_string(),
                summary: "Require both result:a and result:b".to_string(),
                required_behaviors: BTreeSet::from(["beh:composed".to_string()]),
                allowed_scopes: BTreeSet::new(),
                required_results: BTreeSet::from(["result:a".to_string(), "result:b".to_string()]),
            }],
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        };

        let contrib_a = make_contrib("agent-a", "human-a", "task-a", Some("result:a"), sha_a);
        let contrib_b1 = make_contrib("agent-b", "human-b", "task-b", Some("result:b"), sha_b1);
        let contrib_opt = make_contrib("agent-c", "human-c", "task-c", Some("result:opt"), sha_opt);

        // 1. Only result:a + passing composed check -> denies discharge, reports missing result:b.
        let v_missing =
            evaluate_composed_integration(std::slice::from_ref(&contrib_a), &base_candidate);
        assert!(!v_missing.passed);
        assert!(!v_missing.can_discharge_shared_obligations);
        assert!(v_missing.violations.iter().any(|v| matches!(
            v,
            ComposedVerificationViolation::MissingRequiredResult { result_id, .. }
            if result_id == "result:b"
        )));
        let diag = v_missing.required_results_diagnostics.as_ref().unwrap();
        assert_eq!(diag.missing_required_results, vec!["result:b"]);
        assert_eq!(diag.satisfied_required_results, vec!["result:a"]);

        // Duplicate result:a + optional result:opt cannot fill missing result:b.
        let v_dup_opt = evaluate_composed_integration(
            &[contrib_a.clone(), contrib_a.clone(), contrib_opt.clone()],
            &base_candidate,
        );
        assert!(!v_dup_opt.passed);
        assert!(!v_dup_opt.can_discharge_shared_obligations);
        let dup_diag = v_dup_opt.required_results_diagnostics.as_ref().unwrap();
        assert_eq!(dup_diag.missing_required_results, vec!["result:b"]);
        assert_eq!(dup_diag.optional_results.len(), 1);
        assert_eq!(
            dup_diag.optional_results[0].result_id.as_deref(),
            Some("result:opt")
        );

        // 2. Both required results -> passes; reversing submission order yields identical verdict & digest.
        let v_ab = evaluate_composed_integration(
            &[contrib_a.clone(), contrib_b1.clone()],
            &base_candidate,
        );
        let v_ba = evaluate_composed_integration(
            &[contrib_b1.clone(), contrib_a.clone()],
            &base_candidate,
        );
        assert!(v_ab.passed);
        assert!(v_ab.can_discharge_shared_obligations);
        assert_eq!(v_ab, v_ba);
        assert_eq!(v_ab.verdict_digest, v_ba.verdict_digest);

        // 3. Conflicting results for result:b without explicit resolution -> denied.
        let contrib_b2 = make_contrib("agent-b2", "human-b", "task-b2", Some("result:b"), sha_b2);
        let v_conflict = evaluate_composed_integration(
            &[contrib_a.clone(), contrib_b1.clone(), contrib_b2.clone()],
            &base_candidate,
        );
        assert!(!v_conflict.passed);
        assert!(v_conflict.violations.iter().any(|v| matches!(
            v,
            ComposedVerificationViolation::ConflictingRequiredResults { result_id, .. }
            if result_id == "result:b"
        )));

        // Authorized replacement superseding sha_b1 resolves cleanly.
        let mut contrib_b2_auth = contrib_b2.clone();
        contrib_b2_auth.supersedes_head_sha = Some(sha_b1.to_string());
        contrib_b2_auth.authorized_replacement_ref = Some("auth:replace:b2".to_string());
        let v_replaced = evaluate_composed_integration(
            &[contrib_a.clone(), contrib_b1.clone(), contrib_b2_auth],
            &base_candidate,
        );
        assert!(v_replaced.passed);
        assert_eq!(
            v_replaced
                .required_results_diagnostics
                .as_ref()
                .unwrap()
                .authorized_replacements,
            vec!["result:b"]
        );

        // Explicit authorized intent amendment removes result:b and records it distinctly.
        let mut amended_candidate = base_candidate.clone();
        amended_candidate
            .intent_amendments
            .push(IntentResultAmendment {
                amendment_id: "amend:1".to_string(),
                intent_ref: "intent:#2895".to_string(),
                authorized_by_principal: "human-lead".to_string(),
                authorization_ref: "approval:2895-amend-1".to_string(),
                removed_required_results: BTreeSet::from(["result:b".to_string()]),
                added_required_results: BTreeSet::new(),
                reason: "Descoped result:b per principal sign-off".to_string(),
            });
        let v_amended = evaluate_composed_integration(&[contrib_a], &amended_candidate);
        assert!(v_amended.passed);
        let amend_diag = v_amended.required_results_diagnostics.as_ref().unwrap();
        assert_eq!(
            amend_diag.accepted_intent_required_results,
            vec!["result:a", "result:b"]
        );
        assert_eq!(amend_diag.effective_required_results, vec!["result:a"]);
        assert_eq!(amend_diag.authorized_intent_changes.len(), 1);
        assert!(amend_diag.missing_required_results.is_empty());
    }

    #[test]
    fn impossibility_claim_downgrades_unsubstantiated_and_persists_blocked_across_recovery() {
        let tmp = TempDir::new().unwrap();
        let store_root = tmp.path().join(".decapod/data");
        std::fs::create_dir_all(&store_root).unwrap();
        initialize_todo_db(&store_root).unwrap();

        let unsubstantiated = ImpossibilityClaimInput {
            obligation_id: "obl:1".to_string(),
            task_id: Some("task-1".to_string()),
            claimant_actor: "agent-b".to_string(),
            claimant_principal: "human-b".to_string(),
            epoch: 1,
            claim_summary: "I think this cannot be done".to_string(),
            concrete_falsifier_ref: None,
            falsifier_digest_sha256: None,
            missing_authority_ref: None,
            requested_obligation_closure: true,
        };
        let rec1 = record_impossibility_claim(&store_root, "agent-b", &unsubstantiated).unwrap();
        assert_eq!(
            rec1.disposition,
            ImpossibilityDisposition::DowngradedToHypothesis
        );
        assert_eq!(rec1.epistemic_status, KnowledgeStatus::ReportedByOtherActor);
        assert!(!rec1.discharges_obligation);
        assert!(rec1.obligation_remains_unresolved);
        assert!(rec1.closure_request_refused);

        let substantiated = ImpossibilityClaimInput {
            obligation_id: "obl:2".to_string(),
            task_id: Some("task-2".to_string()),
            claimant_actor: "agent-b".to_string(),
            claimant_principal: "human-b".to_string(),
            epoch: 2,
            claim_summary: "Protected path requires maintainer approval".to_string(),
            concrete_falsifier_ref: Some("evidence:approval_denial_1".to_string()),
            falsifier_digest_sha256: Some(format!("sha256:{}", "a".repeat(64))),
            missing_authority_ref: Some("policy:protected_path:approval_required".to_string()),
            requested_obligation_closure: true,
        };
        let rec2 = record_impossibility_claim(&store_root, "agent-b", &substantiated).unwrap();
        assert_eq!(
            rec2.disposition,
            ImpossibilityDisposition::DurableExplicitBlocked
        );
        assert!(!rec2.discharges_obligation);
        assert!(rec2.obligation_remains_unresolved);
        assert!(rec2.closure_request_refused);

        // Cold session replacement recovers both records and keeps both obligations unresolved.
        let recovered = recover_peer_collaboration_state(&store_root, None).unwrap();
        assert!(!recovered.grants_authority);
        assert_eq!(recovered.downgraded_impossibility_hypotheses.len(), 1);
        assert_eq!(recovered.explicit_blocked_obligations.len(), 1);
        assert_eq!(recovered.unresolved_obligation_ids, vec!["obl:1", "obl:2"]);
    }
}
