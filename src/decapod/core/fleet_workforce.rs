//! Heterogeneous agent fleet presence (`decapod.fleet-projection.v1`),
//! context-capsule drift receipts (`decapod.context-capsule-drift.v1`),
//! anti-flattening `FleetDispute` arena, bounded zero-transcript
//! `decapod.handoff-envelope.v2` compiler/verifier, and closed-loop
//! `decapod.postmortem.v1` proposal generator (`DecapodLabs/decapod#2455`).
//!
//! Hard invariants:
//! - **Read-only & redacted projections**: fleet projections extend
//!   `core/fleet_coord.rs` and redact secret patterns while stripping raw prompts.
//! - **Explicit context-drift detection**: base-commit, living-spec, policy, and
//!   interface changes between context hydration and execution emit explicit
//!   `ContextCapsuleDriftReceipt` artifacts instead of silently reusing stale context.
//! - **Anti-flattening dispute arena**: conflicting claims, leases, or
//!   counterexamples on the same `(repo_id, candidate_sha, requirement_id)` NEVER
//!   silently overwrite earlier positions; resolution requires independent
//!   execution or scoped human adjudication.
//! - **Bounded zero-transcript handoffs (`<= 256 KiB`)**: `decapod.handoff-envelope.v2`
//!   enforces atomic `Yielded` lease-generation fencing, strict `DelegationGrant`
//!   narrowing, zero raw conversation transcripts or secrets, and SHA-256 tamper
//!   detection.

use crate::core::epistemic_claims::KnowledgeStatus;
use crate::core::error::DecapodError;
use crate::core::federation_group::{GitHashAlg, validate_canonical_repo_id, validate_sha256_hex};
use crate::core::fleet_coord::LeaseLifecycle;
use crate::core::trace::redact_string;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FLEET_PROJECTION_SCHEMA: &str = "decapod.fleet-projection.v1";
pub const CONTEXT_CAPSULE_DRIFT_SCHEMA: &str = "decapod.context-capsule-drift.v1";
pub const FLEET_DISPUTE_SCHEMA: &str = "decapod.fleet-dispute.v1";
pub const HANDOFF_ENVELOPE_V2_SCHEMA: &str = "decapod.handoff-envelope.v2";
pub const POSTMORTEM_PROPOSAL_SCHEMA: &str = "decapod.postmortem.v1";

/// Hard upper bound (`256 KiB`) for `decapod.handoff-envelope.v2` envelopes.
pub const MAX_HANDOFF_ENVELOPE_BYTES: usize = 262_144;
pub const MAX_HANDOFF_TEXT_FIELD_BYTES: usize = 4_096;
pub const MAX_DISPUTE_POSITIONS: usize = 64;

const FORBIDDEN_TRANSCRIPT_MARKERS: &[&str] = &[
    "<|im_start|>",
    "<|im_end|>",
    "BEGIN RAW TRANSCRIPT",
    "--- CONVERSATION LOG ---",
    "\"role\":\"assistant\"",
    "\"role\": \"assistant\"",
];

/// Harness-agnostic live agent/reviewer presence entry in `decapod.fleet-projection.v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetPresence {
    pub principal_id: String,
    /// Normalized harness identifier (e.g. `claude_code`, `codex`, `gemini`, `antigravity`, `human_reviewer`).
    pub harness_kind: String,
    pub repo_id: String,
    pub worktree_path: String,
    pub branch: String,
    pub commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub lease_generation: u32,
    #[serde(default)]
    pub lease_lifecycle: LeaseLifecycle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<String>,
    pub intent_anchor: String,
    #[serde(default)]
    pub consumed_capsule_digests: Vec<String>,
    #[serde(default)]
    pub open_epistemic_unknowns: Vec<String>,
    #[serde(default)]
    pub active_counterexamples: Vec<String>,
    pub observed_at_unix: u64,
}

impl FleetPresence {
    pub fn validate_and_redact(&mut self) -> Result<(), DecapodError> {
        validate_principal_id(&self.principal_id)?;
        validate_canonical_repo_id(&self.repo_id)?;
        self.hash_alg.validate_sha(&self.commit_sha)?;
        if self.harness_kind.trim().is_empty() || self.branch.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "FLEET_PRESENCE_INVALID: harness_kind and branch must be non-empty".to_string(),
            ));
        }
        self.intent_anchor = redact_string(&self.intent_anchor);
        self.open_epistemic_unknowns = self
            .open_epistemic_unknowns
            .iter()
            .map(|u| redact_string(u))
            .collect();
        self.consumed_capsule_digests.sort();
        self.consumed_capsule_digests.dedup();
        self.active_counterexamples.sort();
        self.active_counterexamples.dedup();
        Ok(())
    }
}

/// Snapshot captured when an agent hydrated its context capsule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydratedCapsuleSnapshot {
    pub capsule_hash: String,
    pub repo_id: String,
    pub base_commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub living_spec_input_hash: String,
    pub policy_digest: String,
    #[serde(default)]
    pub interface_digests: BTreeMap<String, String>,
    pub hydrated_at_unix: u64,
}

/// Current repository execution-time state compared against hydrated context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentRepoContextState {
    pub repo_id: String,
    pub current_commit_sha: Option<String>,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub current_living_spec_input_hash: Option<String>,
    pub current_policy_digest: Option<String>,
    #[serde(default)]
    pub current_interface_digests: BTreeMap<String, String>,
    pub observed_at_unix: u64,
}

/// Honest non-collapsing status of context-capsule freshness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapsuleDriftStatus {
    Fresh,
    StaleRequiresRehydration,
    UnknownUnobserved,
}

/// Lightweight receipt emitted on `context.resolve` / `govern capsule query` to
/// surface base-commit, living-spec, policy, or interface drift explicitly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCapsuleDriftReceipt {
    pub schema: String,
    pub capsule_hash: String,
    pub repo_id: String,
    pub status: CapsuleDriftStatus,
    pub rehydration_required: bool,
    pub base_commit_drifted: bool,
    pub living_spec_drifted: bool,
    pub policy_drifted: bool,
    pub interface_paths_drifted: Vec<String>,
    pub hydrated_base_commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_commit_sha: Option<String>,
    pub reasons: Vec<String>,
    pub evaluated_at_unix: u64,
    pub receipt_sha256: String,
}

/// Evaluate whether a previously hydrated context capsule has drifted behind
/// current base-commit, living-spec, policy, or interface changes.
pub fn evaluate_context_capsule_drift(
    hydrated: &HydratedCapsuleSnapshot,
    current: &CurrentRepoContextState,
) -> Result<ContextCapsuleDriftReceipt, DecapodError> {
    validate_canonical_repo_id(&hydrated.repo_id)?;
    validate_canonical_repo_id(&current.repo_id)?;
    hydrated.hash_alg.validate_sha(&hydrated.base_commit_sha)?;
    if hydrated.repo_id != current.repo_id {
        return Err(DecapodError::ValidationError(format!(
            "CAPSULE_DRIFT_REPO_MISMATCH: hydrated '{}' != current '{}'",
            hydrated.repo_id, current.repo_id
        )));
    }

    let mut reasons = Vec::new();
    let mut unobserved = false;

    let base_commit_drifted = match &current.current_commit_sha {
        None => {
            unobserved = true;
            reasons.push("current_commit_sha unobserved".to_string());
            false
        }
        Some(curr_sha) => {
            current.hash_alg.validate_sha(curr_sha)?;
            if curr_sha != &hydrated.base_commit_sha {
                reasons.push(format!(
                    "base commit moved from {} to {}",
                    hydrated.base_commit_sha, curr_sha
                ));
                true
            } else {
                false
            }
        }
    };

    let living_spec_drifted = match &current.current_living_spec_input_hash {
        None => {
            unobserved = true;
            reasons.push("current living-spec input hash unobserved".to_string());
            false
        }
        Some(curr_spec) if curr_spec != &hydrated.living_spec_input_hash => {
            reasons.push(format!(
                "living-spec hash drifted from {} to {}",
                hydrated.living_spec_input_hash, curr_spec
            ));
            true
        }
        Some(_) => false,
    };

    let policy_drifted = match &current.current_policy_digest {
        None => {
            unobserved = true;
            reasons.push("current policy digest unobserved".to_string());
            false
        }
        Some(curr_pol) if curr_pol != &hydrated.policy_digest => {
            reasons.push(format!(
                "policy digest drifted from {} to {}",
                hydrated.policy_digest, curr_pol
            ));
            true
        }
        Some(_) => false,
    };

    let mut interface_paths_drifted = Vec::new();
    for (path, hydrated_digest) in &hydrated.interface_digests {
        match current.current_interface_digests.get(path) {
            Some(curr_digest) if curr_digest != hydrated_digest => {
                interface_paths_drifted.push(path.clone());
                reasons.push(format!(
                    "interface '{path}' digest drifted from {hydrated_digest} to {curr_digest}"
                ));
            }
            None => {
                interface_paths_drifted.push(path.clone());
                reasons.push(format!(
                    "interface '{path}' present at hydration is missing or removed"
                ));
            }
            Some(_) => {}
        }
    }
    interface_paths_drifted.sort();
    interface_paths_drifted.dedup();

    let any_drift = base_commit_drifted
        || living_spec_drifted
        || policy_drifted
        || !interface_paths_drifted.is_empty();

    let (status, rehydration_required) = if any_drift {
        (CapsuleDriftStatus::StaleRequiresRehydration, true)
    } else if unobserved {
        (CapsuleDriftStatus::UnknownUnobserved, true)
    } else {
        (CapsuleDriftStatus::Fresh, false)
    };

    let mut receipt = ContextCapsuleDriftReceipt {
        schema: CONTEXT_CAPSULE_DRIFT_SCHEMA.to_string(),
        capsule_hash: hydrated.capsule_hash.clone(),
        repo_id: hydrated.repo_id.clone(),
        status,
        rehydration_required,
        base_commit_drifted,
        living_spec_drifted,
        policy_drifted,
        interface_paths_drifted,
        hydrated_base_commit_sha: hydrated.base_commit_sha.clone(),
        current_commit_sha: current.current_commit_sha.clone(),
        reasons,
        evaluated_at_unix: current.observed_at_unix,
        receipt_sha256: String::new(),
    };
    receipt.receipt_sha256 = compute_drift_receipt_digest(&receipt)?;
    Ok(receipt)
}

fn compute_drift_receipt_digest(r: &ContextCapsuleDriftReceipt) -> Result<String, DecapodError> {
    let payload = serde_json::json!({
        "schema": r.schema,
        "capsule_hash": r.capsule_hash,
        "repo_id": r.repo_id,
        "status": r.status,
        "rehydration_required": r.rehydration_required,
        "base_commit_drifted": r.base_commit_drifted,
        "living_spec_drifted": r.living_spec_drifted,
        "policy_drifted": r.policy_drifted,
        "interface_paths_drifted": r.interface_paths_drifted,
        "hydrated_base_commit_sha": r.hydrated_base_commit_sha,
        "current_commit_sha": r.current_commit_sha,
        "reasons": r.reasons,
    });
    let bytes = serde_json::to_vec(&payload)
        .map_err(|e| DecapodError::ValidationError(format!("drift receipt hashing failed: {e}")))?;
    Ok(sha256_hex(&bytes))
}

// --- Anti-Flattening FleetDispute Arena ---

/// Individual agent/reviewer position preserved inside a `FleetDispute` without silent override.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DisputePosition {
    pub principal_id: String,
    pub claim_id: String,
    pub knowledge_status: KnowledgeStatus,
    pub lease_generation: u32,
    pub artifact_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample_id: Option<String>,
    pub summary: String,
    pub submitted_at_unix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FleetDisputeStatus {
    Open,
    ResolvedByIndependentExecution,
    ResolvedByScopedAdjudication,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisputeResolutionKind {
    IndependentExecution,
    ScopedHumanAdjudication,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisputeResolutionRecord {
    pub kind: DisputeResolutionKind,
    pub adjudicator_principal_id: String,
    pub candidate_sha: String,
    pub proof_or_decision_digest: String,
    pub winning_claim_id: Option<String>,
    pub rationale: String,
    pub resolved_at_unix: u64,
}

/// Anti-flattening dispute node preserving all conflicting agent claims, leases, and counterexamples
/// on a shared `(repo_id, candidate_sha, requirement_id)` subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetDispute {
    pub schema: String,
    pub dispute_id: String,
    pub repo_id: String,
    pub candidate_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub requirement_id: String,
    pub status: FleetDisputeStatus,
    /// Hard anti-flattening invariant: `true` guarantees all competing positions remain preserved.
    pub preserves_all_competing_positions: bool,
    pub positions: Vec<DisputePosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<DisputeResolutionRecord>,
    pub dispute_sha256: String,
}

impl FleetDispute {
    pub fn compute_digest(&self) -> Result<String, DecapodError> {
        let mut sorted = self.positions.clone();
        sorted.sort();
        let payload = serde_json::json!({
            "schema": self.schema,
            "dispute_id": self.dispute_id,
            "repo_id": self.repo_id,
            "candidate_sha": self.candidate_sha,
            "hash_alg": self.hash_alg,
            "requirement_id": self.requirement_id,
            "status": self.status,
            "positions": sorted,
            "resolution": self.resolution,
        });
        let bytes = serde_json::to_vec(&payload).map_err(|e| {
            DecapodError::ValidationError(format!("dispute digest serialization failed: {e}"))
        })?;
        Ok(sha256_hex(&bytes))
    }

    /// Detect whether two positions conflict on factual truth, counterexample, or artifact digest.
    pub fn positions_conflict(a: &DisputePosition, b: &DisputePosition) -> bool {
        if a.principal_id == b.principal_id && a.claim_id == b.claim_id {
            return false;
        }
        let status_conflict = (a.knowledge_status.is_factual_claim()
            && matches!(b.knowledge_status, KnowledgeStatus::Refuted))
            || (b.knowledge_status.is_factual_claim()
                && matches!(a.knowledge_status, KnowledgeStatus::Refuted))
            || a.knowledge_status != b.knowledge_status;
        let artifact_conflict = a.artifact_digest != b.artifact_digest;
        let counterexample_conflict = a.counterexample_id != b.counterexample_id;
        let lease_conflict =
            a.principal_id != b.principal_id && a.lease_generation == b.lease_generation;
        status_conflict || artifact_conflict || counterexample_conflict || lease_conflict
    }
}

/// Deterministic in-memory/serializable arena for concurrent agent disputes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetDisputeArena {
    pub disputes: BTreeMap<String, FleetDispute>,
}

impl FleetDisputeArena {
    /// Submit a position for `(repo_id, candidate_sha, requirement_id)`.
    ///
    /// Hard anti-flattening invariant: never drops or overwrites an existing
    /// position from another principal; appends both into a typed `FleetDispute`
    /// whenever conflict exists and re-opens resolved disputes if a new conflicting
    /// artifact arrives.
    pub fn submit_position(
        &mut self,
        repo_id: &str,
        candidate_sha: &str,
        hash_alg: GitHashAlg,
        requirement_id: &str,
        mut position: DisputePosition,
    ) -> Result<FleetDispute, DecapodError> {
        validate_canonical_repo_id(repo_id)?;
        hash_alg.validate_sha(candidate_sha)?;
        validate_principal_id(&position.principal_id)?;
        validate_sha256_hex("position.artifact_digest", &position.artifact_digest)?;
        if requirement_id.trim().is_empty() || position.claim_id.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "DISPUTE_INVALID_INPUT: requirement_id and claim_id must be non-empty".to_string(),
            ));
        }
        position.summary = redact_string(&position.summary);

        let key = format!("{repo_id}::{candidate_sha}::{requirement_id}");
        let dispute_id = format!("disp_{}", &sha256_hex(key.as_bytes())[..16]);

        let entry = self
            .disputes
            .entry(dispute_id.clone())
            .or_insert_with(|| FleetDispute {
                schema: FLEET_DISPUTE_SCHEMA.to_string(),
                dispute_id: dispute_id.clone(),
                repo_id: repo_id.to_string(),
                candidate_sha: candidate_sha.to_string(),
                hash_alg,
                requirement_id: requirement_id.to_string(),
                status: FleetDisputeStatus::Open,
                preserves_all_competing_positions: true,
                positions: Vec::new(),
                resolution: None,
                dispute_sha256: String::new(),
            });

        if entry.positions.len() >= MAX_DISPUTE_POSITIONS {
            return Err(DecapodError::ValidationError(format!(
                "DISPUTE_CAPACITY_EXCEEDED: dispute '{}' reached {MAX_DISPUTE_POSITIONS} positions",
                entry.dispute_id
            )));
        }

        // Prevent silent overwrite of a previous principal's claim under the same claim_id.
        if let Some(existing) = entry
            .positions
            .iter()
            .find(|p| p.claim_id == position.claim_id && p.principal_id != position.principal_id)
        {
            return Err(DecapodError::ValidationError(format!(
                "DISPUTE_FLATTENING_FORBIDDEN: claim_id '{}' already owned by '{}'; cannot overwrite from '{}'",
                existing.claim_id, existing.principal_id, position.principal_id
            )));
        }

        let conflicts_with_existing = entry
            .positions
            .iter()
            .any(|p| FleetDispute::positions_conflict(p, &position));
        if !entry.positions.contains(&position) {
            entry.positions.push(position);
            entry.positions.sort();
        }
        if conflicts_with_existing {
            entry.status = FleetDisputeStatus::Open;
            entry.resolution = None;
        }
        entry.dispute_sha256 = entry.compute_digest()?;
        Ok(entry.clone())
    }

    /// Resolve a dispute strictly via independent execution or scoped human adjudication.
    ///
    /// Hard invariant: any disputing agent attempting self-adjudication fails closed with
    /// `DISPUTE_SELF_ADJUDICATION_FORBIDDEN`.
    pub fn resolve_dispute(
        &mut self,
        dispute_id: &str,
        mut resolution: DisputeResolutionRecord,
    ) -> Result<FleetDispute, DecapodError> {
        validate_principal_id(&resolution.adjudicator_principal_id)?;
        validate_sha256_hex(
            "proof_or_decision_digest",
            &resolution.proof_or_decision_digest,
        )?;
        if resolution.rationale.trim().is_empty() {
            return Err(DecapodError::ValidationError(
                "DISPUTE_RESOLUTION_RATIONALE_REQUIRED: non-empty rationale is required"
                    .to_string(),
            ));
        }
        resolution.rationale = redact_string(&resolution.rationale);

        let dispute = self.disputes.get_mut(dispute_id).ok_or_else(|| {
            DecapodError::NotFound(format!("FleetDispute '{dispute_id}' not found"))
        })?;
        if resolution.candidate_sha != dispute.candidate_sha {
            return Err(DecapodError::ValidationError(format!(
                "DISPUTE_RESOLUTION_SHA_MISMATCH: resolution targets '{}' but dispute targets '{}'",
                resolution.candidate_sha, dispute.candidate_sha
            )));
        }

        // Disputing principals can NEVER self-adjudicate their own conflict.
        if dispute
            .positions
            .iter()
            .any(|p| p.principal_id == resolution.adjudicator_principal_id)
        {
            return Err(DecapodError::ValidationError(format!(
                "DISPUTE_SELF_ADJUDICATION_FORBIDDEN: disputing principal '{}' cannot adjudicate dispute '{dispute_id}'; independent execution or distinct human adjudication is required",
                resolution.adjudicator_principal_id
            )));
        }

        if let Some(winning) = &resolution.winning_claim_id
            && !dispute.positions.iter().any(|p| &p.claim_id == winning)
        {
            return Err(DecapodError::ValidationError(format!(
                "DISPUTE_UNKNOWN_WINNING_CLAIM: claim_id '{winning}' is not part of dispute '{dispute_id}'"
            )));
        }

        dispute.status = match resolution.kind {
            DisputeResolutionKind::IndependentExecution => {
                FleetDisputeStatus::ResolvedByIndependentExecution
            }
            DisputeResolutionKind::ScopedHumanAdjudication => {
                FleetDisputeStatus::ResolvedByScopedAdjudication
            }
        };
        dispute.resolution = Some(resolution);
        dispute.dispute_sha256 = dispute.compute_digest()?;
        Ok(dispute.clone())
    }
}

/// Top-level `decapod.fleet-projection.v1` combining live presence, capsule drift receipts,
/// and anti-flattening active disputes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetProjectionV1 {
    pub schema: String,
    pub repo_id: String,
    pub current_head_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub read_only: bool,
    pub authoritative: bool,
    pub presences: Vec<FleetPresence>,
    pub capsule_drift_receipts: Vec<ContextCapsuleDriftReceipt>,
    pub disputes: Vec<FleetDispute>,
    pub generated_at_unix: u64,
    pub projection_sha256: String,
}

pub fn build_fleet_projection(
    repo_id: &str,
    current_head_sha: &str,
    hash_alg: GitHashAlg,
    mut presences: Vec<FleetPresence>,
    capsule_drift_receipts: Vec<ContextCapsuleDriftReceipt>,
    mut disputes: Vec<FleetDispute>,
    now_unix: u64,
) -> Result<FleetProjectionV1, DecapodError> {
    validate_canonical_repo_id(repo_id)?;
    hash_alg.validate_sha(current_head_sha)?;
    for p in &mut presences {
        p.validate_and_redact()?;
    }
    presences.sort_by(|a, b| {
        a.principal_id
            .cmp(&b.principal_id)
            .then_with(|| a.branch.cmp(&b.branch))
    });
    disputes.sort_by(|a, b| a.dispute_id.cmp(&b.dispute_id));

    let payload = serde_json::json!({
        "schema": FLEET_PROJECTION_SCHEMA,
        "repo_id": repo_id,
        "current_head_sha": current_head_sha,
        "hash_alg": hash_alg,
        "presences": presences,
        "capsule_drift_receipts": capsule_drift_receipts,
        "disputes": disputes,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| {
        DecapodError::ValidationError(format!("fleet projection serialization failed: {e}"))
    })?;

    Ok(FleetProjectionV1 {
        schema: FLEET_PROJECTION_SCHEMA.to_string(),
        repo_id: repo_id.to_string(),
        current_head_sha: current_head_sha.to_string(),
        hash_alg,
        read_only: true,
        authoritative: false,
        presences,
        capsule_drift_receipts,
        disputes,
        generated_at_unix: now_unix,
        projection_sha256: sha256_hex(&bytes),
    })
}

// --- Bounded Zero-Transcript `decapod.handoff-envelope.v2` ---

/// Narrowed delegation grant carried inside `decapod.handoff-envelope.v2`.
/// A handoff can ONLY narrow ops and paths relative to the parent grant, NEVER widen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegationGrant {
    pub grantor_principal_id: String,
    pub grantee_principal_id: String,
    pub parent_allowed_ops: BTreeSet<String>,
    pub delegated_ops: BTreeSet<String>,
    pub parent_allowed_paths: BTreeSet<String>,
    pub delegated_paths: BTreeSet<String>,
    pub expires_at_unix: u64,
}

impl DelegationGrant {
    pub fn validate(&self, now_unix: u64) -> Result<(), DecapodError> {
        validate_principal_id(&self.grantor_principal_id)?;
        validate_principal_id(&self.grantee_principal_id)?;
        if self.expires_at_unix <= now_unix {
            return Err(DecapodError::ValidationError(format!(
                "DELEGATION_EXPIRED: delegation grant expired at {} (now={now_unix})",
                self.expires_at_unix
            )));
        }
        if self.delegated_ops.is_empty() || self.delegated_paths.is_empty() {
            return Err(DecapodError::ValidationError(
                "DELEGATION_EMPTY_SCOPE: delegated_ops and delegated_paths must be non-empty"
                    .to_string(),
            ));
        }
        for op in &self.delegated_ops {
            if !self.parent_allowed_ops.contains(op) {
                return Err(DecapodError::ValidationError(format!(
                    "DELEGATION_WIDENING_FORBIDDEN: delegated op '{op}' is not permitted by parent_allowed_ops"
                )));
            }
        }
        for child_path in &self.delegated_paths {
            if child_path.contains("..") || Path::new(child_path).is_absolute() {
                return Err(DecapodError::ValidationError(format!(
                    "DELEGATION_INVALID_PATH: delegated path '{child_path}' must be safe repo-relative"
                )));
            }
            let covered = self
                .parent_allowed_paths
                .iter()
                .any(|parent| path_is_within_scope(child_path, parent));
            if !covered {
                return Err(DecapodError::ValidationError(format!(
                    "DELEGATION_WIDENING_FORBIDDEN: delegated path '{child_path}' widens beyond parent_allowed_paths"
                )));
            }
        }
        Ok(())
    }
}

fn path_is_within_scope(child: &str, parent: &str) -> bool {
    let p = parent.trim_end_matches('/');
    let c = child.trim_end_matches('/');
    if p == "." || p == "*" || p == c {
        return true;
    }
    c.starts_with(&format!("{p}/"))
}

/// Structured verified/open epistemic claim summary carried in a zero-transcript handoff.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffClaimSummary {
    pub claim_id: String,
    pub statement: String,
    pub knowledge_status: KnowledgeStatus,
    pub evidence_digest: String,
}

/// Unified `decapod.handoff-envelope.v2` epistemic custody packet (`<= 256 KiB`, zero raw transcript).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffEnvelopeV2 {
    pub schema: String,
    pub handoff_id: String,
    pub task_id: String,
    pub repo_id: String,
    pub branch: String,
    pub commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub from_principal_id: String,
    pub to_principal_id: String,
    /// Must be `LeaseLifecycle::Yielded` for atomic handoff fencing.
    pub source_lease_lifecycle: LeaseLifecycle,
    /// Source lease generation (`>= 1`).
    pub source_lease_generation: u32,
    /// Must equal `source_lease_generation + 1` to fence out stale source writers.
    pub next_minimum_lease_generation: u32,
    pub delegation_grant: DelegationGrant,
    pub intent_anchor: String,
    #[serde(default)]
    pub consumed_capsule_digests: Vec<String>,
    #[serde(default)]
    pub claims: Vec<HandoffClaimSummary>,
    #[serde(default)]
    pub open_epistemic_unknowns: Vec<String>,
    #[serde(default)]
    pub active_counterexamples: Vec<String>,
    #[serde(default)]
    pub active_dispute_ids: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    /// Must always be `true`; raw conversation transcripts are strictly prohibited.
    pub zero_raw_transcript: bool,
    pub compiled_at_unix: u64,
    pub envelope_sha256: String,
}

/// Input parameters for compiling a `decapod.handoff-envelope.v2` packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffCompileRequest {
    pub handoff_id: String,
    pub task_id: String,
    pub repo_id: String,
    pub branch: String,
    pub commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub from_principal_id: String,
    pub to_principal_id: String,
    pub source_lease_lifecycle: LeaseLifecycle,
    pub source_lease_generation: u32,
    pub delegation_grant: DelegationGrant,
    pub intent_anchor: String,
    #[serde(default)]
    pub consumed_capsule_digests: Vec<String>,
    #[serde(default)]
    pub claims: Vec<HandoffClaimSummary>,
    #[serde(default)]
    pub open_epistemic_unknowns: Vec<String>,
    #[serde(default)]
    pub active_counterexamples: Vec<String>,
    #[serde(default)]
    pub active_dispute_ids: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffVerificationResult {
    pub verified: bool,
    pub handoff_id: String,
    pub task_id: String,
    pub serialized_bytes: usize,
    pub next_minimum_lease_generation: u32,
    pub envelope_sha256: String,
}

fn handoff_successor(source: u32) -> Result<u32, DecapodError> {
    source.checked_add(1).filter(|_| source != 0).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "HANDOFF_LEASE_FENCE_INVALID: generation {source} must be positive and have a representable successor"
        ))
    })
}

/// Compile a bounded (`<= 256 KiB`), zero-transcript `decapod.handoff-envelope.v2` packet
/// enforcing atomic `Yielded` lease fencing and strict `DelegationGrant` narrowing.
pub fn compile_handoff_envelope_v2(
    req: HandoffCompileRequest,
    now_unix: u64,
) -> Result<HandoffEnvelopeV2, DecapodError> {
    let mut envelope = HandoffEnvelopeV2 {
        schema: HANDOFF_ENVELOPE_V2_SCHEMA.to_string(),
        handoff_id: req.handoff_id,
        task_id: req.task_id,
        repo_id: req.repo_id,
        branch: req.branch,
        commit_sha: req.commit_sha,
        hash_alg: req.hash_alg,
        from_principal_id: req.from_principal_id,
        to_principal_id: req.to_principal_id,
        source_lease_lifecycle: req.source_lease_lifecycle,
        source_lease_generation: req.source_lease_generation,
        next_minimum_lease_generation: handoff_successor(req.source_lease_generation)?,
        delegation_grant: req.delegation_grant,
        intent_anchor: req.intent_anchor,
        consumed_capsule_digests: req.consumed_capsule_digests,
        claims: req.claims,
        open_epistemic_unknowns: req.open_epistemic_unknowns,
        active_counterexamples: req.active_counterexamples,
        active_dispute_ids: req.active_dispute_ids,
        next_steps: req.next_steps,
        zero_raw_transcript: true,
        compiled_at_unix: now_unix,
        envelope_sha256: String::new(),
    };
    envelope.consumed_capsule_digests.sort();
    envelope.consumed_capsule_digests.dedup();
    envelope.claims.sort();
    envelope.claims.dedup();
    envelope.active_counterexamples.sort();
    envelope.active_counterexamples.dedup();
    envelope.active_dispute_ids.sort();
    envelope.active_dispute_ids.dedup();

    envelope.envelope_sha256 = compute_handoff_digest(&envelope)?;
    verify_handoff_envelope_v2(&envelope, now_unix)?;
    Ok(envelope)
}

/// Verify a `decapod.handoff-envelope.v2` packet for size bounds (`<= 256 KiB`),
/// atomic `Yielded` lease fencing, strict delegation narrowing, zero raw transcripts/secrets,
/// and exact SHA-256 tamper integrity.
pub fn verify_handoff_envelope_v2(
    envelope: &HandoffEnvelopeV2,
    now_unix: u64,
) -> Result<HandoffVerificationResult, DecapodError> {
    if envelope.schema != HANDOFF_ENVELOPE_V2_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_SCHEMA_MISMATCH: expected '{HANDOFF_ENVELOPE_V2_SCHEMA}', got '{}'",
            envelope.schema
        )));
    }
    if !envelope.zero_raw_transcript {
        return Err(DecapodError::ValidationError(
            "HANDOFF_TRANSCRIPT_FORBIDDEN: zero_raw_transcript MUST be true".to_string(),
        ));
    }
    validate_canonical_repo_id(&envelope.repo_id)?;
    envelope.hash_alg.validate_sha(&envelope.commit_sha)?;
    validate_principal_id(&envelope.from_principal_id)?;
    validate_principal_id(&envelope.to_principal_id)?;
    if envelope.task_id.trim().is_empty() || envelope.handoff_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "HANDOFF_INVALID_ID: handoff_id and task_id must be non-empty".to_string(),
        ));
    }
    if envelope.source_lease_lifecycle != LeaseLifecycle::Yielded {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_LEASE_NOT_YIELDED: source lease lifecycle must be 'yielded' before handoff, got '{}'",
            envelope.source_lease_lifecycle.as_str()
        )));
    }
    if envelope.next_minimum_lease_generation
        != handoff_successor(envelope.source_lease_generation)?
    {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_LEASE_FENCE_INVALID: source_lease_generation={} must be >= 1 and next_minimum_lease_generation={} must equal source+1",
            envelope.source_lease_generation, envelope.next_minimum_lease_generation
        )));
    }
    if envelope.delegation_grant.grantor_principal_id != envelope.from_principal_id
        || envelope.delegation_grant.grantee_principal_id != envelope.to_principal_id
    {
        return Err(DecapodError::ValidationError(
            "HANDOFF_DELEGATION_PRINCIPAL_MISMATCH: delegation grant grantor/grantee must match handoff from/to principals"
                .to_string(),
        ));
    }
    envelope.delegation_grant.validate(now_unix)?;

    // Reject raw transcripts, secret leaks, and oversized narrative fields.
    check_no_transcript_or_secret("intent_anchor", &envelope.intent_anchor)?;
    for u in &envelope.open_epistemic_unknowns {
        check_no_transcript_or_secret("open_epistemic_unknown", u)?;
    }
    for step in &envelope.next_steps {
        check_no_transcript_or_secret("next_step", step)?;
    }
    for claim in &envelope.claims {
        check_no_transcript_or_secret("claim.statement", &claim.statement)?;
        validate_sha256_hex("claim.evidence_digest", &claim.evidence_digest)?;
    }

    // Hard byte ceiling check (`<= 256 KiB`).
    let serialized = serde_json::to_vec(envelope)
        .map_err(|e| DecapodError::ValidationError(format!("handoff serialization failed: {e}")))?;
    if serialized.len() > MAX_HANDOFF_ENVELOPE_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_SIZE_EXCEEDED: handoff envelope is {} bytes, exceeding bounded ceiling {} bytes (256 KiB)",
            serialized.len(),
            MAX_HANDOFF_ENVELOPE_BYTES
        )));
    }

    // Tamper check.
    let computed = compute_handoff_digest(envelope)?;
    if computed != envelope.envelope_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_DIGEST_MISMATCH: envelope_sha256 '{}' does not match computed '{computed}' (tampering detected)",
            envelope.envelope_sha256
        )));
    }

    Ok(HandoffVerificationResult {
        verified: true,
        handoff_id: envelope.handoff_id.clone(),
        task_id: envelope.task_id.clone(),
        serialized_bytes: serialized.len(),
        next_minimum_lease_generation: envelope.next_minimum_lease_generation,
        envelope_sha256: computed,
    })
}

fn check_no_transcript_or_secret(field: &str, text: &str) -> Result<(), DecapodError> {
    if text.len() > MAX_HANDOFF_TEXT_FIELD_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_TRANSCRIPT_FORBIDDEN: field '{field}' ({} bytes) exceeds bounded epistemic field limit {MAX_HANDOFF_TEXT_FIELD_BYTES} bytes",
            text.len()
        )));
    }
    for marker in FORBIDDEN_TRANSCRIPT_MARKERS {
        if text.contains(marker) {
            return Err(DecapodError::ValidationError(format!(
                "HANDOFF_TRANSCRIPT_FORBIDDEN: field '{field}' contains forbidden raw transcript marker '{marker}'"
            )));
        }
    }
    // Reject multi-turn chat transcript blocks (`User:` + `Assistant:` together).
    let lower = text.to_ascii_lowercase();
    if lower.contains("user:") && lower.contains("assistant:") {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_TRANSCRIPT_FORBIDDEN: field '{field}' appears to embed raw conversation transcript turns"
        )));
    }
    // Reject raw secrets using Decapod's redactor.
    if redact_string(text) != text {
        return Err(DecapodError::ValidationError(format!(
            "HANDOFF_SECRET_LEAK_FORBIDDEN: field '{field}' contains unredacted secret or credential material"
        )));
    }
    Ok(())
}

fn compute_handoff_digest(e: &HandoffEnvelopeV2) -> Result<String, DecapodError> {
    let payload = serde_json::json!({
        "schema": e.schema,
        "handoff_id": e.handoff_id,
        "task_id": e.task_id,
        "repo_id": e.repo_id,
        "branch": e.branch,
        "commit_sha": e.commit_sha,
        "hash_alg": e.hash_alg,
        "from_principal_id": e.from_principal_id,
        "to_principal_id": e.to_principal_id,
        "source_lease_lifecycle": e.source_lease_lifecycle,
        "source_lease_generation": e.source_lease_generation,
        "next_minimum_lease_generation": e.next_minimum_lease_generation,
        "delegation_grant": e.delegation_grant,
        "intent_anchor": e.intent_anchor,
        "consumed_capsule_digests": e.consumed_capsule_digests,
        "claims": e.claims,
        "open_epistemic_unknowns": e.open_epistemic_unknowns,
        "active_counterexamples": e.active_counterexamples,
        "active_dispute_ids": e.active_dispute_ids,
        "next_steps": e.next_steps,
        "zero_raw_transcript": e.zero_raw_transcript,
        "compiled_at_unix": e.compiled_at_unix,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|err| {
        DecapodError::ValidationError(format!("handoff digest serialization failed: {err}"))
    })?;
    Ok(sha256_hex(&bytes))
}

// --- Closed-Loop `decapod.postmortem.v1` Proposal Generator ---

/// Incident root-cause bundle input to `generate_postmortem_proposal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentRootCauseBundle {
    pub incident_id: String,
    pub repo_id: String,
    pub culprit_commit_sha: String,
    #[serde(default)]
    pub hash_alg: GitHashAlg,
    pub severity: String,
    pub root_cause_summary: String,
    #[serde(default)]
    pub affected_paths: Vec<String>,
    #[serde(default)]
    pub counterexample_ids: Vec<String>,
    #[serde(default)]
    pub violated_invariants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivingSpecDiffProposal {
    pub spec_path: String,
    pub section: String,
    pub proposed_addition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemediationTodoProposal {
    pub title: String,
    pub priority: String,
    pub tags: Vec<String>,
    pub incident_ref: String,
}

/// Closed-loop `decapod.postmortem.v1` proposal linking incidents to regression
/// counterexamples, living-spec diffs, and remediation todos (proposal-only, never auto-applied).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostmortemProposalV1 {
    pub schema: String,
    pub incident_id: String,
    pub repo_id: String,
    pub culprit_commit_sha: String,
    pub hash_alg: GitHashAlg,
    pub proposal_only: bool,
    pub auto_applied: bool,
    pub root_cause_summary: String,
    pub regression_counterexample_ids: Vec<String>,
    pub living_spec_diff_proposals: Vec<LivingSpecDiffProposal>,
    pub remediation_todos: Vec<RemediationTodoProposal>,
    pub generated_at_unix: u64,
    pub proposal_sha256: String,
}

pub fn generate_postmortem_proposal(
    bundle: &IncidentRootCauseBundle,
    now_unix: u64,
) -> Result<PostmortemProposalV1, DecapodError> {
    validate_canonical_repo_id(&bundle.repo_id)?;
    bundle.hash_alg.validate_sha(&bundle.culprit_commit_sha)?;
    if bundle.incident_id.trim().is_empty() || bundle.root_cause_summary.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "POSTMORTEM_INVALID_INPUT: incident_id and root_cause_summary are required".to_string(),
        ));
    }

    let safe_summary = redact_string(&bundle.root_cause_summary);
    let mut counterexamples = bundle.counterexample_ids.clone();
    counterexamples.sort();
    counterexamples.dedup();
    if counterexamples.is_empty() {
        counterexamples.push(format!("cx:regression:{}", bundle.incident_id));
    }

    let mut living_spec_diff_proposals = vec![
        LivingSpecDiffProposal {
            spec_path: ".decapod/managed/specs/ARCHITECTURE.md".to_string(),
            section: "Failure Modes & Boundaries".to_string(),
            proposed_addition: format!(
                "Document invariant guard for incident {} (culprit {}): {}",
                bundle.incident_id,
                &bundle.culprit_commit_sha[..bundle.culprit_commit_sha.len().min(12)],
                safe_summary
            ),
        },
        LivingSpecDiffProposal {
            spec_path: ".decapod/managed/specs/SECURITY.md".to_string(),
            section: "Regression Controls".to_string(),
            proposed_addition: format!(
                "Track counterexample(s) [{}] covering violated invariants [{}].",
                counterexamples.join(", "),
                bundle.violated_invariants.join(", ")
            ),
        },
    ];
    if !bundle.affected_paths.is_empty() {
        living_spec_diff_proposals.push(LivingSpecDiffProposal {
            spec_path: ".decapod/managed/specs/INTERFACES.md".to_string(),
            section: "Contract Invariants".to_string(),
            proposed_addition: format!(
                "Tighten contract preconditions for affected paths: {}",
                bundle.affected_paths.join(", ")
            ),
        });
    }

    let priority = if bundle.severity.eq_ignore_ascii_case("sev0")
        || bundle.severity.eq_ignore_ascii_case("sev1")
        || bundle.severity.eq_ignore_ascii_case("critical")
    {
        "high"
    } else {
        "medium"
    };

    let remediation_todos = vec![
        RemediationTodoProposal {
            title: format!(
                "[postmortem:{}] Add deterministic regression counterexample and guard",
                bundle.incident_id
            ),
            priority: priority.to_string(),
            tags: vec![
                "postmortem".to_string(),
                "regression".to_string(),
                bundle.incident_id.clone(),
            ],
            incident_ref: format!("incident:{}", bundle.incident_id),
        },
        RemediationTodoProposal {
            title: format!(
                "[postmortem:{}] Update living specs with incident boundary and invariant",
                bundle.incident_id
            ),
            priority: "medium".to_string(),
            tags: vec![
                "postmortem".to_string(),
                "specs".to_string(),
                bundle.incident_id.clone(),
            ],
            incident_ref: format!("incident:{}", bundle.incident_id),
        },
    ];

    let payload = serde_json::json!({
        "schema": POSTMORTEM_PROPOSAL_SCHEMA,
        "incident_id": bundle.incident_id,
        "repo_id": bundle.repo_id,
        "culprit_commit_sha": bundle.culprit_commit_sha,
        "root_cause_summary": safe_summary,
        "regression_counterexample_ids": counterexamples,
        "living_spec_diff_proposals": living_spec_diff_proposals,
        "remediation_todos": remediation_todos,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| {
        DecapodError::ValidationError(format!("postmortem serialization failed: {e}"))
    })?;

    Ok(PostmortemProposalV1 {
        schema: POSTMORTEM_PROPOSAL_SCHEMA.to_string(),
        incident_id: bundle.incident_id.clone(),
        repo_id: bundle.repo_id.clone(),
        culprit_commit_sha: bundle.culprit_commit_sha.clone(),
        hash_alg: bundle.hash_alg,
        proposal_only: true,
        auto_applied: false,
        root_cause_summary: safe_summary,
        regression_counterexample_ids: counterexamples,
        living_spec_diff_proposals,
        remediation_todos,
        generated_at_unix: now_unix,
        proposal_sha256: sha256_hex(&bytes),
    })
}

// --- CLI Surface (`decapod fleet ...`) ---

#[derive(Args, Debug)]
pub struct FleetCli {
    #[clap(subcommand)]
    pub command: FleetCommand,
}

#[derive(Subcommand, Debug)]
pub enum FleetCommand {
    /// Evaluate context-capsule staleness/drift between hydration snapshot and current state JSON files.
    CapsuleDrift {
        #[clap(long)]
        hydrated: PathBuf,
        #[clap(long)]
        current: PathBuf,
    },
    /// Compile a bounded (<= 256 KiB), zero-transcript decapod.handoff-envelope.v2 packet from JSON input.
    HandoffCompile {
        #[clap(long)]
        input: PathBuf,
        #[clap(long)]
        output: Option<PathBuf>,
    },
    /// Verify a decapod.handoff-envelope.v2 JSON packet (size, yielded lease fence, delegation narrowing, zero transcript, SHA-256).
    HandoffVerify {
        #[clap(long)]
        envelope: PathBuf,
    },
    /// Generate a closed-loop decapod.postmortem.v1 proposal from an IncidentRootCauseBundle JSON file.
    Postmortem {
        #[clap(long)]
        incident: PathBuf,
    },
}

pub fn run_fleet_cli(cli: FleetCli, _cwd: &Path) -> Result<(), DecapodError> {
    let now = now_unix_secs();
    match cli.command {
        FleetCommand::CapsuleDrift { hydrated, current } => {
            let h: HydratedCapsuleSnapshot = serde_json::from_str(
                &fs::read_to_string(&hydrated).map_err(DecapodError::IoError)?,
            )
            .map_err(|e| {
                DecapodError::ValidationError(format!("invalid hydrated snapshot: {e}"))
            })?;
            let c: CurrentRepoContextState =
                serde_json::from_str(&fs::read_to_string(&current).map_err(DecapodError::IoError)?)
                    .map_err(|e| {
                        DecapodError::ValidationError(format!("invalid current state: {e}"))
                    })?;
            let receipt = evaluate_context_capsule_drift(&h, &c)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&receipt).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        FleetCommand::HandoffCompile { input, output } => {
            let req: HandoffCompileRequest =
                serde_json::from_str(&fs::read_to_string(&input).map_err(DecapodError::IoError)?)
                    .map_err(|e| {
                    DecapodError::ValidationError(format!("invalid handoff compile input: {e}"))
                })?;
            let env = compile_handoff_envelope_v2(req, now)?;
            let rendered = serde_json::to_string_pretty(&env)
                .map_err(|e| DecapodError::ValidationError(format!("serialization failed: {e}")))?;
            if let Some(out) = output {
                fs::write(out, &rendered).map_err(DecapodError::IoError)?;
            }
            println!("{rendered}");
            Ok(())
        }
        FleetCommand::HandoffVerify { envelope } => {
            let raw = fs::read_to_string(&envelope).map_err(DecapodError::IoError)?;
            if raw.len() > MAX_HANDOFF_ENVELOPE_BYTES {
                return Err(DecapodError::ValidationError(format!(
                    "HANDOFF_SIZE_EXCEEDED: file size {} bytes exceeds 256 KiB limit",
                    raw.len()
                )));
            }
            let parsed: HandoffEnvelopeV2 = serde_json::from_str(&raw).map_err(|e| {
                DecapodError::ValidationError(format!("invalid handoff envelope JSON: {e}"))
            })?;
            let res = verify_handoff_envelope_v2(&parsed, now)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
        FleetCommand::Postmortem { incident } => {
            let bundle: IncidentRootCauseBundle = serde_json::from_str(
                &fs::read_to_string(&incident).map_err(DecapodError::IoError)?,
            )
            .map_err(|e| DecapodError::ValidationError(format!("invalid incident bundle: {e}")))?;
            let proposal = generate_postmortem_proposal(&bundle, now)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&proposal).map_err(|e| {
                    DecapodError::ValidationError(format!("serialization failed: {e}"))
                })?
            );
            Ok(())
        }
    }
}

// --- Helpers ---

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn validate_principal_id(id: &str) -> Result<(), DecapodError> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'@' | b'/')
        })
    {
        return Err(DecapodError::ValidationError(format!(
            "INVALID_PRINCIPAL_ID: '{trimmed}' is not a valid principal identifier"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_handoff_request() -> HandoffCompileRequest {
        HandoffCompileRequest {
            handoff_id: "hoff-01".to_string(),
            task_id: "code_01test".to_string(),
            repo_id: "acme/kernel".to_string(),
            branch: "agent/a1/code_01test".to_string(),
            commit_sha: "1111111111111111111111111111111111111111".to_string(),
            hash_alg: GitHashAlg::Sha1,
            from_principal_id: "agent-alpha".to_string(),
            to_principal_id: "agent-beta".to_string(),
            source_lease_lifecycle: LeaseLifecycle::Yielded,
            source_lease_generation: 3,
            delegation_grant: DelegationGrant {
                grantor_principal_id: "agent-alpha".to_string(),
                grantee_principal_id: "agent-beta".to_string(),
                parent_allowed_ops: ["read", "write", "test"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                delegated_ops: ["read", "test"].into_iter().map(String::from).collect(),
                parent_allowed_paths: ["src/core"].into_iter().map(String::from).collect(),
                delegated_paths: ["src/core/fleet.rs"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                expires_at_unix: 1_700_005_000,
            },
            intent_anchor: "intent:todo:code_01test".to_string(),
            consumed_capsule_digests: vec!["a".repeat(64)],
            claims: vec![HandoffClaimSummary {
                claim_id: "c1".to_string(),
                statement: "Unit test suite passes on candidate commit".to_string(),
                knowledge_status: KnowledgeStatus::IndependentlyVerified,
                evidence_digest: "b".repeat(64),
            }],
            open_epistemic_unknowns: vec!["Integration shard latency unmeasured".to_string()],
            active_counterexamples: vec![],
            active_dispute_ids: vec![],
            next_steps: vec!["Run full validation on candidate".to_string()],
        }
    }

    #[test]
    fn fleet_dispute_preserves_competing_positions_and_blocks_self_adjudication() {
        let mut arena = FleetDisputeArena::default();
        let sha = "1111111111111111111111111111111111111111";
        let d1 = arena
            .submit_position(
                "acme/kernel",
                sha,
                GitHashAlg::Sha1,
                "req:auth-isolation",
                DisputePosition {
                    principal_id: "agent-a".to_string(),
                    claim_id: "claim-a".to_string(),
                    knowledge_status: KnowledgeStatus::IndependentlyVerified,
                    lease_generation: 2,
                    artifact_digest: "a".repeat(64),
                    counterexample_id: None,
                    summary: "Auth check passes".to_string(),
                    submitted_at_unix: 1_700_000_000,
                },
            )
            .expect("pos 1");
        let d2 = arena
            .submit_position(
                "acme/kernel",
                sha,
                GitHashAlg::Sha1,
                "req:auth-isolation",
                DisputePosition {
                    principal_id: "agent-b".to_string(),
                    claim_id: "claim-b".to_string(),
                    knowledge_status: KnowledgeStatus::Refuted,
                    lease_generation: 2,
                    artifact_digest: "b".repeat(64),
                    counterexample_id: Some("cx-001".to_string()),
                    summary: "Auth bypass reproduced on empty header".to_string(),
                    submitted_at_unix: 1_700_000_010,
                },
            )
            .expect("pos 2");
        assert_eq!(d1.dispute_id, d2.dispute_id);
        assert_eq!(d2.positions.len(), 2);
        assert_eq!(d2.status, FleetDisputeStatus::Open);

        // Self-adjudication by disputing agent MUST fail closed.
        let err = arena
            .resolve_dispute(
                &d2.dispute_id,
                DisputeResolutionRecord {
                    kind: DisputeResolutionKind::IndependentExecution,
                    adjudicator_principal_id: "agent-a".to_string(),
                    candidate_sha: sha.to_string(),
                    proof_or_decision_digest: "c".repeat(64),
                    winning_claim_id: Some("claim-a".to_string()),
                    rationale: "Self-approving".to_string(),
                    resolved_at_unix: 1_700_000_020,
                },
            )
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("DISPUTE_SELF_ADJUDICATION_FORBIDDEN")
        );

        // Distinct independent executor resolves cleanly while keeping both positions intact.
        let resolved = arena
            .resolve_dispute(
                &d2.dispute_id,
                DisputeResolutionRecord {
                    kind: DisputeResolutionKind::IndependentExecution,
                    adjudicator_principal_id: "verifier-ci".to_string(),
                    candidate_sha: sha.to_string(),
                    proof_or_decision_digest: "c".repeat(64),
                    winning_claim_id: Some("claim-b".to_string()),
                    rationale: "Reproduced counterexample cx-001 in clean container".to_string(),
                    resolved_at_unix: 1_700_000_030,
                },
            )
            .expect("resolved");
        assert_eq!(
            resolved.status,
            FleetDisputeStatus::ResolvedByIndependentExecution
        );
        assert_eq!(resolved.positions.len(), 2);
    }

    #[test]
    fn handoff_requires_a_representable_successor_on_both_paths() {
        let now = 1_700_000_000;
        let mut request = sample_handoff_request();
        request.source_lease_generation = u32::MAX - 1;
        let packet = compile_handoff_envelope_v2(request, now).unwrap();
        assert_eq!(
            verify_handoff_envelope_v2(&packet, now)
                .unwrap()
                .next_minimum_lease_generation,
            u32::MAX
        );

        for source in [0, u32::MAX] {
            let mut request = sample_handoff_request();
            request.source_lease_generation = source;
            assert!(
                compile_handoff_envelope_v2(request, now)
                    .unwrap_err()
                    .to_string()
                    .contains("HANDOFF_LEASE_FENCE_INVALID")
            );

            // A correctly digested packet from an older producer must fail independently.
            let mut received = packet.clone();
            received.source_lease_generation = source;
            received.next_minimum_lease_generation = source.saturating_add(1);
            received.envelope_sha256 = compute_handoff_digest(&received).unwrap();
            assert!(
                verify_handoff_envelope_v2(&received, now)
                    .unwrap_err()
                    .to_string()
                    .contains("HANDOFF_LEASE_FENCE_INVALID")
            );
        }
    }

    #[test]
    fn handoff_rejects_unyielded_widened_transcript_and_tamper() {
        let now = 1_700_000_000;
        let compiled = compile_handoff_envelope_v2(sample_handoff_request(), now).expect("compile");
        let verified = verify_handoff_envelope_v2(&compiled, now).expect("verify");
        assert!(verified.verified);
        assert_eq!(verified.next_minimum_lease_generation, 4);

        // Tamper 1 byte -> digest mismatch.
        let mut tampered = compiled.clone();
        tampered.intent_anchor.push('!');
        assert!(
            verify_handoff_envelope_v2(&tampered, now)
                .unwrap_err()
                .to_string()
                .contains("HANDOFF_DIGEST_MISMATCH")
        );

        // Non-yielded lease -> rejected.
        let mut unyielded = sample_handoff_request();
        unyielded.source_lease_lifecycle = LeaseLifecycle::Claimed;
        assert!(
            compile_handoff_envelope_v2(unyielded, now)
                .unwrap_err()
                .to_string()
                .contains("HANDOFF_LEASE_NOT_YIELDED")
        );

        // Widening delegation -> rejected.
        let mut widened = sample_handoff_request();
        widened
            .delegation_grant
            .delegated_ops
            .insert("admin".to_string());
        assert!(
            compile_handoff_envelope_v2(widened, now)
                .unwrap_err()
                .to_string()
                .contains("DELEGATION_WIDENING_FORBIDDEN")
        );

        // Raw transcript -> rejected.
        let mut transcript = sample_handoff_request();
        transcript
            .next_steps
            .push("User: do X\nAssistant: sure!".to_string());
        assert!(
            compile_handoff_envelope_v2(transcript, now)
                .unwrap_err()
                .to_string()
                .contains("HANDOFF_TRANSCRIPT_FORBIDDEN")
        );
    }
}
