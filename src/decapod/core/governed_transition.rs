//! Governed transition kernel.
//!
//! Decapod does not choose the next unit of work. It resolves canonical state,
//! decides whether an attempted transition is admissible, and decides whether
//! the resulting claim is proven. Agent-written status, notes, and booleans are
//! declarations. They are never evidence.

use crate::core::events;
use crate::core::state::{self, CanonicalSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const TRANSITION_OP: &str = "govern.transition";

/// Lifecycle of one governed attempt. These are not interchangeable with success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionPhase {
    Requested,
    Admissible,
    Rejected,
    Attempted,
    Applied,
    Validated,
    Proven,
    Failed,
    Stale,
    Unknown,
}

/// Whether a claim about resulting state is proven.
///
/// `NotProven` means the claim was not established. `Failed` means evidence
/// shows the claim is false. `Unknown` means canonical state or evidence is
/// missing, contradictory, or corrupt. `Stale` means evidence was for a
/// different governing identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofJudgment {
    Proven,
    Failed,
    NotProven,
    Stale,
    Unknown,
}

impl ProofJudgment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proven => "proven",
            Self::Failed => "failed",
            Self::NotProven => "not_proven",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_success(self) -> bool {
        matches!(self, Self::Proven)
    }
}

/// Identity of the governing inputs a proof or authorization was bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateIdentity {
    pub head: String,
    pub rules_fingerprint: String,
    pub verifier: String,
}

impl StateIdentity {
    pub fn complete(&self) -> bool {
        !blank(&self.head) && !blank(&self.rules_fingerprint) && !blank(&self.verifier)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRecord {
    pub state: StateIdentity,
    pub output_hash: String,
    pub inputs_hash: String,
    /// Observed validator outcome. This is not an agent-set completion flag.
    pub observed_pass: bool,
    pub corrupt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionClaim {
    pub declared_status: Option<String>,
    pub passes: Option<bool>,
    pub notes: Option<String>,
    pub evidence: Option<EvidenceRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionTrace {
    pub op: String,
    pub requested: String,
    pub actor: String,
    pub prior_state: String,
    pub rules_fingerprint: String,
    pub verifier: String,
    pub admission: String,
    pub scope: Vec<String>,
    pub expected_effects: Vec<String>,
    pub observed_effects: Vec<String>,
    pub evidence_hash: Option<String>,
    pub resulting_state: String,
    pub outcome: String,
    pub reason: String,
    pub freshness: String,
    /// Why the transition cannot yet be treated as proven. Absent when no blocker remains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_class: Option<String>,
    /// Capability the runtime would need before this blocker can be resolved.
    /// Recording it does not choose the next action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_capability: Option<String>,
    /// Stable attempt identifier for this transition decision (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// Explicit governing condition that controlled this outcome (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governing_condition: Option<String>,
    /// Observed resource/cost summary or `"unknown"` (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_summary: Option<String>,
    /// Next permitted recovery path for this attempt (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_permitted_recovery: Option<String>,
}

impl TransitionTrace {
    /// Attach attempt-level provenance required for terminal/stop auditability (#2589).
    pub fn with_attempt_details(
        mut self,
        attempt_id: impl Into<String>,
        governing_condition: impl Into<String>,
        cost_summary: impl Into<String>,
        next_permitted_recovery: impl Into<String>,
    ) -> Self {
        self.attempt_id = Some(attempt_id.into());
        self.governing_condition = Some(governing_condition.into());
        self.cost_summary = Some(cost_summary.into());
        self.next_permitted_recovery = Some(next_permitted_recovery.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationDecision {
    pub eligible: bool,
    pub judgment: ProofJudgment,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeClaim {
    pub actor: String,
    pub paths: BTreeSet<String>,
    pub exclusive: bool,
    pub lease_expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionRequest {
    pub actor: String,
    pub paths: BTreeSet<String>,
    pub forbidden: BTreeSet<String>,
    pub file_touch_budget: Option<usize>,
    pub authorized: StateIdentity,
    pub other_claims: Vec<ScopeClaim>,
    pub prerequisites_proven: bool,
    pub own_lease_expired: bool,
}

/// Typed admission cause. The human-readable `reason` is presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionCause {
    GoverningIdentityIncomplete,
    AuthorizationStale,
    LeaseExpired,
    BudgetExceeded,
    ForbiddenPath,
    PrerequisiteNotProven,
    ExclusiveConflict,
    /// The attempt is inside the authorized identity. This is not a blocker.
    InScope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    pub phase: TransitionPhase,
    pub reason: String,
    /// Authority for classification. Absent when the cause was not typed.
    pub cause: Option<AdmissionCause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableWork {
    pub operation_id: String,
    pub intent: String,
    pub authorized: StateIdentity,
    pub phase: TransitionPhase,
    pub mutations: Vec<String>,
    pub evidence: Option<EvidenceRecord>,
    /// Human-readable notes. Recovery must not read this field as authority.
    pub notes: String,
    pub outstanding: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    pub judgment: ProofJudgment,
    pub phase: TransitionPhase,
    pub outstanding: Vec<String>,
    pub can_resume: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub id: String,
    pub digest: String,
    pub effect: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied,
    Replay,
    Conflict,
    Unknown,
}

#[derive(Debug, Default, Clone)]
pub struct ApplyLog {
    effects: Vec<String>,
    seen: BTreeMap<String, String>,
}

impl ApplyLog {
    pub fn effects(&self) -> &[String] {
        &self.effects
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerSession {
    pub caller_id: String,
    pub foreground_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerResolution {
    pub caller_id: String,
    pub judgment: ProofJudgment,
    pub identity: Option<StateIdentity>,
    /// Own session note. Another caller's note is not copied here.
    pub own_note: String,
    pub reason: String,
}

pub fn judge_completion(claim: &CompletionClaim, current: &StateIdentity) -> ProofJudgment {
    let _declared = &claim.declared_status;
    let _passes = claim.passes;
    let _notes = &claim.notes;
    let Some(evidence) = &claim.evidence else {
        return ProofJudgment::NotProven;
    };
    if evidence.corrupt || !digest_ok(&evidence.output_hash) || !digest_ok(&evidence.inputs_hash) {
        return ProofJudgment::Unknown;
    }
    if !current.complete() || !evidence.state.complete() {
        return ProofJudgment::Unknown;
    }
    if evidence.state != *current {
        return ProofJudgment::Stale;
    }
    if evidence.observed_pass {
        ProofJudgment::Proven
    } else {
        ProofJudgment::Failed
    }
}

pub fn substantive_task_proof(artifacts: &Value) -> bool {
    let Some(results) = artifacts
        .get("proof_plan_results")
        .and_then(Value::as_array)
    else {
        return false;
    };
    results.iter().any(|result| {
        let Some(object) = result.as_object() else {
            return false;
        };
        let gate = object
            .get("proof_gate")
            .and_then(Value::as_str)
            .unwrap_or("");
        let hash = object
            .get("output_hash")
            .and_then(Value::as_str)
            .unwrap_or("");
        let status_ok = match object.get("status").and_then(Value::as_str) {
            None => true,
            Some(status) => success_word(status),
        };
        status_ok && !blank(gate) && digest_ok(hash)
    })
}

pub fn decide_publication(
    judgment: ProofJudgment,
    canonical_known: bool,
    prior_receipt: Option<&str>,
    receipt: Option<&str>,
) -> PublicationDecision {
    if !canonical_known {
        return PublicationDecision {
            eligible: false,
            judgment: ProofJudgment::Unknown,
            reason: "canonical state is missing".to_string(),
        };
    }
    if let (Some(prior), Some(receipt)) = (prior_receipt, receipt) {
        if !digest_ok(prior) || !digest_ok(receipt) {
            return PublicationDecision {
                eligible: false,
                judgment: ProofJudgment::Unknown,
                reason: "publication receipt is not a digest".to_string(),
            };
        }
        if prior != receipt {
            return PublicationDecision {
                eligible: false,
                judgment: ProofJudgment::Unknown,
                reason: "duplicate publication uses a different receipt".to_string(),
            };
        }
    }
    match judgment {
        ProofJudgment::Proven => PublicationDecision {
            eligible: true,
            judgment,
            reason: if prior_receipt.is_some() {
                "fresh proof matches the recorded publication receipt".to_string()
            } else {
                "fresh proof satisfies publication".to_string()
            },
        },
        ProofJudgment::Stale => PublicationDecision {
            eligible: false,
            judgment,
            reason: "proof is stale for the current governing identity".to_string(),
        },
        ProofJudgment::Failed => PublicationDecision {
            eligible: false,
            judgment,
            reason: "evidence shows the claim failed".to_string(),
        },
        ProofJudgment::NotProven => PublicationDecision {
            eligible: false,
            judgment,
            reason: "completion is not proven".to_string(),
        },
        ProofJudgment::Unknown => PublicationDecision {
            eligible: false,
            judgment,
            reason: "publication evidence is unknown".to_string(),
        },
    }
}

/// Interpret a caller-supplied report without authenticating its producer or
/// current applicability. Only canonical validation/admission can prove those.
pub fn project_report_publication(report: &Value) -> PublicationDecision {
    if !report.is_object() {
        return decide_publication(ProofJudgment::Unknown, false, None, None);
    }
    let status = report.get("status").and_then(Value::as_str);
    let head = first_string(report, &["head", "candidate", "git_revision"]);
    let receipt = first_string(
        report,
        &["receipt_hash", "validation_receipt_hash", "evidence_hash"],
    );
    let blockers = blocker_codes(report);
    let stale_marker = status.is_some_and(|value| value.eq_ignore_ascii_case("stale"))
        || blockers
            .iter()
            .any(|code| code.to_ascii_lowercase().contains("stale"));
    let canonical_known = head.as_deref().is_some_and(|value| !blank(value));
    if status.is_none() && head.is_none() && receipt.is_none() {
        return decide_publication(ProofJudgment::Unknown, false, None, None);
    }
    if report.get("status").is_some() && status.is_none() {
        return decide_publication(ProofJudgment::Unknown, canonical_known, None, None);
    }
    let current_rules = first_string(report, &["current_rules_fingerprint"]);
    let proof_rules = first_string(report, &["rules_fingerprint"]);
    let current_verifier = first_string(report, &["current_verifier"]);
    let proof_verifier = first_string(report, &["verifier"]);
    let judgment = if stale_marker {
        ProofJudgment::Stale
    } else if identity_pair_unknown(proof_rules.as_deref(), current_rules.as_deref())
        || identity_pair_unknown(proof_verifier.as_deref(), current_verifier.as_deref())
    {
        ProofJudgment::Unknown
    } else if identity_pair_stale(proof_rules.as_deref(), current_rules.as_deref())
        || identity_pair_stale(proof_verifier.as_deref(), current_verifier.as_deref())
    {
        ProofJudgment::Stale
    } else if status.is_some_and(failure_word) {
        ProofJudgment::Failed
    } else if receipt.as_deref().is_some_and(digest_ok)
        && status.is_some_and(success_word)
        && !canonical_known
    {
        ProofJudgment::Unknown
    } else {
        // Matching labels, a candidate and a digest are still caller data.
        ProofJudgment::NotProven
    };
    let _declared_ready = report.get("publication_ready").and_then(Value::as_bool);
    let _declared_passes = report.get("passes").and_then(Value::as_bool);
    let mut decision = decide_publication(
        judgment,
        canonical_known
            || matches!(
                judgment,
                ProofJudgment::Unknown | ProofJudgment::Stale | ProofJudgment::Failed
            ),
        None,
        receipt.as_deref(),
    );
    decision.reason = format!(
        "Caller-supplied report: {}. This projection cannot authenticate execution or current applicability; obtain canonical validation for the exact candidate and accepted base.",
        decision.reason
    );
    decision
}

pub fn admit(current: &StateIdentity, request: &AdmissionRequest) -> Admission {
    if !current.complete() || !request.authorized.complete() {
        return Admission {
            phase: TransitionPhase::Unknown,
            reason: "governing identity is incomplete".to_string(),
            cause: Some(AdmissionCause::GoverningIdentityIncomplete),
        };
    }
    if request.authorized != *current {
        return Admission {
            phase: TransitionPhase::Stale,
            reason: "authorization was not issued for the current state".to_string(),
            cause: Some(AdmissionCause::AuthorizationStale),
        };
    }
    if request.own_lease_expired {
        return Admission {
            phase: TransitionPhase::Rejected,
            reason: "caller lease is expired".to_string(),
            cause: Some(AdmissionCause::LeaseExpired),
        };
    }
    if let Some(limit) = request.file_touch_budget
        && request.paths.len() > limit
    {
        return Admission {
            phase: TransitionPhase::Rejected,
            reason: "change exceeds the file-touch budget".to_string(),
            cause: Some(AdmissionCause::BudgetExceeded),
        };
    }
    if request.paths.iter().any(|path| {
        request
            .forbidden
            .iter()
            .any(|forbidden| path == forbidden || path.starts_with(&format!("{forbidden}/")))
    }) {
        return Admission {
            phase: TransitionPhase::Rejected,
            reason: "change includes a forbidden path".to_string(),
            cause: Some(AdmissionCause::ForbiddenPath),
        };
    }
    if !request.prerequisites_proven {
        return Admission {
            phase: TransitionPhase::Rejected,
            reason: "prerequisites are not proven".to_string(),
            cause: Some(AdmissionCause::PrerequisiteNotProven),
        };
    }
    for claim in &request.other_claims {
        if claim.actor == request.actor || !claim.exclusive || claim.lease_expired {
            continue;
        }
        if claim.paths.intersection(&request.paths).next().is_some() {
            return Admission {
                phase: TransitionPhase::Rejected,
                reason: format!("exclusive scope conflicts with {}", claim.actor),
                cause: Some(AdmissionCause::ExclusiveConflict),
            };
        }
    }
    Admission {
        phase: TransitionPhase::Admissible,
        reason: "attempt is inside the authorized governing identity".to_string(),
        cause: Some(AdmissionCause::InScope),
    }
}

pub fn recover(work: Option<&DurableWork>, current: &StateIdentity, prose: &str) -> Recovery {
    let _ = prose;
    let Some(work) = work else {
        return Recovery {
            judgment: ProofJudgment::Unknown,
            phase: TransitionPhase::Unknown,
            outstanding: Vec::new(),
            can_resume: false,
            reason: "no durable governed record; conversational notes are not state".to_string(),
        };
    };
    if !current.complete() {
        return Recovery {
            judgment: ProofJudgment::Unknown,
            phase: TransitionPhase::Unknown,
            outstanding: work.outstanding.clone(),
            can_resume: false,
            reason: "current canonical identity is incomplete".to_string(),
        };
    }
    let judgment = judge_completion(
        &CompletionClaim {
            declared_status: None,
            passes: None,
            notes: Some(work.notes.clone()),
            evidence: work.evidence.clone(),
        },
        current,
    );
    let can_resume = judgment.is_success()
        || (work.authorized == *current
            && matches!(
                work.phase,
                TransitionPhase::Admissible
                    | TransitionPhase::Attempted
                    | TransitionPhase::Applied
                    | TransitionPhase::Validated
            ));
    let reason = if work.authorized != *current && !judgment.is_success() {
        "authorization was bound to a previous state".to_string()
    } else {
        match judgment {
            ProofJudgment::Proven => "evidence still matches canonical state".to_string(),
            ProofJudgment::NotProven if work.phase == TransitionPhase::Applied => {
                "mutations were recorded without a fresh proof".to_string()
            }
            ProofJudgment::NotProven => "durable record does not prove completion".to_string(),
            ProofJudgment::Stale => "recorded evidence is stale".to_string(),
            ProofJudgment::Failed => "recorded evidence failed".to_string(),
            ProofJudgment::Unknown => "recorded evidence cannot be interpreted".to_string(),
        }
    };
    Recovery {
        judgment,
        phase: if judgment.is_success() {
            TransitionPhase::Proven
        } else {
            work.phase
        },
        outstanding: if judgment.is_success() {
            Vec::new()
        } else {
            work.outstanding.clone()
        },
        can_resume,
        reason,
    }
}

pub fn apply_operation(log: &mut ApplyLog, operation: &Operation) -> ApplyOutcome {
    if blank(&operation.id) || blank(&operation.digest) {
        return ApplyOutcome::Unknown;
    }
    if let Some(previous) = log.seen.get(&operation.id) {
        return if previous == &operation.digest {
            ApplyOutcome::Replay
        } else {
            ApplyOutcome::Conflict
        };
    }
    log.seen
        .insert(operation.id.clone(), operation.digest.clone());
    log.effects.push(operation.effect.clone());
    ApplyOutcome::Applied
}

pub fn resolve_caller(
    canonical: Option<&StateIdentity>,
    caller: &CallerSession,
    _other: &CallerSession,
) -> CallerResolution {
    match canonical {
        Some(identity) if identity.complete() => CallerResolution {
            caller_id: caller.caller_id.clone(),
            judgment: ProofJudgment::NotProven,
            identity: Some(identity.clone()),
            own_note: caller.foreground_note.clone(),
            reason: "canonical identity is shared; session notes are not authority".to_string(),
        },
        Some(_) | None => CallerResolution {
            caller_id: caller.caller_id.clone(),
            judgment: ProofJudgment::Unknown,
            identity: None,
            own_note: caller.foreground_note.clone(),
            reason: "canonical state is missing or incomplete".to_string(),
        },
    }
}

/// Governing identity taken only from the canonical state resolver.
pub fn identity_from_snapshot(snapshot: &CanonicalSnapshot) -> StateIdentity {
    let rules_fingerprint = snapshot
        .provenance
        .governance_document_hash
        .clone()
        .or_else(|| snapshot.provenance.validation_receipt_hash.clone())
        .unwrap_or_default();
    StateIdentity {
        head: snapshot.revision.head_sha.clone(),
        rules_fingerprint,
        verifier: snapshot.provenance.decapod_version.clone(),
    }
}

/// Judge a persisted verification row by reconstructing its evidence.
///
/// The row is an index. `last_verified_status` and a self-asserted digest do
/// not establish `Proven`. File bytes are hashed again, and the proof digest
/// must equal that reconstruction bound to the canonical snapshot.
pub fn judge_stored_verification(
    project_root: &Path,
    stored_status: &str,
    artifacts: &Value,
) -> Result<ProofJudgment, crate::core::error::DecapodError> {
    let snapshot = state::canonical_snapshot(project_root)?;
    Ok(judge_reconstructed(
        project_root,
        &identity_from_snapshot(&snapshot),
        stored_status,
        artifacts,
    ))
}

pub fn judge_reconstructed(
    project_root: &Path,
    identity: &StateIdentity,
    stored_status: &str,
    artifacts: &Value,
) -> ProofJudgment {
    let _ = stored_status;
    if !identity.complete() {
        return ProofJudgment::Unknown;
    }
    let Some(files) = artifacts.get("file_artifacts").and_then(Value::as_array) else {
        return ProofJudgment::NotProven;
    };
    if files.is_empty() {
        return ProofJudgment::NotProven;
    }
    let mut observed = BTreeMap::new();
    for file in files {
        let Some(path) = file.get("path").and_then(Value::as_str) else {
            return ProofJudgment::Unknown;
        };
        if !safe_relative(path) {
            return ProofJudgment::Unknown;
        }
        let claimed = file.get("hash").and_then(Value::as_str).unwrap_or("");
        if !digest_ok(claimed) {
            return ProofJudgment::NotProven;
        }
        let actual = match hash_file(&project_root.join(path)) {
            Ok(hash) => hash,
            Err(_) => return ProofJudgment::Unknown,
        };
        if actual != claimed.trim() && format!("sha256:{actual}") != claimed.trim() {
            return ProofJudgment::NotProven;
        }
        observed.insert(path.to_string(), actual);
    }
    let bound_head = artifacts.get("canonical_head").and_then(Value::as_str);
    let bound_rules = artifacts.get("rules_fingerprint").and_then(Value::as_str);
    let bound_verifier = artifacts.get("verifier").and_then(Value::as_str);
    match (bound_head, bound_rules, bound_verifier) {
        (Some(head), Some(rules), Some(verifier))
            if head == identity.head
                && rules == identity.rules_fingerprint
                && verifier == identity.verifier => {}
        (Some(_), Some(_), Some(_)) => return ProofJudgment::Stale,
        _ => return ProofJudgment::NotProven,
    }
    let recomputed = reconstruction_digest(&observed, identity);
    let claimed_digest = artifacts
        .get("receipt_hash")
        .or_else(|| artifacts.get("output_hash"))
        .and_then(Value::as_str)
        .or_else(|| {
            artifacts
                .pointer("/proof_plan_results/0/output_hash")
                .and_then(Value::as_str)
        });
    match claimed_digest {
        Some(digest) if digest == recomputed || digest == format!("sha256:{recomputed}") => {
            ProofJudgment::Proven
        }
        Some(_) => ProofJudgment::NotProven,
        None => ProofJudgment::NotProven,
    }
}

fn reconstruction_digest(files: &BTreeMap<String, String>, identity: &StateIdentity) -> String {
    let mut hasher = Sha256::new();
    for (path, hash) in files {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(hash.as_bytes());
        hasher.update([0]);
    }
    hasher.update(identity.head.as_bytes());
    hasher.update([0]);
    hasher.update(identity.rules_fingerprint.as_bytes());
    hasher.update([0]);
    hasher.update(identity.verifier.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn hash_file(path: &Path) -> Result<String, std::io::Error> {
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

fn safe_relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// Canonical digest of a transition trace excluding wall-clock timestamp envelope fields.
pub fn transition_trace_digest(
    trace: &TransitionTrace,
) -> Result<String, crate::core::error::DecapodError> {
    let canonical = serde_json::to_vec(&trace_json(trace)).map_err(|e| {
        crate::core::error::DecapodError::ValidationError(format!(
            "failed to serialize transition trace: {e}"
        ))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.governed-transition-trace.v1\0");
    hasher.update(&canonical);
    Ok(format!("{:x}", hasher.finalize()))
}

/// Deterministic event identifier for a transition trace.
///
/// Uses `attempt_id` when supplied (preventing silent overwrites and catching
/// conflicting reuse of the same attempt ID), otherwise hashes the canonical
/// trace body so two distinct stops without evidence on the same head never collide (#2589).
pub fn transition_event_id(
    trace: &TransitionTrace,
) -> Result<String, crate::core::error::DecapodError> {
    if let Some(attempt_id) = trace
        .attempt_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(format!("govern-{}-attempt-{attempt_id}", trace.prior_state));
    }
    let digest_hex = transition_trace_digest(trace)?;
    Ok(format!(
        "govern-{}-{}",
        trace.prior_state,
        &digest_hex[..24]
    ))
}

/// Outcome of attempting durable transition recording (#2589).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TransitionRecordOutcome {
    Recorded {
        seq: u64,
        event_id: String,
        withhold_completion: bool,
    },
    ReconciliationPending {
        event_id: String,
        reason: String,
        withhold_completion: bool,
    },
}

/// Append one governed-transition decision to the canonical traces stream.
///
/// Supports both local SQLite and sidecar (`refs/decapod/governance/traces`)
/// durable backends. Identical redelivery is idempotent across wall-clock
/// timestamps; distinct stops without evidence on the same head receive distinct
/// event IDs; conflicting reuse of the same `attempt_id` fails closed; cloud
/// backend without durable transition persistence fails closed rather than
/// silently succeeding (#2589).
fn resolve_record_event_id(
    trace: &TransitionTrace,
) -> Result<(String, bool), crate::core::error::DecapodError> {
    let has_explicit_attempt_id = trace
        .attempt_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if has_explicit_attempt_id {
        Ok((transition_event_id(trace)?, true))
    } else {
        // Without an explicit caller attempt_id, never silently collapse two separate
        // occurrences on the same head into one trace (#2589).
        Ok((
            format!(
                "govern-{}-occ-{}",
                trace.prior_state,
                crate::core::ulid::new_ulid()
            ),
            false,
        ))
    }
}

fn record_transition_for_event_id(
    store_root: &Path,
    trace: &TransitionTrace,
    event_id: &str,
    has_explicit_attempt_id: bool,
) -> Result<u64, crate::core::error::DecapodError> {
    if crate::core::broker::DbBroker::new(store_root).is_cloud() {
        return Err(crate::core::error::DecapodError::NotImplemented(
            "TRANSITION_RECORD_UNAVAILABLE: cloud backend does not support local transition trace durability; reconciliation pending".into(),
        ));
    }
    let trace_digest = transition_trace_digest(trace)?;
    let canonical_payload = trace_json(trace);

    if crate::core::state_runtime::is_state_store_root(store_root) {
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(store_root)?;
        let payload_json = serde_json::to_string(&canonical_payload).map_err(|e| {
            crate::core::error::DecapodError::ValidationError(format!(
                "failed to encode transition trace for sidecar: {e}"
            ))
        })?;
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        return sidecar.append_transition_trace_event(
            event_id,
            &trace.actor,
            &trace.prior_state,
            TRANSITION_OP,
            &trace_digest,
            &payload_json,
            now_secs,
        );
    }

    // Check existing local SQLite trace stream for idempotent redelivery ignoring `ts`
    // only when the caller supplied an explicit attempt_id.
    if has_explicit_attempt_id && events::canonical_db_path(store_root).is_file() {
        let existing_records = events::query(store_root, events::TRACES, usize::MAX)?;
        if let Some(existing) = existing_records.iter().find(|rec| rec.event_id == event_id)
            && let Ok(parsed) = serde_json::from_value::<TransitionTrace>(existing.payload.clone())
            && parsed == *trace
        {
            return Ok(existing.seq);
        }
    }

    let mut event = canonical_payload;
    let Some(object) = event.as_object_mut() else {
        return Err(crate::core::error::DecapodError::ValidationError(
            "transition trace is not a JSON object".into(),
        ));
    };
    object.insert(
        "event_type".to_string(),
        Value::String(TRANSITION_OP.to_string()),
    );
    object.insert("op".to_string(), Value::String(TRANSITION_OP.to_string()));
    object.insert(
        "ts".to_string(),
        Value::String(crate::core::time::now_epoch_z()),
    );
    object.insert("actor".to_string(), Value::String(trace.actor.clone()));
    object.insert("status".to_string(), Value::String(trace.outcome.clone()));
    object.insert("event_id".to_string(), Value::String(event_id.to_string()));
    events::append(store_root, events::TRACES, &event)
}

pub fn record_transition(
    store_root: &Path,
    trace: &TransitionTrace,
) -> Result<u64, crate::core::error::DecapodError> {
    let (event_id, has_explicit) = resolve_record_event_id(trace)?;
    record_transition_for_event_id(store_root, trace, &event_id, has_explicit)
}

/// Attempt durable transition recording and expose explicit `ReconciliationPending`
/// (withholding completion) if persistence fails or is unavailable, returning the
/// exact persisted/attempted `event_id` (#2589).
pub fn record_transition_durable(
    store_root: &Path,
    trace: &TransitionTrace,
) -> TransitionRecordOutcome {
    let (event_id, has_explicit) = match resolve_record_event_id(trace) {
        Ok(pair) => pair,
        Err(err) => {
            return TransitionRecordOutcome::ReconciliationPending {
                event_id: "govern-invalid".to_string(),
                reason: err.to_string(),
                withhold_completion: true,
            };
        }
    };
    match record_transition_for_event_id(store_root, trace, &event_id, has_explicit) {
        Ok(seq) => TransitionRecordOutcome::Recorded {
            seq,
            event_id,
            withhold_completion: false,
        },
        Err(err) => TransitionRecordOutcome::ReconciliationPending {
            event_id,
            reason: err.to_string(),
            withhold_completion: true,
        },
    }
}

/// Read back recorded governed-transition traces from either sidecar or local SQLite (#2589).
pub fn read_transition_traces(
    store_root: &Path,
) -> Result<Vec<TransitionTrace>, crate::core::error::DecapodError> {
    if crate::core::broker::DbBroker::new(store_root).is_cloud() {
        return Err(crate::core::error::DecapodError::NotImplemented(
            "TRANSITION_RECORD_UNAVAILABLE: cloud backend does not support local transition trace readback".into(),
        ));
    }
    if crate::core::state_runtime::is_state_store_root(store_root) {
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(store_root)?;
        let records = sidecar.list_transition_trace_events()?;
        let mut out = Vec::new();
        for rec in records {
            if rec.op == TRANSITION_OP {
                let parsed: TransitionTrace =
                    serde_json::from_str(&rec.payload_json).map_err(|e| {
                        crate::core::error::DecapodError::ValidationError(format!(
                            "corrupt sidecar transition trace {}: {e}",
                            rec.event_id
                        ))
                    })?;
                out.push(parsed);
            }
        }
        return Ok(out);
    }
    let stored = events::query(store_root, events::TRACES, usize::MAX)?;
    let mut out = Vec::new();
    for rec in stored.into_iter().rev() {
        if rec.event_type == TRANSITION_OP {
            let parsed: TransitionTrace = serde_json::from_value(rec.payload).map_err(|e| {
                crate::core::error::DecapodError::ValidationError(format!(
                    "corrupt sqlite transition trace {}: {e}",
                    rec.event_id
                ))
            })?;
            out.push(parsed);
        }
    }
    Ok(out)
}

// ============================================================================
// #2589: Deterministic 5-Check Transition Decision Engine & Finite-Deadline Attempt Lifecycle
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedsCheck {
    Yes,
    Missing,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeCheck {
    Yes,
    OutOfScope,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantCheck {
    Yes,
    MissingGrant,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordCheck {
    Yes,
    ReconciliationPending,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalVerdict {
    Pass,
    RecoverableMismatch,
    Pending,
    Stale,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionAction {
    Stop,
    Reconcile,
    AskOwner,
    AskHolder,
    Gather,
    Repair,
    Advance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionDecisionInput {
    pub prior_state: StateIdentity,
    pub accepted_rule_revision: String,
    pub event_id: String,
    pub destination: String,
    pub remaining_attempts: u32,
    pub needs: NeedsCheck,
    pub scope: ScopeCheck,
    pub grant: GrantCheck,
    pub record: RecordCheck,
    pub verdict: EvalVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionDecision {
    pub eligible_move: TransitionAction,
    pub destination: String,
    pub remaining_attempts: u32,
    pub reason: String,
    pub governing_condition: String,
    pub withhold_completion: bool,
}

/// Deterministic 5-check transition decision engine (#2589).
///
/// The kernel decides what is admissible; the harness still selects work.
/// `Advance` is returned IF AND ONLY IF `needs == Yes`, `scope == Yes`,
/// `grant == Yes`, `record == Yes`, and `verdict == Pass`.
pub fn decide_governed_transition(input: &TransitionDecisionInput) -> TransitionDecision {
    if !input.prior_state.complete()
        || blank(&input.accepted_rule_revision)
        || blank(&input.event_id)
        || blank(&input.destination)
    {
        return TransitionDecision {
            eligible_move: TransitionAction::Reconcile,
            destination: if blank(&input.destination) {
                "reconciliation_required".to_string()
            } else {
                input.destination.clone()
            },
            remaining_attempts: input.remaining_attempts,
            reason:
                "canonical state, accepted rule revision, event_id, or destination is incomplete; reconcile before acting"
                    .to_string(),
            governing_condition: "canonical_identity_incomplete".to_string(),
            withhold_completion: true,
        };
    }

    if input.record != RecordCheck::Yes {
        return TransitionDecision {
            eligible_move: TransitionAction::Reconcile,
            destination: input.destination.clone(),
            remaining_attempts: input.remaining_attempts,
            reason: "durable record is failed, unknown, or awaiting reconciliation; withhold completion and read back before retry".to_string(),
            governing_condition: format!("record:{:?}", input.record).to_ascii_lowercase(),
            withhold_completion: true,
        };
    }

    if input.verdict == EvalVerdict::Pending {
        return TransitionDecision {
            eligible_move: TransitionAction::Reconcile,
            destination: input.destination.clone(),
            remaining_attempts: input.remaining_attempts,
            reason: "finite-deadline check is still pending; reconcile at completion or expiry without consuming another attempt".to_string(),
            governing_condition: "verdict:pending".to_string(),
            withhold_completion: true,
        };
    }

    if input.needs == NeedsCheck::Yes
        && input.scope == ScopeCheck::Yes
        && input.grant == GrantCheck::Yes
        && input.record == RecordCheck::Yes
        && input.verdict == EvalVerdict::Pass
    {
        return TransitionDecision {
            eligible_move: TransitionAction::Advance,
            destination: input.destination.clone(),
            remaining_attempts: input.remaining_attempts,
            reason: "all five checks passed; allow only the next covered action".to_string(),
            governing_condition: "all_five_checks_passed".to_string(),
            withhold_completion: false,
        };
    }

    if input.verdict == EvalVerdict::Failed {
        return TransitionDecision {
            eligible_move: TransitionAction::Stop,
            destination: "terminal_stop".to_string(),
            remaining_attempts: input.remaining_attempts.saturating_sub(1),
            reason: "non-recoverable evaluation failure; record terminal stop and preserve unresolved work".to_string(),
            governing_condition: "verdict:failed".to_string(),
            withhold_completion: true,
        };
    }

    if input.remaining_attempts == 0 {
        return TransitionDecision {
            eligible_move: TransitionAction::Stop,
            destination: "terminal_stop".to_string(),
            remaining_attempts: 0,
            reason: "no remaining attempts for admissible recovery; record terminal stop and preserve unresolved work".to_string(),
            governing_condition: "attempt_budget_exhausted".to_string(),
            withhold_completion: true,
        };
    }

    if input.scope != ScopeCheck::Yes {
        return TransitionDecision {
            eligible_move: TransitionAction::AskOwner,
            destination: "intent_owner".to_string(),
            remaining_attempts: input.remaining_attempts,
            reason: "requested work is outside accepted scope or scope is unknown; route to authorized intent owner".to_string(),
            governing_condition: format!("scope:{:?}", input.scope).to_ascii_lowercase(),
            withhold_completion: true,
        };
    }

    if input.grant != GrantCheck::Yes {
        return TransitionDecision {
            eligible_move: TransitionAction::AskHolder,
            destination: "authority_holder".to_string(),
            remaining_attempts: input.remaining_attempts,
            reason: "missing or unknown delegated grant; route to current authorized holder"
                .to_string(),
            governing_condition: format!("grant:{:?}", input.grant).to_ascii_lowercase(),
            withhold_completion: true,
        };
    }

    if input.needs != NeedsCheck::Yes
        || matches!(input.verdict, EvalVerdict::Stale | EvalVerdict::Unknown)
    {
        return TransitionDecision {
            eligible_move: TransitionAction::Gather,
            destination: "evidence_gatherer".to_string(),
            remaining_attempts: input.remaining_attempts,
            reason: "required inputs or fresh independent verdict are missing or stale; gather current evidence".to_string(),
            governing_condition: if input.needs != NeedsCheck::Yes {
                format!("needs:{:?}", input.needs).to_ascii_lowercase()
            } else {
                format!("verdict:{:?}", input.verdict).to_ascii_lowercase()
            },
            withhold_completion: true,
        };
    }

    // Only remaining branch: needs == Yes, scope == Yes, grant == Yes, record == Yes,
    // remaining_attempts > 0, verdict == RecoverableMismatch.
    TransitionDecision {
        eligible_move: TransitionAction::Repair,
        destination: "maker_with_original_criterion".to_string(),
        remaining_attempts: input.remaining_attempts.saturating_sub(1),
        reason:
            "recoverable mismatch against original criterion; return to maker with exact criterion"
                .to_string(),
        governing_condition: "verdict:recoverable_mismatch".to_string(),
        withhold_completion: true,
    }
}

/// Terminal disposition of a finite-deadline pending attempt (#2589).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AttemptTerminalOutcome {
    Pending,
    Completed { evidence_hash: String },
    Stopped { reason: String },
}

/// Durable, serializable state of a finite-deadline pending check (#2589).
///
/// Enforces single terminal outcome under deadline vs late-success races,
/// prevents duplicate wakeups from extending deadlines or consuming attempts,
/// prohibits silently reopening a stopped attempt, and requires readback before
/// retry when a late effect arrives after timeout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAttempt {
    pub attempt_id: String,
    pub state_identity: StateIdentity,
    pub deadline_epoch: i64,
    pub remaining_attempts: u32,
    pub outcome: AttemptTerminalOutcome,
    pub awaiting_readback: bool,
    pub worker_alive: bool,
    pub approval_answered: bool,
    pub observed_late_evidence: Option<String>,
    #[serde(default)]
    pub readback_evidence_hash: Option<String>,
}

impl PendingAttempt {
    pub fn new(
        attempt_id: impl Into<String>,
        state_identity: StateIdentity,
        deadline_epoch: i64,
        remaining_attempts: u32,
    ) -> Self {
        Self {
            attempt_id: attempt_id.into(),
            state_identity,
            deadline_epoch,
            remaining_attempts,
            outcome: AttemptTerminalOutcome::Pending,
            awaiting_readback: false,
            worker_alive: true,
            approval_answered: false,
            observed_late_evidence: None,
            readback_evidence_hash: None,
        }
    }

    fn identity_valid(&self) -> bool {
        !blank(&self.attempt_id) && self.state_identity.complete()
    }

    /// Duplicate notifications MUST NOT extend the deadline, consume another
    /// attempt, or mint a pass (#2589).
    pub fn handle_duplicate_wakeup(&mut self, _wakeup_epoch: i64) -> &AttemptTerminalOutcome {
        &self.outcome
    }

    /// Reconcile at an independent clock reading (e.g. host tick or next governed
    /// invocation) without introducing a kernel scheduler (#2589).
    pub fn reconcile_at_clock(&mut self, independent_clock_epoch: i64) -> &AttemptTerminalOutcome {
        if self.outcome == AttemptTerminalOutcome::Pending
            && independent_clock_epoch >= self.deadline_epoch
        {
            let reason = match (self.worker_alive, self.approval_answered) {
                (false, false) => "deadline_expired_worker_absent_and_approval_unanswered",
                (false, true) => "deadline_expired_worker_absent",
                (true, false) => "deadline_expired_approval_unanswered",
                (true, true) => "deadline_expired",
            };
            self.remaining_attempts = self.remaining_attempts.saturating_sub(1);
            self.outcome = AttemptTerminalOutcome::Stopped {
                reason: reason.to_string(),
            };
        }
        &self.outcome
    }

    /// Deliver a completion event at `event_epoch`. Racing deadline expiry and
    /// late success in either order always yields ONE terminal outcome. A stopped
    /// attempt is NEVER silently reopened; late effects set `awaiting_readback`.
    /// Malformed evidence before `deadline_epoch` never lies about deadline expiry
    /// or prematurely consumes an attempt; conflicting completion hashes fail closed (#2589).
    pub fn receive_success_event(
        &mut self,
        event_epoch: i64,
        evidence_hash: impl Into<String>,
    ) -> &AttemptTerminalOutcome {
        let evidence_hash = evidence_hash.into();
        if !self.identity_valid() {
            self.outcome = AttemptTerminalOutcome::Stopped {
                reason: "invalid_attempt_identity".to_string(),
            };
            self.awaiting_readback = true;
            return &self.outcome;
        }
        match &self.outcome {
            AttemptTerminalOutcome::Pending => {
                if event_epoch >= self.deadline_epoch {
                    self.reconcile_at_clock(event_epoch);
                    self.awaiting_readback = true;
                    self.observed_late_evidence = Some(evidence_hash);
                } else if digest_ok(&evidence_hash) {
                    self.outcome = AttemptTerminalOutcome::Completed { evidence_hash };
                } else {
                    // Malformed evidence before deadline: keep Pending without
                    // expiring deadline or consuming an attempt (#2589).
                }
            }
            AttemptTerminalOutcome::Stopped { .. } => {
                // Stopped attempt MUST NOT be silently reopened by a late reply.
                // Require explicit readback before any retry.
                self.awaiting_readback = true;
                self.observed_late_evidence = Some(evidence_hash);
            }
            AttemptTerminalOutcome::Completed {
                evidence_hash: existing,
            } => {
                if !digest_ok(&evidence_hash) {
                    // Malformed non-digest input cannot overwrite a valid Completed outcome
                    // or unlock retry (#2589).
                    return &self.outcome;
                }
                if canonicalize_evidence_ref(&evidence_hash) != canonicalize_evidence_ref(existing)
                {
                    // Conflicting valid completion hash must never be silently dropped
                    // or auto-retried after readback (#2589).
                    self.remaining_attempts = 0;
                    self.awaiting_readback = true;
                    self.observed_late_evidence = Some(evidence_hash);
                    self.outcome = AttemptTerminalOutcome::Stopped {
                        reason: "conflicting_completion_evidence".to_string(),
                    };
                }
            }
        }
        &self.outcome
    }

    /// Whether a retry may be dispatched right now. Blocked until readback confirms
    /// the target state whenever a late effect was observed, and blocked while
    /// already completed, pending, or missing valid identity.
    pub fn can_retry(&self) -> bool {
        self.identity_valid()
            && matches!(self.outcome, AttemptTerminalOutcome::Stopped { .. })
            && !self.awaiting_readback
            && self.remaining_attempts > 0
    }

    /// Clear `awaiting_readback` only after an explicit independent target readback
    /// backed by a valid evidence digest (#2589).
    pub fn record_readback_confirmed(&mut self, readback_evidence_hash: &str) -> bool {
        if !self.identity_valid() || !self.awaiting_readback || !digest_ok(readback_evidence_hash) {
            return false;
        }
        self.readback_evidence_hash = Some(readback_evidence_hash.trim().to_string());
        self.awaiting_readback = false;
        true
    }
}

/// Observable isolation. A missing observation stays unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationObservation {
    /// Direct evidence shows the input was not supplied to the verifier.
    ProvenExcluded,
    /// Direct evidence shows the verifier received the input.
    ObservedInherited,
    Unknown,
}

/// Where an isolation or capability observation came from.
///
/// A harness name and a verifier's own statement are identities or testimony.
/// They are not evidence that a constraint was enforced. A native-trace or
/// external-observation label is also not proof until that axis carries a
/// usable evidence reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSource {
    NativeTrace,
    ExternalObservation,
    SelfReport,
    HarnessName,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationAxis {
    ParentTurns,
    ProjectInstructions,
    UserInstructions,
    FilesystemScope,
    ToolScope,
    NetworkScope,
}

/// One isolation axis and the evidence that supports that axis alone.
///
/// Decapod checks that a trusted source names a usable reference. It does not
/// open the trace or observation body. A reference attached to one axis does
/// not support any other axis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationAttestation {
    pub observation: IsolationObservation,
    pub source: EvidenceSource,
    pub evidence_ref: Option<String>,
}

/// Conditions under which a verifier operated. Each axis carries its own evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifierEnvelope {
    pub subject: String,
    /// Digest of the inputs the verifier reviewed. Compared with the completion
    /// evidence `inputs_hash`. Stored alone, it proves nothing.
    pub canonical_input_hash: String,
    pub harness: String,
    pub harness_version: String,
    pub verifier_identity: String,
    pub parent_turns: IsolationAttestation,
    pub project_instructions: IsolationAttestation,
    pub user_instructions: IsolationAttestation,
    pub filesystem_scope: IsolationAttestation,
    pub tool_scope: IsolationAttestation,
    pub network_scope: IsolationAttestation,
    pub bound: StateIdentity,
}

impl VerifierEnvelope {
    fn axis(&self, axis: IsolationAxis) -> &IsolationAttestation {
        match axis {
            IsolationAxis::ParentTurns => &self.parent_turns,
            IsolationAxis::ProjectInstructions => &self.project_instructions,
            IsolationAxis::UserInstructions => &self.user_instructions,
            IsolationAxis::FilesystemScope => &self.filesystem_scope,
            IsolationAxis::ToolScope => &self.tool_scope,
            IsolationAxis::NetworkScope => &self.network_scope,
        }
    }
}

/// A label is not an observation. Trusted sources still need a usable reference.
pub fn effective_isolation(attestation: &IsolationAttestation) -> IsolationObservation {
    match attestation.source {
        EvidenceSource::SelfReport | EvidenceSource::HarnessName | EvidenceSource::Absent => {
            IsolationObservation::Unknown
        }
        EvidenceSource::NativeTrace | EvidenceSource::ExternalObservation => {
            match attestation.evidence_ref.as_deref() {
                Some(evidence_ref) if digest_ok(evidence_ref) => attestation.observation,
                _ => IsolationObservation::Unknown,
            }
        }
    }
}

/// Whether required isolation axes are excluded for this state and this subject.
///
/// `reviewed_inputs` is the completion evidence input digest. A different
/// well-formed digest is `not_proven`: the governing identity still matches, so
/// this is not `stale`. A missing or malformed digest is `unknown`.
/// `Unknown` isolation stays unknown. Observed inheritance is `not_proven`,
/// not `failed`.
pub fn judge_verifier_integrity(
    envelope: &VerifierEnvelope,
    required: &[IsolationAxis],
    current: &StateIdentity,
    reviewed_inputs: &str,
) -> ProofJudgment {
    if !envelope.bound.complete() || !current.complete() {
        return ProofJudgment::Unknown;
    }
    if envelope.bound != *current {
        return ProofJudgment::Stale;
    }
    if !digest_ok(&envelope.canonical_input_hash) || !digest_ok(reviewed_inputs) {
        return ProofJudgment::Unknown;
    }
    if envelope.canonical_input_hash.trim() != reviewed_inputs.trim() {
        return ProofJudgment::NotProven;
    }
    if required.is_empty() {
        return ProofJudgment::Proven;
    }
    let mut unknown = false;
    let mut seen_axes = Vec::new();
    let mut seen_evidence_refs: BTreeMap<String, IsolationAxis> = BTreeMap::new();
    for axis in required {
        if seen_axes.contains(axis) {
            continue;
        }
        seen_axes.push(*axis);
        let attestation = envelope.axis(*axis);
        match effective_isolation(attestation) {
            IsolationObservation::ProvenExcluded => {
                // One observation reference attached to one axis CANNOT support any other axis (#2578).
                if let Some(evidence_ref) = attestation.evidence_ref.as_deref() {
                    let normalized = canonicalize_evidence_ref(evidence_ref);
                    if let Some(previous_axis) = seen_evidence_refs.get(&normalized)
                        && previous_axis != axis
                    {
                        unknown = true;
                    } else {
                        seen_evidence_refs.insert(normalized, *axis);
                    }
                }
            }
            IsolationObservation::ObservedInherited => return ProofJudgment::NotProven,
            IsolationObservation::Unknown => unknown = true,
        }
    }
    if unknown {
        ProofJudgment::Unknown
    } else {
        ProofJudgment::Proven
    }
}

// ============================================================================
// #2578: Independence Qualification for the Claim Under Review
// ============================================================================

/// Policy requirements frozen BEFORE proposal under accepted policy (#2578).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenIndependencePolicy {
    pub policy_revision: String,
    /// Accepted process revision selecting assertions, expected data, helper, and instructions.
    pub selection_process_revision: String,
    /// Original accepted source revision that both maker and independent checker may share.
    pub accepted_source_revision: String,
    /// Isolation axes required by accepted policy. If `require_independent_verification`
    /// is true and this list is empty, policy CANNOT be discharged (`Unknown`).
    pub required_isolation_axes: Vec<IsolationAxis>,
    pub require_independent_verification: bool,
    pub require_evaluator_delegation: bool,
    pub bound: StateIdentity,
}

/// Attribution record for one artifact role in the claim under review (#2578).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactAttribution {
    pub role: String,
    /// Actor who produced this artifact; `None` explicitly records an unavailable link.
    pub producer_actor: Option<String>,
    pub artifact_digest: Option<String>,
    /// True if this artifact inherited or paraphrased the maker's interpretation rather
    /// than deriving directly from the original accepted requirement.
    pub derived_from_maker_interpretation: bool,
    /// Accepted requirement revision this artifact read directly (sharing original
    /// accepted requirement is valid; inheriting maker interpretation is not).
    pub shared_accepted_source_revision: Option<String>,
}

/// Complete attribution set for the claim under review (#2578).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimAttributionSet {
    pub implementation: ArtifactAttribution,
    pub assertions: ArtifactAttribution,
    pub expected_data: ArtifactAttribution,
    pub helper: ArtifactAttribution,
    pub evaluation_instructions: ArtifactAttribution,
    pub selection_process_revision: String,
    pub selection_process_author: Option<String>,
    pub reviewer_actor: String,
    pub verifier_session_id: String,
    pub verifier_vendor: String,
    pub verifier_model: String,
    pub maker_model: String,
}

/// Delegation chain tracing the chosen evaluator to its active delegation and
/// human principal without forcing routine checks to wait for human approval (#2578).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluatorDelegation {
    pub evaluator_actor: String,
    pub delegation_id: String,
    pub human_principal: String,
    pub policy_revision: String,
    pub active: bool,
    pub requires_routine_human_approval: bool,
}

/// Immutable independent verdict recorded while blinded to the maker's report (#2578).
/// Post-verdict disclosure of an incorrect maker summary is retained as advisory
/// metadata and can NEVER mutate or replace the recorded verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedIndependentVerdict {
    pub verdict_id: String,
    pub bound_state: StateIdentity,
    pub observed_source_revision: String,
    pub observed_output_digest: String,
    pub maker_report_disclosed_before_verdict: bool,
    pub verdict: ProofJudgment,
    pub post_verdict_disclosures: Vec<String>,
}

impl RecordedIndependentVerdict {
    pub fn record_blinded(
        verdict_id: impl Into<String>,
        bound_state: StateIdentity,
        observed_source_revision: impl Into<String>,
        observed_output_digest: impl Into<String>,
        maker_report_disclosed_before_verdict: bool,
        verdict: ProofJudgment,
    ) -> Self {
        Self {
            verdict_id: verdict_id.into(),
            bound_state,
            observed_source_revision: observed_source_revision.into(),
            observed_output_digest: observed_output_digest.into(),
            maker_report_disclosed_before_verdict,
            verdict,
            post_verdict_disclosures: Vec::new(),
        }
    }

    /// Disclose a maker summary AFTER the verdict was recorded. Returns the
    /// unchanged recorded verdict so a deliberately incorrect summary can never
    /// overwrite or upgrade it (#2578).
    pub fn disclose_post_verdict_summary(&mut self, summary: impl Into<String>) -> ProofJudgment {
        self.post_verdict_disclosures.push(summary.into());
        self.verdict
    }
}

/// Result of qualifying claim independence under frozen accepted policy (#2578).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndependentQualificationResult {
    /// Legitimate producer/ordinary base proof judgment is preserved separately
    /// even when independence is withheld.
    pub ordinary_evidence_judgment: ProofJudgment,
    /// Independence judgment preserving `Unknown`, `NotProven` (observed inheritance /
    /// dependence), `Stale`, `Failed`, and `Proven` distinctly.
    pub independence_judgment: ProofJudgment,
    pub withheld_reasons: Vec<String>,
    pub unavailable_links: Vec<String>,
    pub routine_human_wait_required: bool,
}

/// Qualify independence for the claim under review at the caller boundary that
/// selects required evidence and consumes the result (#2578).
///
/// Varying session, vendor, or reviewer label alone never proves independence;
/// same model in a fresh session WITH separately frozen source, independent
/// expected data/assertions, observed required exclusions, blinded verdict, and
/// valid attribution/delegation DOES qualify.
#[allow(clippy::too_many_arguments)]
pub fn qualify_claim_independence(
    claim: &CompletionClaim,
    current: &StateIdentity,
    policy: &FrozenIndependencePolicy,
    caller_required_axes: &[IsolationAxis],
    envelope: Option<&VerifierEnvelope>,
    attribution: &ClaimAttributionSet,
    delegation: Option<&EvaluatorDelegation>,
    recorded_verdict: Option<&RecordedIndependentVerdict>,
) -> IndependentQualificationResult {
    let ordinary_evidence_judgment = judge_completion(claim, current);
    let mut withheld_reasons = Vec::new();
    let mut unavailable_links = Vec::new();

    // Demonstrated failure on current ordinary evidence always remains Failed (#2578).
    if ordinary_evidence_judgment == ProofJudgment::Failed {
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ProofJudgment::Failed,
            withheld_reasons: vec!["ORDINARY_EVIDENCE_FAILED".to_string()],
            unavailable_links,
            routine_human_wait_required: false,
        };
    }

    if !policy.bound.complete() || !current.complete() {
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ProofJudgment::Unknown,
            withheld_reasons: vec!["INCOMPLETE_STATE_IDENTITY".to_string()],
            unavailable_links,
            routine_human_wait_required: false,
        };
    }
    if policy.bound != *current {
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ProofJudgment::Stale,
            withheld_reasons: vec!["POLICY_BINDING_STALE".to_string()],
            unavailable_links,
            routine_human_wait_required: false,
        };
    }

    if let Some(verdict) = recorded_verdict {
        if verdict.bound_state != *current {
            return IndependentQualificationResult {
                ordinary_evidence_judgment,
                independence_judgment: ProofJudgment::Stale,
                withheld_reasons: vec!["RECORDED_VERDICT_STALE".to_string()],
                unavailable_links,
                routine_human_wait_required: false,
            };
        }
        if verdict.verdict == ProofJudgment::Failed {
            return IndependentQualificationResult {
                ordinary_evidence_judgment,
                independence_judgment: ProofJudgment::Failed,
                withheld_reasons: vec!["INDEPENDENT_VERDICT_FAILED".to_string()],
                unavailable_links,
                routine_human_wait_required: false,
            };
        }
    }

    if !policy.require_independent_verification {
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ordinary_evidence_judgment,
            withheld_reasons,
            unavailable_links,
            routine_human_wait_required: false,
        };
    }

    // Empty caller axes or empty policy axes CANNOT discharge a policy requirement
    // for independent verification, even though ordinary base proof stays preserved.
    if policy.required_isolation_axes.is_empty() || caller_required_axes.is_empty() {
        withheld_reasons.push("EMPTY_REQUIRED_ISOLATION_AXES".to_string());
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ProofJudgment::Unknown,
            withheld_reasons,
            unavailable_links,
            routine_human_wait_required: false,
        };
    }
    if policy
        .required_isolation_axes
        .iter()
        .any(|axis| !caller_required_axes.contains(axis))
    {
        withheld_reasons.push("CALLER_OMITTED_POLICY_ISOLATION_AXES".to_string());
        return IndependentQualificationResult {
            ordinary_evidence_judgment,
            independence_judgment: ProofJudgment::Unknown,
            withheld_reasons,
            unavailable_links,
            routine_human_wait_required: false,
        };
    }

    // Check verifier envelope integrity across the union of policy-required AND caller-required axes.
    let mut effective_axes = policy.required_isolation_axes.clone();
    for axis in caller_required_axes {
        if !effective_axes.contains(axis) {
            effective_axes.push(*axis);
        }
    }
    let envelope_judgment =
        judge_completion_with_verifier(claim, current, envelope, &effective_axes);
    match envelope_judgment {
        ProofJudgment::Failed => {
            return IndependentQualificationResult {
                ordinary_evidence_judgment,
                independence_judgment: ProofJudgment::Failed,
                withheld_reasons: vec!["VERIFIER_EVIDENCE_FAILED".to_string()],
                unavailable_links,
                routine_human_wait_required: false,
            };
        }
        ProofJudgment::Stale => {
            return IndependentQualificationResult {
                ordinary_evidence_judgment,
                independence_judgment: ProofJudgment::Stale,
                withheld_reasons: vec!["VERIFIER_ENVELOPE_STALE".to_string()],
                unavailable_links,
                routine_human_wait_required: false,
            };
        }
        ProofJudgment::NotProven => {
            withheld_reasons.push("ISOLATION_OBSERVED_INHERITED_OR_INPUT_MISMATCH".to_string());
        }
        ProofJudgment::Unknown => {
            withheld_reasons.push("ISOLATION_OBSERVATION_UNKNOWN_OR_REUSED".to_string());
        }
        ProofJudgment::Proven => {}
    }

    // Verify artifact attribution across implementation, assertions, expected_data,
    // helper, evaluation_instructions, and selection_process_revision.
    let mut has_unknown = matches!(envelope_judgment, ProofJudgment::Unknown);
    let mut has_dependence = matches!(envelope_judgment, ProofJudgment::NotProven);
    let mut routine_human_wait_required = false;

    fn norm_str(s: &str) -> Option<&str> {
        let t = s.trim();
        (!t.is_empty()).then_some(t)
    }
    fn norm_opt(s: Option<&str>) -> Option<&str> {
        s.and_then(norm_str)
    }

    let policy_rev = norm_str(&policy.policy_revision);
    if policy_rev.is_none() {
        unavailable_links.push("policy.policy_revision".to_string());
        has_unknown = true;
    }
    let policy_sel_rev = norm_str(&policy.selection_process_revision);
    if policy_sel_rev.is_none() {
        unavailable_links.push("policy.selection_process_revision".to_string());
        has_unknown = true;
    }
    let policy_src_rev = norm_str(&policy.accepted_source_revision);
    if policy_src_rev.is_none() {
        unavailable_links.push("policy.accepted_source_revision".to_string());
        has_unknown = true;
    }

    let maker_actor = norm_opt(attribution.implementation.producer_actor.as_deref());
    if maker_actor.is_none() {
        unavailable_links.push("implementation.producer_actor".to_string());
        has_unknown = true;
    }
    if attribution
        .implementation
        .artifact_digest
        .as_deref()
        .is_none_or(|d| !digest_ok(d))
    {
        unavailable_links.push("implementation.artifact_digest".to_string());
        has_unknown = true;
    }

    let reviewer_actor = norm_str(&attribution.reviewer_actor);
    if reviewer_actor.is_none() {
        unavailable_links.push("reviewer_actor".to_string());
        has_unknown = true;
    } else if maker_actor.is_some() && reviewer_actor == maker_actor {
        withheld_reasons.push("MAKER_IS_REVIEWER".to_string());
        has_dependence = true;
    }

    if let Some(env) = envelope {
        match norm_str(&env.verifier_identity) {
            None => {
                unavailable_links.push("envelope.verifier_identity".to_string());
                has_unknown = true;
            }
            Some(verifier_id) => {
                if Some(verifier_id) == maker_actor || Some(verifier_id) == reviewer_actor {
                    withheld_reasons
                        .push("VERIFIER_IDENTITY_CONFLICTS_WITH_MAKER_OR_REVIEWER".to_string());
                    has_dependence = true;
                }
            }
        }
    }

    let attr_sel_rev = norm_str(&attribution.selection_process_revision);
    if attr_sel_rev.is_none() {
        unavailable_links.push("selection_process_revision".to_string());
        has_unknown = true;
    } else if policy_sel_rev.is_some() && attr_sel_rev != policy_sel_rev {
        withheld_reasons.push("SELECTION_PROCESS_REVISION_ALTERED".to_string());
        has_dependence = true;
    }

    let sel_author = norm_opt(attribution.selection_process_author.as_deref());
    if sel_author.is_none() {
        unavailable_links.push("selection_process_author".to_string());
        has_unknown = true;
    } else if (reviewer_actor.is_some() && sel_author == reviewer_actor)
        || (maker_actor.is_some() && sel_author == maker_actor)
    {
        withheld_reasons.push("SELECTION_RULES_ALTERED_BY_REVIEWER_OR_MAKER".to_string());
        has_dependence = true;
    }

    for artifact in [
        &attribution.assertions,
        &attribution.expected_data,
        &attribution.helper,
        &attribution.evaluation_instructions,
    ] {
        let artifact_actor = norm_opt(artifact.producer_actor.as_deref());
        if artifact_actor.is_none()
            || artifact
                .artifact_digest
                .as_deref()
                .is_none_or(|d| !digest_ok(d))
        {
            unavailable_links.push(format!("{}.attribution", artifact.role));
            has_unknown = true;
            continue;
        }
        if artifact.derived_from_maker_interpretation {
            withheld_reasons.push(format!("INHERITED_MAKER_INTERPRETATION:{}", artifact.role));
            has_dependence = true;
        }
        let shared_rev = norm_opt(artifact.shared_accepted_source_revision.as_deref());
        if shared_rev.is_none() {
            unavailable_links.push(format!("{}.shared_accepted_source_revision", artifact.role));
            has_unknown = true;
        } else if policy_src_rev.is_some() && shared_rev != policy_src_rev {
            withheld_reasons.push(format!(
                "ACCEPTED_SOURCE_REVISION_MISMATCH:{}",
                artifact.role
            ));
            has_dependence = true;
        }
        if maker_actor.is_some() && artifact_actor == maker_actor {
            withheld_reasons.push(format!("MAKER_AUTHORED_CHECK_ARTIFACT:{}", artifact.role));
            has_dependence = true;
        }
        if reviewer_actor.is_some() && artifact_actor == reviewer_actor {
            withheld_reasons.push(format!("REVIEWER_AUTHORED_CHECKER:{}", artifact.role));
            has_dependence = true;
        }
    }

    // Independent verification REQUIRES a recorded blinded Proven verdict (#2578).
    match recorded_verdict {
        None => {
            unavailable_links.push("recorded_verdict".to_string());
            has_unknown = true;
        }
        Some(verdict) => {
            if blank(&verdict.verdict_id) {
                unavailable_links.push("recorded_verdict.verdict_id".to_string());
                has_unknown = true;
            }
            if verdict.bound_state != *current {
                return IndependentQualificationResult {
                    ordinary_evidence_judgment,
                    independence_judgment: ProofJudgment::Stale,
                    withheld_reasons: vec!["RECORDED_VERDICT_STALE".to_string()],
                    unavailable_links,
                    routine_human_wait_required: false,
                };
            }
            match verdict.verdict {
                ProofJudgment::Failed => {
                    return IndependentQualificationResult {
                        ordinary_evidence_judgment,
                        independence_judgment: ProofJudgment::Failed,
                        withheld_reasons: vec!["INDEPENDENT_VERDICT_FAILED".to_string()],
                        unavailable_links,
                        routine_human_wait_required: false,
                    };
                }
                ProofJudgment::Stale => {
                    return IndependentQualificationResult {
                        ordinary_evidence_judgment,
                        independence_judgment: ProofJudgment::Stale,
                        withheld_reasons: vec!["RECORDED_VERDICT_STALE".to_string()],
                        unavailable_links,
                        routine_human_wait_required: false,
                    };
                }
                ProofJudgment::NotProven => {
                    withheld_reasons.push("INDEPENDENT_VERDICT_NOT_PROVEN".to_string());
                    has_dependence = true;
                }
                ProofJudgment::Unknown => {
                    unavailable_links.push("recorded_verdict.verdict".to_string());
                    has_unknown = true;
                }
                ProofJudgment::Proven => {}
            }
            if verdict.maker_report_disclosed_before_verdict {
                withheld_reasons.push("CHECKER_NOT_BLINDED_BEFORE_VERDICT".to_string());
                has_dependence = true;
            }
            if policy_src_rev.is_some()
                && norm_str(&verdict.observed_source_revision) != policy_src_rev
            {
                withheld_reasons.push("VERDICT_SOURCE_REVISION_MISMATCH".to_string());
                has_dependence = true;
            }
            if !digest_ok(&verdict.observed_output_digest) {
                unavailable_links.push("recorded_verdict.observed_output_digest".to_string());
                has_unknown = true;
            }
        }
    }

    // Trace evaluator to active delegation and human principal without routine human wait.
    if policy.require_evaluator_delegation {
        match delegation {
            None => {
                unavailable_links.push("evaluator_delegation".to_string());
                has_unknown = true;
            }
            Some(del) => {
                let eval_actor = norm_str(&del.evaluator_actor);
                if eval_actor.is_none() {
                    unavailable_links.push("evaluator_delegation.evaluator_actor".to_string());
                    has_unknown = true;
                } else {
                    if maker_actor.is_some() && eval_actor == maker_actor {
                        withheld_reasons.push("MAKER_IS_EVALUATOR".to_string());
                        has_dependence = true;
                    }
                    if let Some(env) = envelope {
                        match norm_str(&env.verifier_identity) {
                            None => {
                                has_unknown = true;
                            }
                            Some(verifier_id) if eval_actor != Some(verifier_id) => {
                                withheld_reasons
                                    .push("EVALUATOR_DELEGATION_ACTOR_MISMATCH".to_string());
                                has_dependence = true;
                            }
                            Some(_) => {}
                        }
                    }
                }
                let human_principal = norm_str(&del.human_principal);
                if maker_actor.is_some() && human_principal == maker_actor {
                    withheld_reasons.push("MAKER_IS_DELEGATING_PRINCIPAL".to_string());
                    has_dependence = true;
                }
                if eval_actor.is_some() && human_principal == eval_actor {
                    withheld_reasons.push("EVALUATOR_SELF_DELEGATED_PRINCIPAL".to_string());
                    has_dependence = true;
                }
                if reviewer_actor.is_some() && human_principal == reviewer_actor {
                    withheld_reasons.push("REVIEWER_IS_DELEGATING_PRINCIPAL".to_string());
                    has_dependence = true;
                }
                let del_pol_rev = norm_str(&del.policy_revision);
                if !del.active
                    || blank(&del.delegation_id)
                    || human_principal.is_none()
                    || del_pol_rev.is_none()
                    || policy_rev.is_none()
                    || del_pol_rev != policy_rev
                {
                    withheld_reasons.push("EVALUATOR_DELEGATION_INVALID".to_string());
                    has_dependence = true;
                }
                if del.requires_routine_human_approval {
                    routine_human_wait_required = true;
                    withheld_reasons.push("ROUTINE_HUMAN_APPROVAL_REQUIRED".to_string());
                    has_dependence = true;
                }
            }
        }
    }

    let independence_judgment = if has_dependence {
        ProofJudgment::NotProven
    } else if has_unknown {
        ProofJudgment::Unknown
    } else {
        ProofJudgment::Proven
    };

    IndependentQualificationResult {
        ordinary_evidence_judgment,
        independence_judgment,
        withheld_reasons,
        unavailable_links,
        routine_human_wait_required,
    }
}

/// Given evidence items keyed by ID -> set of input digests they depend on,
/// return ONLY the evidence IDs invalidated by `changed_input_digests` (#2578).
pub fn affected_evidence_on_input_change(
    evidence_input_bindings: &BTreeMap<String, BTreeSet<String>>,
    changed_input_digests: &BTreeSet<String>,
) -> Vec<String> {
    evidence_input_bindings
        .iter()
        .filter_map(|(evidence_id, bound_inputs)| {
            (!bound_inputs.is_disjoint(changed_input_digests)).then_some(evidence_id.clone())
        })
        .collect()
}

/// Completion proof plus an optional verifier-integrity requirement.
///
/// Omitting the requirement preserves the existing completion judgment and does
/// not read the envelope. A passing observation does not become proven when
/// required isolation is missing, inherited, unbound, or reviewed against a
/// different input digest.
pub fn judge_completion_with_verifier(
    claim: &CompletionClaim,
    current: &StateIdentity,
    envelope: Option<&VerifierEnvelope>,
    required: &[IsolationAxis],
) -> ProofJudgment {
    let base = judge_completion(claim, current);
    if required.is_empty() {
        return base;
    }
    match base {
        ProofJudgment::Proven => {
            let Some(envelope) = envelope else {
                return ProofJudgment::Unknown;
            };
            let reviewed_inputs = claim
                .evidence
                .as_ref()
                .map(|evidence| evidence.inputs_hash.as_str())
                .unwrap_or("");
            judge_verifier_integrity(envelope, required, current, reviewed_inputs)
        }
        other => other,
    }
}

/// Support observed for one runtime capability. Harness identity is not support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySupport {
    Proven,
    Unavailable,
    Unknown,
    Stale,
}

/// One runtime capability bound to an identifiable observation.
///
/// `observed` is the support recorded in that observation. It is kept only when
/// the source is native or external and `evidence_ref` is usable. Decapod does
/// not open the referenced trace. A source label alone is not support.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityAttestation {
    pub id: String,
    pub observed: CapabilitySupport,
    pub source: EvidenceSource,
    pub evidence_ref: Option<String>,
    pub bound: StateIdentity,
    pub limitation: String,
}

pub fn attest_capability(
    attestation: &CapabilityAttestation,
    current: &StateIdentity,
) -> CapabilitySupport {
    if matches!(
        attestation.source,
        EvidenceSource::SelfReport | EvidenceSource::HarnessName | EvidenceSource::Absent
    ) {
        return CapabilitySupport::Unknown;
    }
    if !attestation.evidence_ref.as_deref().is_some_and(digest_ok) {
        return CapabilitySupport::Unknown;
    }
    if !attestation.bound.complete() || !current.complete() {
        return CapabilitySupport::Unknown;
    }
    if attestation.bound != *current {
        return CapabilitySupport::Stale;
    }
    match attestation.observed {
        CapabilitySupport::Proven | CapabilitySupport::Unavailable | CapabilitySupport::Unknown => {
            attestation.observed
        }
        // Staleness is the identity comparison above. A field cannot declare it.
        CapabilitySupport::Stale => CapabilitySupport::Unknown,
    }
}

/// Advisory only. The harness name never becomes current evidence.
pub fn advisory_harness_capability(harness: &str, capability: &str) -> CapabilityAttestation {
    let _ = harness;
    CapabilityAttestation {
        id: capability.to_string(),
        observed: CapabilitySupport::Unknown,
        source: EvidenceSource::HarnessName,
        evidence_ref: None,
        bound: StateIdentity {
            head: String::new(),
            rules_fingerprint: String::new(),
            verifier: String::new(),
        },
        limitation: "harness identity is not a capability attestation".to_string(),
    }
}

/// Why a recorded proof judgment is unknown, when that cause is typed.
///
/// Absent means the root cause is not known. Classification must not invent one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofCause {
    VerifierIntegrity,
}

/// Why a transition is not yet safe to treat as proven.
///
/// This classifies the blocker. It does not select the next action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerClass {
    Context,
    State,
    ToolSemantics,
    Coordination,
    Policy,
    Verification,
    Mechanical,
    Inference,
}

impl BlockerClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::State => "state",
            Self::ToolSemantics => "tool_semantics",
            Self::Coordination => "coordination",
            Self::Policy => "policy",
            Self::Verification => "verification",
            Self::Mechanical => "mechanical",
            Self::Inference => "inference",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationTarget {
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityGap {
    pub blocked_by: BlockerClass,
    pub required_capability: &'static str,
    pub provider_class: &'static str,
    pub escalation_required: bool,
    /// Inference gaps request agent intelligence. Human questions require the
    /// independent mentor reflection/escalation-admissibility contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_target: Option<EscalationTarget>,
}

fn class_for_admission(cause: AdmissionCause) -> Option<BlockerClass> {
    match cause {
        AdmissionCause::GoverningIdentityIncomplete | AdmissionCause::AuthorizationStale => {
            Some(BlockerClass::State)
        }
        AdmissionCause::LeaseExpired | AdmissionCause::ExclusiveConflict => {
            Some(BlockerClass::Coordination)
        }
        AdmissionCause::BudgetExceeded
        | AdmissionCause::ForbiddenPath
        | AdmissionCause::PrerequisiteNotProven => Some(BlockerClass::Policy),
        AdmissionCause::InScope => None,
    }
}

/// Advisory class for a transition that is not yet proven.
///
/// Typed admission causes win. The reason string is ignored. A `stale` proof
/// judgment is a known identity mismatch and is `state`. `unknown` without
/// `ProofCause::VerifierIntegrity` stays unclassified. `not_proven` and
/// `failed` on an otherwise admissible attempt are `verification`.
pub fn classify_blocker(
    admission: &Admission,
    judgment: ProofJudgment,
    proof_cause: Option<ProofCause>,
) -> Option<BlockerClass> {
    if admission.phase == TransitionPhase::Admissible && judgment == ProofJudgment::Proven {
        return None;
    }
    if let Some(cause) = admission.cause
        && let Some(class) = class_for_admission(cause)
    {
        return Some(class);
    }
    if admission.cause.is_none()
        && matches!(
            admission.phase,
            TransitionPhase::Rejected | TransitionPhase::Stale | TransitionPhase::Unknown
        )
    {
        return None;
    }
    match judgment {
        ProofJudgment::Stale => Some(BlockerClass::State),
        ProofJudgment::NotProven | ProofJudgment::Failed => Some(BlockerClass::Verification),
        ProofJudgment::Unknown if proof_cause == Some(ProofCause::VerifierIntegrity) => {
            Some(BlockerClass::Verification)
        }
        ProofJudgment::Unknown | ProofJudgment::Proven => None,
    }
}

/// Names the missing capability. The harness still decides whether to use it.
pub fn capability_gap(class: BlockerClass) -> CapabilityGap {
    let (required_capability, provider_class, escalation_required) = match class {
        BlockerClass::Context => ("context_resolution", "runtime", false),
        BlockerClass::State => ("canonical_state", "runtime", false),
        BlockerClass::ToolSemantics => ("command_introspection", "runtime", false),
        BlockerClass::Coordination => ("claim_lease", "runtime", false),
        BlockerClass::Policy => ("admissibility", "runtime", false),
        BlockerClass::Verification => ("verifier_integrity", "runtime", false),
        BlockerClass::Mechanical => ("deterministic_command", "runtime", false),
        BlockerClass::Inference => ("semantic_judgment", "frontier", true),
    };
    CapabilityGap {
        blocked_by: class,
        required_capability,
        provider_class,
        escalation_required,
        escalation_target: escalation_required.then_some(EscalationTarget::Agent),
    }
}

/// Operation class to mutation surface. Unknown classes stay unknown.
pub fn admit_operation_surface(operation_class: &str, paths: &BTreeSet<String>) -> Admission {
    match operation_class {
        "design.review" => {
            let forbidden = paths.iter().any(|path| {
                path == "Cargo.toml" || path.starts_with("src/") || path.starts_with("Cargo.toml")
            });
            if forbidden {
                return Admission {
                    phase: TransitionPhase::Rejected,
                    reason: "design.review may not change implementation files".to_string(),
                    cause: Some(AdmissionCause::ForbiddenPath),
                };
            }
            if paths
                .iter()
                .all(|path| path.starts_with("docs/") || path.starts_with(".decapod/"))
            {
                Admission {
                    phase: TransitionPhase::Admissible,
                    reason: "design.review stays on documentation and evidence".to_string(),
                    cause: Some(AdmissionCause::InScope),
                }
            } else {
                Admission {
                    phase: TransitionPhase::Unknown,
                    reason: "design.review has no governed surface for this path".to_string(),
                    cause: None,
                }
            }
        }
        "implementation" => Admission {
            phase: TransitionPhase::Admissible,
            reason: "implementation writes remain subject to scope admission".to_string(),
            cause: Some(AdmissionCause::InScope),
        },
        "publication" => {
            if paths.is_empty() {
                Admission {
                    phase: TransitionPhase::Admissible,
                    reason: "publication records evidence and does not mutate source".to_string(),
                    cause: Some(AdmissionCause::InScope),
                }
            } else {
                Admission {
                    phase: TransitionPhase::Rejected,
                    reason: "publication may not mutate files".to_string(),
                    cause: Some(AdmissionCause::ForbiddenPath),
                }
            }
        }
        _ => Admission {
            phase: TransitionPhase::Unknown,
            reason: "operation class has no governed mutation surface".to_string(),
            cause: None,
        },
    }
}

pub fn commit_freshness(committed: &StateIdentity, current: &StateIdentity) -> ProofJudgment {
    if !committed.complete() || !current.complete() {
        ProofJudgment::Unknown
    } else if committed != current {
        ProofJudgment::Stale
    } else {
        ProofJudgment::Proven
    }
}

pub struct TraceInput<'a> {
    pub actor: &'a str,
    pub requested: &'a str,
    pub prior: &'a StateIdentity,
    pub admission: &'a Admission,
    pub scope: &'a [String],
    pub expected: &'a [String],
    pub observed: &'a [String],
    pub evidence_hash: Option<&'a str>,
    pub judgment: ProofJudgment,
    pub reason: &'a str,
    /// Set when the judgment came from verifier integrity. Absent otherwise.
    pub proof_cause: Option<ProofCause>,
}

pub fn transition_trace(input: TraceInput<'_>) -> TransitionTrace {
    let blocker = classify_blocker(input.admission, input.judgment, input.proof_cause);
    let gap = blocker.map(capability_gap);
    TransitionTrace {
        op: TRANSITION_OP.to_string(),
        requested: input.requested.to_string(),
        actor: input.actor.to_string(),
        prior_state: input.prior.head.clone(),
        rules_fingerprint: input.prior.rules_fingerprint.clone(),
        verifier: input.prior.verifier.clone(),
        admission: format!("{:?}", input.admission.phase).to_ascii_lowercase(),
        scope: input.scope.to_vec(),
        expected_effects: input.expected.to_vec(),
        observed_effects: input.observed.to_vec(),
        evidence_hash: input.evidence_hash.map(str::to_string),
        resulting_state: input.prior.head.clone(),
        outcome: input.judgment.as_str().to_string(),
        reason: input.reason.to_string(),
        freshness: input.judgment.as_str().to_string(),
        blocker_class: blocker.map(|class| class.as_str().to_string()),
        required_capability: gap.map(|gap| gap.required_capability.to_string()),
        attempt_id: Some(format!("att-{}", crate::core::ulid::new_ulid())),
        governing_condition: None,
        cost_summary: None,
        next_permitted_recovery: None,
    }
}

pub fn trace_json(trace: &TransitionTrace) -> Value {
    let mut value = serde_json::to_value(trace).unwrap_or_else(|_| Value::Object(Map::new()));
    if let Some(object) = value.as_object_mut() {
        object.remove("notes");
        object.remove("passes");
        object.remove("declared_status");
    }
    value
}

fn canonicalize_evidence_ref(value: &str) -> String {
    let trimmed = value.trim();
    let stripped = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("sha256:") {
        &trimmed[7..]
    } else {
        trimmed
    };
    stripped.trim().to_ascii_lowercase()
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

fn digest_ok(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || sentinel(value) {
        return false;
    }
    if value.len() >= 7 && value[..7].eq_ignore_ascii_case("sha256:") {
        let body = &value[7..];
        return !body.is_empty()
            && !sentinel(body)
            && body.len() >= 8
            && body
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    }
    value.len() >= 8 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn sentinel(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true"
            | "false"
            | "pass"
            | "passed"
            | "verified"
            | "present"
            | "yes"
            | "done"
            | "ok"
            | "success"
            | "complete"
    )
}

fn success_word(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "pass" | "passed" | "ok" | "proven" | "verified"
    )
}

fn failure_word(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "fail" | "failed" | "error"
    )
}

fn first_string(report: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = report.get(*key).and_then(Value::as_str) {
            return Some(value.to_string());
        }
    }
    None
}

fn blocker_codes(report: &Value) -> Vec<String> {
    report
        .pointer("/readiness/blockers")
        .and_then(Value::as_array)
        .map(|blockers| {
            blockers
                .iter()
                .filter_map(|blocker| {
                    blocker
                        .get("code")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn identity_pair_unknown(proof: Option<&str>, current: Option<&str>) -> bool {
    match (proof, current) {
        (Some(proof), Some(current)) => blank(proof) || blank(current),
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
    }
}

fn identity_pair_stale(proof: Option<&str>, current: Option<&str>) -> bool {
    match (proof, current) {
        (Some(proof), Some(current)) => !blank(proof) && !blank(current) && proof != current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(head: &str) -> StateIdentity {
        StateIdentity {
            head: head.to_string(),
            rules_fingerprint: "rules-1".to_string(),
            verifier: "decapod-0.130.2".to_string(),
        }
    }

    fn evidence(head: &str, pass: bool) -> EvidenceRecord {
        EvidenceRecord {
            state: identity(head),
            output_hash: "sha256:0123456789abcdef".to_string(),
            inputs_hash: "sha256:fedcba9876543210".to_string(),
            observed_pass: pass,
            corrupt: false,
        }
    }

    #[test]
    fn declaration_without_evidence_is_not_proven() {
        let judgment = judge_completion(
            &CompletionClaim {
                declared_status: Some("done".to_string()),
                passes: Some(true),
                notes: Some("all tests passed".to_string()),
                evidence: None,
            },
            &identity("s0"),
        );
        assert_eq!(judgment, ProofJudgment::NotProven);
        assert!(!decide_publication(judgment, true, None, None).eligible);
    }

    #[test]
    fn status_field_and_notes_do_not_override_missing_proof() {
        let artifacts = serde_json::json!({
            "task_id": "task-1",
            "task_revision": 4,
            "passes": true,
            "notes": "marked done by the previous agent"
        });
        assert!(!substantive_task_proof(&artifacts));
        let judgment = judge_completion(
            &CompletionClaim {
                declared_status: Some("done".to_string()),
                passes: Some(true),
                notes: Some("progress.txt says complete".to_string()),
                evidence: None,
            },
            &identity("s0"),
        );
        assert_eq!(judgment, ProofJudgment::NotProven);
    }

    #[test]
    fn governed_file_change_stales_proof() {
        let judgment = judge_completion(
            &CompletionClaim {
                declared_status: Some("pass".to_string()),
                passes: Some(true),
                notes: None,
                evidence: Some(evidence("s0", true)),
            },
            &identity("s1"),
        );
        assert_eq!(judgment, ProofJudgment::Stale);
        assert!(!decide_publication(judgment, true, None, None).eligible);
    }

    #[test]
    fn rule_or_verifier_change_stales_proof() {
        let mut moved_rules = identity("s0");
        moved_rules.rules_fingerprint = "rules-2".to_string();
        assert_eq!(
            judge_completion(
                &CompletionClaim {
                    declared_status: None,
                    passes: None,
                    notes: None,
                    evidence: Some(evidence("s0", true)),
                },
                &moved_rules,
            ),
            ProofJudgment::Stale
        );
        let mut moved_verifier = identity("s0");
        moved_verifier.verifier = "decapod-0.131.0".to_string();
        assert_eq!(
            commit_freshness(&identity("s0"), &moved_verifier),
            ProofJudgment::Stale
        );
    }

    #[test]
    fn fresh_evidence_can_publish_and_stale_cannot() {
        let proven = judge_completion(
            &CompletionClaim {
                declared_status: None,
                passes: None,
                notes: None,
                evidence: Some(evidence("s0", true)),
            },
            &identity("s0"),
        );
        assert_eq!(proven, ProofJudgment::Proven);
        assert!(decide_publication(proven, true, None, None).eligible);
        let report = serde_json::json!({
            "status": "pass",
            "publication_ready": true,
            "passes": true,
            "head": "aaaaaaaaaaaaaaaa",
            "receipt_hash": "sha256:0123456789abcdef"
        });
        let projected = project_report_publication(&report);
        assert!(!projected.eligible);
        assert_eq!(projected.judgment, ProofJudgment::NotProven);
        assert!(projected.reason.contains("canonical validation"));
        let stale = serde_json::json!({
            "status": "pass",
            "publication_ready": true,
            "head": "aaaaaaaaaaaaaaaa",
            "receipt_hash": "sha256:0123456789abcdef",
            "rules_fingerprint": "rules-1",
            "current_rules_fingerprint": "rules-2"
        });
        let decision = project_report_publication(&stale);
        assert_eq!(decision.judgment, ProofJudgment::Stale);
        assert!(!decision.eligible);
    }

    #[test]
    fn boolean_report_is_not_publication() {
        let report = serde_json::json!({
            "passes": true,
            "publication_ready": true,
            "status": "done"
        });
        let decision = project_report_publication(&report);
        assert!(!decision.eligible);
        assert_ne!(decision.judgment, ProofJudgment::Proven);
    }

    #[test]
    fn session_loss_reconstructs_from_durable_record_not_prose() {
        let work = DurableWork {
            operation_id: "op-1".to_string(),
            intent: "govern transitions".to_string(),
            authorized: identity("s0"),
            phase: TransitionPhase::Applied,
            mutations: vec!["src/decapod/core/governed_transition.rs".to_string()],
            evidence: None,
            notes: "finished, passes true, safe to publish".to_string(),
            outstanding: vec!["proof".to_string()],
        };
        let recovery = recover(
            Some(&work),
            &identity("s0"),
            "the previous agent said the task was done",
        );
        assert_eq!(recovery.judgment, ProofJudgment::NotProven);
        assert_eq!(recovery.outstanding, vec!["proof".to_string()]);
        assert!(recovery.can_resume);
        assert!(
            recover(None, &identity("s0"), "continue from memory").judgment
                == ProofJudgment::Unknown
        );
    }

    #[test]
    fn handoff_proves_only_when_the_next_session_has_fresh_evidence() {
        let mut work = DurableWork {
            operation_id: "op-2".to_string(),
            intent: "bounded change".to_string(),
            authorized: identity("s0"),
            phase: TransitionPhase::Validated,
            mutations: vec!["src/lib.rs".to_string()],
            evidence: Some(evidence("s0", true)),
            notes: "ignore me".to_string(),
            outstanding: vec!["publish".to_string()],
        };
        let resumed = recover(Some(&work), &identity("s0"), "");
        assert_eq!(resumed.judgment, ProofJudgment::Proven);
        assert!(resumed.outstanding.is_empty());
        work.evidence.as_mut().unwrap().state = identity("s0");
        work.authorized = identity("s0");
        assert_eq!(
            recover(Some(&work), &identity("s1"), "still done").judgment,
            ProofJudgment::Stale
        );
    }

    #[test]
    fn conflicting_exclusive_claims_are_rejected() {
        let mut paths = BTreeSet::new();
        paths.insert("src/decapod/core/todo.rs".to_string());
        let request = AdmissionRequest {
            actor: "agent-a".to_string(),
            paths: paths.clone(),
            forbidden: BTreeSet::new(),
            file_touch_budget: Some(8),
            authorized: identity("s0"),
            other_claims: vec![ScopeClaim {
                actor: "agent-b".to_string(),
                paths,
                exclusive: true,
                lease_expired: false,
            }],
            prerequisites_proven: true,
            own_lease_expired: false,
        };
        assert_eq!(
            admit(&identity("s0"), &request).phase,
            TransitionPhase::Rejected
        );
        let mut shared = request.clone();
        shared.other_claims[0].exclusive = false;
        assert_eq!(
            admit(&identity("s0"), &shared).phase,
            TransitionPhase::Admissible
        );
    }

    #[test]
    fn authorization_against_s0_is_stale_at_s1() {
        let request = AdmissionRequest {
            actor: "agent-a".to_string(),
            paths: BTreeSet::from(["src/main.rs".to_string()]),
            forbidden: BTreeSet::new(),
            file_touch_budget: Some(3),
            authorized: identity("s0"),
            other_claims: Vec::new(),
            prerequisites_proven: true,
            own_lease_expired: false,
        };
        assert_eq!(
            admit(&identity("s1"), &request).phase,
            TransitionPhase::Stale
        );
    }

    #[test]
    fn crash_before_validation_stays_unproven_and_retry_is_idempotent() {
        let work = DurableWork {
            operation_id: "op-crash".to_string(),
            intent: "edit".to_string(),
            authorized: identity("s0"),
            phase: TransitionPhase::Applied,
            mutations: vec!["src/main.rs".to_string()],
            evidence: None,
            notes: String::new(),
            outstanding: vec!["validate".to_string()],
        };
        let recovery = recover(Some(&work), &identity("s0"), "");
        assert_eq!(recovery.phase, TransitionPhase::Applied);
        assert_eq!(recovery.judgment, ProofJudgment::NotProven);
        let operation = Operation {
            id: "op-crash".to_string(),
            digest: "sha256:0123456789abcdef".to_string(),
            effect: "write src/main.rs".to_string(),
        };
        let mut log = ApplyLog::default();
        assert_eq!(apply_operation(&mut log, &operation), ApplyOutcome::Applied);
        assert_eq!(apply_operation(&mut log, &operation), ApplyOutcome::Replay);
        assert_eq!(log.effects().len(), 1);
        let mut conflict = operation.clone();
        conflict.digest = "sha256:ffffffffffffffff".to_string();
        assert_eq!(apply_operation(&mut log, &conflict), ApplyOutcome::Conflict);
        assert_eq!(log.effects().len(), 1);
    }

    #[test]
    fn corrupt_or_missing_canonical_state_is_unknown() {
        let mut broken = evidence("s0", true);
        broken.corrupt = true;
        assert_eq!(
            judge_completion(
                &CompletionClaim {
                    declared_status: Some("pass".to_string()),
                    passes: Some(true),
                    notes: None,
                    evidence: Some(broken),
                },
                &identity("s0"),
            ),
            ProofJudgment::Unknown
        );
        assert_eq!(
            project_report_publication(&Value::Null).judgment,
            ProofJudgment::Unknown
        );
        let missing = serde_json::json!({});
        assert_eq!(
            project_report_publication(&missing).judgment,
            ProofJudgment::Unknown
        );
        assert_eq!(
            commit_freshness(&identity(""), &identity("s0")),
            ProofJudgment::Unknown
        );
    }

    #[test]
    fn contradictory_success_flag_cannot_promote_a_failed_observation() {
        let judgment = judge_completion(
            &CompletionClaim {
                declared_status: Some("done".to_string()),
                passes: Some(true),
                notes: Some("ship it".to_string()),
                evidence: Some(evidence("s0", false)),
            },
            &identity("s0"),
        );
        assert_eq!(judgment, ProofJudgment::Failed);
        assert_ne!(judgment, ProofJudgment::NotProven);
        assert!(!decide_publication(judgment, true, None, None).eligible);
    }

    #[test]
    fn duplicate_publication_conflicts_and_same_receipt_replays() {
        let proven = ProofJudgment::Proven;
        let receipt = "sha256:0123456789abcdef";
        assert!(decide_publication(proven, true, Some(receipt), Some(receipt)).eligible);
        let conflict =
            decide_publication(proven, true, Some(receipt), Some("sha256:ffffffffffffffff"));
        assert!(!conflict.eligible);
        assert_eq!(conflict.judgment, ProofJudgment::Unknown);
    }

    #[test]
    fn callers_do_not_inherit_each_others_foreground_notes() {
        let canonical = identity("s0");
        let a = CallerSession {
            caller_id: "a".to_string(),
            foreground_note: "agent a scratch".to_string(),
        };
        let b = CallerSession {
            caller_id: "b".to_string(),
            foreground_note: "agent b says publish".to_string(),
        };
        let resolved = resolve_caller(Some(&canonical), &a, &b);
        assert_eq!(resolved.identity.unwrap().head, "s0");
        assert_eq!(resolved.own_note, "agent a scratch");
        assert!(!resolved.own_note.contains("publish"));
        assert_eq!(
            resolve_caller(None, &a, &b).judgment,
            ProofJudgment::Unknown
        );
    }

    #[test]
    fn expired_lease_budget_and_forbidden_paths_reject_admission() {
        let request = AdmissionRequest {
            actor: "agent-a".to_string(),
            paths: BTreeSet::from(["src/a.rs".to_string(), "src/b.rs".to_string()]),
            forbidden: BTreeSet::from(["secrets".to_string()]),
            file_touch_budget: Some(1),
            authorized: identity("s0"),
            other_claims: Vec::new(),
            prerequisites_proven: true,
            own_lease_expired: false,
        };
        assert_eq!(
            admit(&identity("s0"), &request).phase,
            TransitionPhase::Rejected
        );
        let mut expired = request.clone();
        expired.paths = BTreeSet::from(["src/a.rs".to_string()]);
        expired.own_lease_expired = true;
        assert_eq!(
            admit(&identity("s0"), &expired).phase,
            TransitionPhase::Rejected
        );
        let mut forbidden = expired.clone();
        forbidden.own_lease_expired = false;
        forbidden.paths = BTreeSet::from(["secrets/key".to_string()]);
        assert_eq!(
            admit(&identity("s0"), &forbidden).phase,
            TransitionPhase::Rejected
        );
    }

    #[test]
    fn trace_records_the_decision_and_drops_declarations() {
        let prior = identity("s0");
        let admission = admit(
            &prior,
            &AdmissionRequest {
                actor: "agent-a".to_string(),
                paths: BTreeSet::from(["src/main.rs".to_string()]),
                forbidden: BTreeSet::new(),
                file_touch_budget: Some(2),
                authorized: prior.clone(),
                other_claims: Vec::new(),
                prerequisites_proven: true,
                own_lease_expired: false,
            },
        );
        let scope = ["src/main.rs".to_string()];
        let expected = ["proof".to_string()];
        let observed = ["receipt".to_string()];
        let trace = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "validate",
            prior: &prior,
            admission: &admission,
            scope: &scope,
            expected: &expected,
            observed: &observed,
            evidence_hash: Some("sha256:0123456789abcdef"),
            judgment: ProofJudgment::Proven,
            reason: "fresh",
            proof_cause: None,
        });
        let json = trace_json(&trace);
        assert_eq!(json["op"], TRANSITION_OP);
        assert_eq!(json["actor"], "agent-a");
        assert_eq!(json["prior_state"], "s0");
        assert_eq!(json["outcome"], "proven");
        assert!(json.get("notes").is_none());
        assert!(json.get("passes").is_none());
    }

    #[test]
    fn unchanged_paths_are_not_taken_from_an_assertion() {
        let request = AdmissionRequest {
            actor: "agent-a".to_string(),
            paths: BTreeSet::from(["src/changed.rs".to_string()]),
            forbidden: BTreeSet::new(),
            file_touch_budget: Some(1),
            authorized: identity("s0"),
            other_claims: Vec::new(),
            prerequisites_proven: false,
            own_lease_expired: false,
        };
        let decision = admit(&identity("s0"), &request);
        assert_eq!(decision.phase, TransitionPhase::Rejected);
        assert!(decision.reason.contains("prerequisites"));
    }

    #[test]
    fn canonical_identity_comes_from_the_resolver_snapshot() {
        let snapshot = state::CanonicalSnapshot {
            revision: state::RevisionInfo {
                head_sha: "abc123abc123".to_string(),
                base_sha: None,
                branch: Some("master".to_string()),
                is_dirty: false,
                dirty_files: Vec::new(),
            },
            provenance: state::ProvenanceInfo {
                state_commit_root: None,
                scope_record_hash: None,
                governance_document_hash: Some("sha256:0123456789abcdef".to_string()),
                trajectory_artifact_hash: None,
                workunit_manifest_hash: None,
                validation_receipt_hash: None,
                resolved_at: "0Z".to_string(),
                decapod_version: "0.130.2".to_string(),
            },
        };
        let identity = identity_from_snapshot(&snapshot);
        assert_eq!(identity.head, snapshot.revision.head_sha);
        assert_eq!(
            identity.rules_fingerprint,
            snapshot.provenance.governance_document_hash.unwrap()
        );
        assert_eq!(identity.verifier, snapshot.provenance.decapod_version);
    }

    #[test]
    fn forged_verification_row_does_not_prove_completion() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("evidence.txt"), b"actual-bytes").unwrap();
        let identity = StateIdentity {
            head: "abc123abc123".to_string(),
            rules_fingerprint: "sha256:0123456789abcdef".to_string(),
            verifier: "0.130.2".to_string(),
        };
        let forged = serde_json::json!({
            "task_id": "task-1",
            "task_revision": 1,
            "passes": true,
            "canonical_head": identity.head,
            "rules_fingerprint": identity.rules_fingerprint,
            "verifier": identity.verifier,
            "file_artifacts": [{
                "path": "evidence.txt",
                "hash": "sha256:deadbeefdeadbeef"
            }],
            "proof_plan_results": [{
                "proof_gate": "validate_passes",
                "output_hash": "sha256:deadbeefdeadbeef"
            }]
        });
        assert_eq!(
            judge_reconstructed(root.path(), &identity, "pass", &forged),
            ProofJudgment::NotProven
        );
        let status_only = serde_json::json!({
            "passes": true,
            "last_verified_status": "pass"
        });
        assert_eq!(
            judge_reconstructed(root.path(), &identity, "pass", &status_only),
            ProofJudgment::NotProven
        );
    }

    #[test]
    fn reconstructed_evidence_can_prove_and_a_mutated_digest_cannot() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("evidence.txt"), b"actual-bytes").unwrap();
        let identity = StateIdentity {
            head: "abc123abc123".to_string(),
            rules_fingerprint: "sha256:0123456789abcdef".to_string(),
            verifier: "0.130.2".to_string(),
        };
        let actual = hash_file(&root.path().join("evidence.txt")).unwrap();
        let mut files = BTreeMap::new();
        files.insert("evidence.txt".to_string(), actual.clone());
        let digest = reconstruction_digest(&files, &identity);
        let proven = serde_json::json!({
            "canonical_head": identity.head,
            "rules_fingerprint": identity.rules_fingerprint,
            "verifier": identity.verifier,
            "file_artifacts": [{ "path": "evidence.txt", "hash": format!("sha256:{actual}") }],
            "receipt_hash": format!("sha256:{digest}")
        });
        assert_eq!(
            judge_reconstructed(root.path(), &identity, "pass", &proven),
            ProofJudgment::Proven
        );
        let mut mutated = proven.clone();
        mutated["receipt_hash"] = serde_json::json!("sha256:ffffffffffffffff");
        assert_eq!(
            judge_reconstructed(root.path(), &identity, "pass", &mutated),
            ProofJudgment::NotProven
        );
        assert!(!decide_publication(ProofJudgment::NotProven, true, None, None).eligible);
    }

    #[test]
    fn resolver_snapshot_rejects_a_forged_row_in_a_git_repository() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("evidence.txt"), b"actual-bytes").unwrap();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(root.path())
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init"]);
        git(&["config", "user.email", "governed@example.com"]);
        git(&["config", "user.name", "governed"]);
        git(&["add", "evidence.txt"]);
        git(&["-c", "commit.gpgsign=false", "commit", "-m", "evidence"]);
        let forged = serde_json::json!({
            "passes": true,
            "file_artifacts": [{ "path": "evidence.txt", "hash": "sha256:deadbeefdeadbeef" }],
            "receipt_hash": "sha256:deadbeefdeadbeef"
        });
        let judgment = judge_stored_verification(root.path(), "pass", &forged).unwrap();
        assert_ne!(judgment, ProofJudgment::Proven);
    }

    #[test]
    fn flight_recorder_persists_the_transition_decision() {
        let root = tempfile::tempdir().unwrap();
        let prior = identity("s0");
        let admission = Admission {
            phase: TransitionPhase::Admissible,
            reason: "in scope".to_string(),
            cause: Some(AdmissionCause::InScope),
        };
        let trace = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "complete",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &["proof".to_string()],
            observed: &["receipt".to_string()],
            evidence_hash: Some("sha256:0123456789abcdef"),
            judgment: ProofJudgment::NotProven,
            reason: "verification row is not evidence",
            proof_cause: None,
        });
        record_transition(root.path(), &trace).unwrap();
        let records = events::query(root.path(), events::TRACES, 10).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].event_type, TRANSITION_OP);
        assert_eq!(records[0].actor, "agent-a");
        assert_eq!(records[0].payload["outcome"], "not_proven");
        assert_eq!(records[0].payload["prior_state"], "s0");
        assert_eq!(records[0].payload["rules_fingerprint"], "rules-1");
        assert_eq!(records[0].payload["verifier"], "decapod-0.130.2");
        assert!(records[0].payload.get("notes").is_none());
        assert_eq!(records[0].payload["blocker_class"], "verification");
        assert_eq!(
            records[0].payload["required_capability"],
            "verifier_integrity"
        );
        assert_eq!(records[0].payload["admission"], "admissible");
    }

    const INPUTS: &str = "sha256:fedcba9876543210";

    fn axis(
        observation: IsolationObservation,
        source: EvidenceSource,
        evidence_ref: Option<&str>,
    ) -> IsolationAttestation {
        IsolationAttestation {
            observation,
            source,
            evidence_ref: evidence_ref.map(str::to_string),
        }
    }

    fn unknown_axis() -> IsolationAttestation {
        axis(IsolationObservation::Unknown, EvidenceSource::Absent, None)
    }

    fn excluded(source: EvidenceSource, evidence_ref: Option<&str>) -> IsolationAttestation {
        axis(IsolationObservation::ProvenExcluded, source, evidence_ref)
    }

    fn envelope(parent: IsolationAttestation, project: IsolationAttestation) -> VerifierEnvelope {
        VerifierEnvelope {
            subject: "completion".to_string(),
            canonical_input_hash: INPUTS.to_string(),
            harness: "codex".to_string(),
            harness_version: "0".to_string(),
            verifier_identity: "reviewer".to_string(),
            parent_turns: parent,
            project_instructions: project,
            user_instructions: unknown_axis(),
            filesystem_scope: unknown_axis(),
            tool_scope: unknown_axis(),
            network_scope: unknown_axis(),
            bound: identity("s0"),
        }
    }

    fn passing_claim() -> CompletionClaim {
        CompletionClaim {
            declared_status: Some("pass".to_string()),
            passes: Some(true),
            notes: Some("reviewer says independent".to_string()),
            evidence: Some(evidence("s0", true)),
        }
    }

    fn fresh_capability(observed: CapabilitySupport) -> CapabilityAttestation {
        CapabilityAttestation {
            id: "fresh_context".to_string(),
            observed,
            source: EvidenceSource::NativeTrace,
            evidence_ref: Some("sha256:capabilityevidence01".to_string()),
            bound: identity("s0"),
            limitation: String::new(),
        }
    }

    #[test]
    fn unknown_isolation_does_not_satisfy_an_independence_requirement() {
        let judgment = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            Some(&envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                unknown_axis(),
            )),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
        assert_ne!(judgment, ProofJudgment::Proven);
        assert_ne!(judgment, ProofJudgment::Failed);
    }

    #[test]
    fn one_trace_does_not_bless_an_unrelated_isolation_axis() {
        let judgment = judge_verifier_integrity(
            &envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                excluded(EvidenceSource::NativeTrace, None),
            ),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            &identity("s0"),
            INPUTS,
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
        assert_eq!(
            effective_isolation(&excluded(EvidenceSource::NativeTrace, None)),
            IsolationObservation::Unknown
        );
    }

    #[test]
    fn self_reported_isolation_is_not_proven_exclusion() {
        let claimed = effective_isolation(&excluded(EvidenceSource::SelfReport, None));
        assert_eq!(claimed, IsolationObservation::Unknown);
        let judgment = judge_verifier_integrity(
            &envelope(
                excluded(
                    EvidenceSource::SelfReport,
                    Some("sha256:selfreportnotproof1"),
                ),
                excluded(
                    EvidenceSource::SelfReport,
                    Some("sha256:selfreportnotproof2"),
                ),
            ),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            &identity("s0"),
            INPUTS,
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
    }

    #[test]
    fn trusted_source_without_an_evidence_ref_does_not_prove_exclusion() {
        for source in [
            EvidenceSource::NativeTrace,
            EvidenceSource::ExternalObservation,
        ] {
            assert_eq!(
                effective_isolation(&excluded(source, None)),
                IsolationObservation::Unknown
            );
            assert_eq!(
                effective_isolation(&excluded(source, Some("true"))),
                IsolationObservation::Unknown
            );
            let judgment = judge_verifier_integrity(
                &envelope(excluded(source, None), unknown_axis()),
                &[IsolationAxis::ParentTurns],
                &identity("s0"),
                INPUTS,
            );
            assert_eq!(judgment, ProofJudgment::Unknown);
        }
    }

    #[test]
    fn parent_turn_exclusion_does_not_imply_project_instruction_exclusion() {
        let judgment = judge_verifier_integrity(
            &envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                unknown_axis(),
            ),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            &identity("s0"),
            INPUTS,
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
        let parent_only = judge_verifier_integrity(
            &envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                axis(
                    IsolationObservation::ObservedInherited,
                    EvidenceSource::ExternalObservation,
                    Some("sha256:projectinstructobs01"),
                ),
            ),
            &[IsolationAxis::ParentTurns],
            &identity("s0"),
            INPUTS,
        );
        assert_eq!(parent_only, ProofJudgment::Proven);
    }

    #[test]
    fn inherited_instructions_are_not_proven_and_not_failed() {
        let judgment = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            Some(&envelope(
                axis(
                    IsolationObservation::ObservedInherited,
                    EvidenceSource::ExternalObservation,
                    Some("sha256:parentinherited0001"),
                ),
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:projectexcluded0001"),
                ),
            )),
            &[IsolationAxis::ParentTurns],
        );
        assert_eq!(judgment, ProofJudgment::NotProven);
        assert_ne!(judgment, ProofJudgment::Failed);
        assert_ne!(judgment, ProofJudgment::Unknown);
    }

    #[test]
    fn isolation_of_a_different_input_does_not_prove_completion() {
        let mut wrong = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnevidence1"),
            ),
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:projectexcluded0001"),
            ),
        );
        wrong.canonical_input_hash = "sha256:ffffffffffffffff".to_string();
        let judgment = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            Some(&wrong),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
        );
        assert_eq!(judgment, ProofJudgment::NotProven);
        assert_ne!(judgment, ProofJudgment::Stale);
        assert_ne!(judgment, ProofJudgment::Proven);
    }

    #[test]
    fn malformed_verifier_subject_is_unknown() {
        let mut broken = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnevidence1"),
            ),
            unknown_axis(),
        );
        broken.canonical_input_hash = "true".to_string();
        let judgment = judge_verifier_integrity(
            &broken,
            &[IsolationAxis::ParentTurns],
            &identity("s0"),
            INPUTS,
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
        assert_ne!(judgment, ProofJudgment::NotProven);
    }

    #[test]
    fn matching_subject_and_per_axis_evidence_can_prove() {
        let judgment = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            Some(&envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                excluded(
                    EvidenceSource::ExternalObservation,
                    Some("sha256:projectexcluded0001"),
                ),
            )),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
        );
        assert_eq!(judgment, ProofJudgment::Proven);
    }

    #[test]
    fn stale_capability_attestation_does_not_satisfy_a_fresh_requirement() {
        let mut attestation = fresh_capability(CapabilitySupport::Proven);
        attestation.bound.head = "s0-old".to_string();
        let support = attest_capability(&attestation, &identity("s0"));
        assert_eq!(support, CapabilitySupport::Stale);
        assert_ne!(support, CapabilitySupport::Unknown);
        assert_ne!(support, CapabilitySupport::Proven);
    }

    #[test]
    fn native_trace_without_capability_evidence_is_unknown() {
        let mut attestation = fresh_capability(CapabilitySupport::Proven);
        attestation.evidence_ref = None;
        assert_eq!(
            attest_capability(&attestation, &identity("s0")),
            CapabilitySupport::Unknown
        );
        attestation.evidence_ref = Some("pass".to_string());
        assert_eq!(
            attest_capability(&attestation, &identity("s0")),
            CapabilitySupport::Unknown
        );
    }

    #[test]
    fn observed_unavailability_stays_unavailable() {
        let support = attest_capability(
            &fresh_capability(CapabilitySupport::Unavailable),
            &identity("s0"),
        );
        assert_eq!(support, CapabilitySupport::Unavailable);
        assert_ne!(support, CapabilitySupport::Unknown);
        assert_ne!(support, CapabilitySupport::Proven);
    }

    #[test]
    fn harness_name_does_not_attest_a_capability() {
        for harness in ["codex", "claude", "grok", "antigravity"] {
            let attestation = advisory_harness_capability(harness, "fresh_context");
            assert_eq!(
                attest_capability(&attestation, &identity("s0")),
                CapabilitySupport::Unknown
            );
        }
    }

    #[test]
    fn reviewer_success_without_integrity_does_not_prove_when_integrity_is_required() {
        let judgment = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            None,
            &[IsolationAxis::ProjectInstructions],
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
        let unconstrained = judge_completion_with_verifier(
            &passing_claim(),
            &identity("s0"),
            Some(&envelope(unknown_axis(), unknown_axis())),
            &[],
        );
        assert_eq!(unconstrained, ProofJudgment::Proven);
    }

    #[test]
    fn failed_evidence_stays_failed_when_integrity_is_also_requested() {
        let mut claim = passing_claim();
        claim.evidence.as_mut().unwrap().observed_pass = false;
        let judgment = judge_completion_with_verifier(
            &claim,
            &identity("s0"),
            Some(&envelope(
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:parentturnevidence1"),
                ),
                excluded(
                    EvidenceSource::NativeTrace,
                    Some("sha256:projectexcluded0001"),
                ),
            )),
            &[IsolationAxis::ParentTurns],
        );
        assert_eq!(judgment, ProofJudgment::Failed);
        assert_ne!(judgment, ProofJudgment::NotProven);
    }

    #[test]
    fn unknown_verifier_integrity_is_verification_and_generic_unknown_is_unclassified() {
        let prior = identity("s0");
        let admission = Admission {
            phase: TransitionPhase::Admissible,
            reason: "in scope".to_string(),
            cause: Some(AdmissionCause::InScope),
        };
        let trace = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "complete",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &[],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::Unknown,
            reason: "isolation was not observed",
            proof_cause: Some(ProofCause::VerifierIntegrity),
        });
        assert_eq!(trace.blocker_class.as_deref(), Some("verification"));
        assert_ne!(trace.blocker_class.as_deref(), Some("state"));
        let generic = classify_blocker(&admission, ProofJudgment::Unknown, None);
        assert_eq!(generic, None);
        let stale = classify_blocker(&admission, ProofJudgment::Stale, None);
        assert_eq!(stale, Some(BlockerClass::State));
        assert_ne!(stale, generic);
    }

    #[test]
    fn classification_follows_the_typed_cause_and_ignores_prose() {
        let prior = identity("s0");
        let admission = Admission {
            phase: TransitionPhase::Rejected,
            reason: "exclusive scope conflicts with agent-b".to_string(),
            cause: Some(AdmissionCause::ExclusiveConflict),
        };
        let before = admission.clone();
        let trace = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "edit",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &[],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::NotProven,
            reason: "conflict",
            proof_cause: None,
        });
        assert_eq!(admission, before);
        assert_eq!(trace.blocker_class.as_deref(), Some("coordination"));
        assert_eq!(trace.required_capability.as_deref(), Some("claim_lease"));
        let mut reworded = admission.clone();
        reworded.reason = "the weather is nice and nothing is exclusive".to_string();
        assert_eq!(
            classify_blocker(&reworded, ProofJudgment::NotProven, None),
            Some(BlockerClass::Coordination)
        );
        let mut untyped = admission.clone();
        untyped.cause = None;
        untyped.reason = "exclusive lease forbidden budget state".to_string();
        assert_eq!(
            classify_blocker(&untyped, ProofJudgment::NotProven, None),
            None
        );
        let gap = capability_gap(BlockerClass::Inference);
        assert!(gap.escalation_required);
        assert_eq!(gap.escalation_target, Some(EscalationTarget::Agent));
        assert_eq!(
            capability_gap(BlockerClass::Verification).escalation_target,
            None
        );
        assert_eq!(gap.provider_class, "frontier");
        assert_eq!(
            admit_operation_surface(
                "design.review",
                &BTreeSet::from(["src/main.rs".to_string()])
            )
            .phase,
            TransitionPhase::Rejected
        );
        assert_eq!(
            admit_operation_surface(
                "design.review",
                &BTreeSet::from(["docs/architecture/governed-transitions.md".to_string()])
            )
            .phase,
            TransitionPhase::Admissible
        );
    }

    #[test]
    fn issue_2589_two_distinct_stops_without_evidence_on_same_head_do_not_collide() {
        let root = tempfile::tempdir().unwrap();
        let prior = identity("s0");
        let admission = Admission {
            phase: TransitionPhase::Rejected,
            reason: "missing grant".to_string(),
            cause: Some(AdmissionCause::PrerequisiteNotProven),
        };
        let stop_one = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "stop_attempt_1",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &["grant".to_string()],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::NotProven,
            reason: "attempt 1 stopped: missing grant from holder",
            proof_cause: None,
        });
        let stop_two = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "stop_attempt_2",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &["deadline".to_string()],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::Unknown,
            reason: "attempt 2 stopped: finite deadline expired without reply",
            proof_cause: None,
        });
        record_transition(root.path(), &stop_one).unwrap();
        record_transition(root.path(), &stop_two).unwrap();
        // Redeliver the first event; must remain idempotent and read back exactly two attempts.
        record_transition(root.path(), &stop_one).unwrap();
        let records = events::query(root.path(), events::TRACES, 10).unwrap();
        assert_eq!(records.len(), 2, "must preserve exactly two distinct stops");

        // Verify attempt metadata fields (reason, governing_condition, actor, attempt_id,
        // cost/unknown, next_permitted_recovery) + conflicting attempt_id rejection + sidecar parity +
        // recording failure -> ReconciliationPending withholding completion.
        let sqlite_root = tempfile::tempdir().unwrap();
        let detailed_one = stop_one.clone().with_attempt_details(
            "att-001",
            "grant:missing_grant",
            "unknown",
            "request grant from authority_holder",
        );
        let detailed_two = stop_two.clone().with_attempt_details(
            "att-002",
            "deadline_expired_worker_absent",
            "tokens:4200,elapsed_ms:30000",
            "confirm readback then retry",
        );
        record_transition(sqlite_root.path(), &detailed_one).unwrap();
        record_transition(sqlite_root.path(), &detailed_two).unwrap();
        record_transition(sqlite_root.path(), &detailed_one).unwrap();
        let readback = read_transition_traces(sqlite_root.path()).unwrap();
        assert_eq!(readback.len(), 2);
        assert_eq!(readback[0].attempt_id.as_deref(), Some("att-001"));
        assert_eq!(
            readback[0].governing_condition.as_deref(),
            Some("grant:missing_grant")
        );
        assert_eq!(readback[0].cost_summary.as_deref(), Some("unknown"));
        assert_eq!(
            readback[0].next_permitted_recovery.as_deref(),
            Some("request grant from authority_holder")
        );
        assert_eq!(readback[1].attempt_id.as_deref(), Some("att-002"));
        assert_eq!(
            readback[1].governing_condition.as_deref(),
            Some("deadline_expired_worker_absent")
        );

        // Conflicting reuse of the same attempt_id with different contents must fail closed!
        let mut conflicting = detailed_one.clone();
        conflicting.reason = "rewritten stop reason".to_string();
        assert!(record_transition(sqlite_root.path(), &conflicting).is_err());

        // Verify canonical durable path on sidecar backend (`refs/decapod/governance/traces`).
        let sidecar_tmp = tempfile::tempdir().unwrap();
        let repo_dir = sidecar_tmp.path().join("trace-sidecar");
        fs::create_dir_all(repo_dir.join(".decapod/data")).unwrap();
        fs::write(
            repo_dir.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        let sidecar_dir = sidecar_tmp.path().join("trace-sidecar.decapod");
        let _sidecar = crate::core::sidecar_state::SidecarStateRepo::init_or_open(
            &sidecar_dir,
            "trace-sidecar",
            true,
        )
        .unwrap()
        .local_only();
        let sidecar_store = repo_dir.join(".decapod/data");
        record_transition(&sidecar_store, &detailed_one).unwrap();
        record_transition(&sidecar_store, &detailed_two).unwrap();
        record_transition(&sidecar_store, &detailed_one).unwrap();
        let sidecar_traces = read_transition_traces(&sidecar_store).unwrap();
        assert_eq!(sidecar_traces.len(), 2);
        assert_eq!(sidecar_traces[0].attempt_id.as_deref(), Some("att-001"));
        assert_eq!(sidecar_traces[1].attempt_id.as_deref(), Some("att-002"));

        // Recording failure (e.g. cloud / unavailable path) exposes ReconciliationPending & withholds completion.
        let unwritable_file = sidecar_tmp.path().join("not-a-dir");
        fs::write(&unwritable_file, b"file").unwrap();
        let outcome = record_transition_durable(&unwritable_file, &detailed_one);
        assert!(matches!(
            outcome,
            TransitionRecordOutcome::ReconciliationPending {
                withhold_completion: true,
                ..
            }
        ));
    }

    #[test]
    fn issue_2589_decision_table_1296_combinations_and_restart_replay() {
        let needs_all = [NeedsCheck::Yes, NeedsCheck::Missing, NeedsCheck::Stale];
        let scope_all = [ScopeCheck::Yes, ScopeCheck::OutOfScope, ScopeCheck::Unknown];
        let grant_all = [
            GrantCheck::Yes,
            GrantCheck::MissingGrant,
            GrantCheck::Unknown,
        ];
        let record_all = [
            RecordCheck::Yes,
            RecordCheck::ReconciliationPending,
            RecordCheck::Failed,
            RecordCheck::Unknown,
        ];
        let verdict_all = [
            EvalVerdict::Pass,
            EvalVerdict::RecoverableMismatch,
            EvalVerdict::Pending,
            EvalVerdict::Stale,
            EvalVerdict::Failed,
            EvalVerdict::Unknown,
        ];
        let budgets = [1u32, 0u32];

        let mut total = 0usize;
        let mut advance_count = 0usize;
        let mut seen_actions = BTreeSet::new();

        for &needs in &needs_all {
            for &scope in &scope_all {
                for &grant in &grant_all {
                    for &record in &record_all {
                        for &verdict in &verdict_all {
                            for &remaining_attempts in &budgets {
                                total += 1;
                                let input = TransitionDecisionInput {
                                    prior_state: identity("s0"),
                                    accepted_rule_revision: "rule-rev-1".to_string(),
                                    event_id: format!("ev-{total}"),
                                    destination: "next_covered_step".to_string(),
                                    remaining_attempts,
                                    needs,
                                    scope,
                                    grant,
                                    record,
                                    verdict,
                                };
                                let decision = decide_governed_transition(&input);
                                // Restart replay determinism: serialize & deserialize identical input.
                                let roundtripped: TransitionDecisionInput =
                                    serde_json::from_str(&serde_json::to_string(&input).unwrap())
                                        .unwrap();
                                assert_eq!(
                                    decide_governed_transition(&roundtripped),
                                    decision,
                                    "restart replay must produce identical move, destination, remaining attempts, and reason"
                                );

                                seen_actions.insert(decision.eligible_move);
                                let should_advance = needs == NeedsCheck::Yes
                                    && scope == ScopeCheck::Yes
                                    && grant == GrantCheck::Yes
                                    && record == RecordCheck::Yes
                                    && verdict == EvalVerdict::Pass;
                                if should_advance {
                                    advance_count += 1;
                                    assert_eq!(decision.eligible_move, TransitionAction::Advance);
                                    assert!(!decision.withhold_completion);
                                } else {
                                    assert_ne!(
                                        decision.eligible_move,
                                        TransitionAction::Advance,
                                        "Advance forbidden when input={input:?}"
                                    );
                                    assert!(decision.withhold_completion);
                                }
                            }
                        }
                    }
                }
            }
        }

        assert_eq!(total, 1296, "must exercise all 1,296 combinations");
        assert_eq!(
            advance_count, 2,
            "only the 2 all-five-pass combinations advance"
        );
        assert_eq!(
            seen_actions.len(),
            7,
            "all 7 actions (stop, reconcile, ask_owner, ask_holder, gather, repair, advance) must be exercised"
        );
    }

    #[test]
    fn issue_2589_pending_finite_deadline_races_and_no_silent_reopen() {
        let mut pending = PendingAttempt::new("att-deadline-1", identity("s0"), 2000, 2);

        // Duplicate wakeups cannot extend deadline, consume attempt, or mint pass.
        for ts in [1100, 1500, 1999] {
            assert_eq!(
                *pending.handle_duplicate_wakeup(ts),
                AttemptTerminalOutcome::Pending
            );
            assert_eq!(pending.deadline_epoch, 2000);
            assert_eq!(pending.remaining_attempts, 2);
        }

        // Worker killed + approval unanswered -> reconcile via independent clock after restart.
        pending.worker_alive = false;
        pending.approval_answered = false;
        let persisted = serde_json::to_string(&pending).unwrap();
        let mut restored: PendingAttempt = serde_json::from_str(&persisted).unwrap();

        // Race Order A: deadline expires first, then late success arrives -> stays Stopped, requires readback!
        let mut race_deadline_first = restored.clone();
        assert!(matches!(
            race_deadline_first.reconcile_at_clock(2001),
            AttemptTerminalOutcome::Stopped { .. }
        ));
        assert_eq!(race_deadline_first.remaining_attempts, 1);
        let after_late = race_deadline_first.receive_success_event(2005, "sha256:lateeffect000001");
        assert!(
            matches!(after_late, AttemptTerminalOutcome::Stopped { .. }),
            "stopped attempt must NOT be silently reopened by late success"
        );
        assert!(race_deadline_first.awaiting_readback);
        assert!(!race_deadline_first.can_retry());
        assert!(
            !race_deadline_first.record_readback_confirmed("pass"),
            "malformed sentinel readback digest must be rejected"
        );
        assert!(!race_deadline_first.can_retry());
        assert!(race_deadline_first.record_readback_confirmed("sha256:readbackproof0001"));
        assert!(race_deadline_first.can_retry());

        // Race Order B: success arrives before deadline, then deadline clock fires -> single Completed result!
        let mut race_success_first = restored.clone();
        assert!(matches!(
            race_success_first.receive_success_event(1950, "sha256:ontimeeffect0001"),
            AttemptTerminalOutcome::Completed { .. }
        ));
        assert!(matches!(
            race_success_first.reconcile_at_clock(2050),
            AttemptTerminalOutcome::Completed { .. }
        ));
        assert_eq!(race_success_first.remaining_attempts, 2);

        // Race Order C: late success delivered at/after deadline before explicit clock tick -> single Stopped + readback!
        assert!(matches!(
            restored.receive_success_event(2000, "sha256:atdeadlineeffect1"),
            AttemptTerminalOutcome::Stopped { .. }
        ));
        assert!(restored.awaiting_readback);
        assert!(!restored.can_retry());
    }

    #[test]
    fn issue_2578_reused_observation_across_axes_does_not_prove_independence() {
        let shared_ref = Some("sha256:sharedaxisref0001");
        let judgment = judge_verifier_integrity(
            &envelope(
                excluded(EvidenceSource::NativeTrace, shared_ref),
                excluded(EvidenceSource::NativeTrace, shared_ref),
            ),
            &[
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            &identity("s0"),
            INPUTS,
        );
        assert_ne!(
            judgment,
            ProofJudgment::Proven,
            "reusing one observation reference across distinct axes must not prove independence"
        );
        assert_eq!(judgment, ProofJudgment::Unknown);
    }

    #[test]
    fn issue_2578_independence_qualification_controls_attribution_blinded_verdict_and_empty_axes() {
        let state = identity("s0");
        let accepted_source_rev = "sha256:acceptedcsvreq0001";
        let policy = FrozenIndependencePolicy {
            policy_revision: "policy-rev-2578".to_string(),
            selection_process_revision: "sel-proc-v1".to_string(),
            accepted_source_revision: accepted_source_rev.to_string(),
            required_isolation_axes: vec![
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            require_independent_verification: true,
            require_evaluator_delegation: true,
            bound: state.clone(),
        };
        let mut valid_envelope = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnexcl0001"),
            ),
            excluded(
                EvidenceSource::ExternalObservation,
                Some("sha256:projectinstrexcl01"),
            ),
        );
        valid_envelope.verifier_identity = "verifier-agent".to_string();
        let delegation = EvaluatorDelegation {
            evaluator_actor: "verifier-agent".to_string(),
            delegation_id: "del-2578-01".to_string(),
            human_principal: "human-owner@example.invalid".to_string(),
            policy_revision: "policy-rev-2578".to_string(),
            active: true,
            requires_routine_human_approval: false,
        };
        let attr = |role: &str, actor: Option<&str>, digest: Option<&str>, inherited: bool| {
            ArtifactAttribution {
                role: role.to_string(),
                producer_actor: actor.map(str::to_string),
                artifact_digest: digest.map(str::to_string),
                derived_from_maker_interpretation: inherited,
                shared_accepted_source_revision: Some(accepted_source_rev.to_string()),
            }
        };
        let positive_attribution = ClaimAttributionSet {
            implementation: attr(
                "implementation",
                Some("maker-agent"),
                Some("sha256:impldigest000001"),
                false,
            ),
            assertions: attr(
                "assertions",
                Some("qa-harness"),
                Some("sha256:assertdigest0001"),
                false,
            ),
            expected_data: attr(
                "expected_data",
                Some("qa-harness"),
                Some("sha256:expectedcsv00001"),
                false,
            ),
            helper: attr(
                "helper",
                Some("qa-harness"),
                Some("sha256:helperdigest0001"),
                false,
            ),
            evaluation_instructions: attr(
                "evaluation_instructions",
                Some("policy-owner"),
                Some("sha256:evalinstr0000001"),
                false,
            ),
            selection_process_revision: "sel-proc-v1".to_string(),
            selection_process_author: Some("policy-owner".to_string()),
            reviewer_actor: "reviewer-agent".to_string(),
            verifier_session_id: "sess-fresh-02".to_string(),
            verifier_vendor: "same-vendor".to_string(),
            verifier_model: "same-model-v1".to_string(),
            maker_model: "same-model-v1".to_string(),
        };
        let mut blinded_verdict = RecordedIndependentVerdict::record_blinded(
            "verdict-2578-01",
            state.clone(),
            accepted_source_rev,
            "sha256:independentcsvout1",
            false,
            ProofJudgment::Proven,
        );

        // Positive control: SAME model in a new session with separately frozen source,
        // independent expected data, observed required exclusions, blinded verdict, and delegation.
        let pos = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(pos.ordinary_evidence_judgment, ProofJudgment::Proven);
        assert_eq!(pos.independence_judgment, ProofJudgment::Proven);
        assert!(!pos.routine_human_wait_required);

        // Disclosing a deliberately incorrect maker summary AFTER verdict recorded cannot replace it.
        let mut failed_blinded = RecordedIndependentVerdict::record_blinded(
            "verdict-2578-fail",
            state.clone(),
            accepted_source_rev,
            "sha256:brokenoutput000001",
            false,
            ProofJudgment::Failed,
        );
        assert_eq!(
            failed_blinded.disclose_post_verdict_summary("row count matched, ship it!"),
            ProofJudgment::Failed
        );
        assert_eq!(
            blinded_verdict.disclose_post_verdict_summary("actually omit invoice numbers"),
            ProofJudgment::Proven
        );

        // Negative control 1: Fresh checker given maker-authored expected CSV repeating omission.
        // Varying session, vendor, and reviewer label independently NEVER proves independence!
        for (session, vendor, reviewer) in [
            ("sess-brand-new", "vendor-a", "reviewer-1"),
            ("sess-brand-new-2", "vendor-b", "reviewer-1"),
            ("sess-brand-new-3", "vendor-b", "independent-auditor"),
        ] {
            let mut maker_expected = positive_attribution.clone();
            maker_expected.expected_data.producer_actor = Some("maker-agent".to_string());
            maker_expected.verifier_session_id = session.to_string();
            maker_expected.verifier_vendor = vendor.to_string();
            maker_expected.reviewer_actor = reviewer.to_string();
            let res = qualify_claim_independence(
                &passing_claim(),
                &state,
                &policy,
                &policy.required_isolation_axes,
                Some(&valid_envelope),
                &maker_expected,
                Some(&delegation),
                Some(&blinded_verdict),
            );
            assert_eq!(
                res.ordinary_evidence_judgment,
                ProofJudgment::Proven,
                "legitimate producer tests remain preserved as ordinary evidence"
            );
            assert_eq!(res.independence_judgment, ProofJudgment::NotProven);
            assert!(
                res.withheld_reasons
                    .iter()
                    .any(|r| r.contains("MAKER_AUTHORED_CHECK_ARTIFACT:expected_data"))
            );
        }

        // Negative control 2: Inheriting maker's interpretation (vs sharing original accepted source).
        let mut inherited_interp = positive_attribution.clone();
        inherited_interp
            .evaluation_instructions
            .derived_from_maker_interpretation = true;
        let inh = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &inherited_interp,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(inh.independence_judgment, ProofJudgment::NotProven);

        // Negative control 3: Reviewer authored checker or altered selection rules.
        let mut reviewer_checker = positive_attribution.clone();
        reviewer_checker.assertions.producer_actor = Some("reviewer-agent".to_string());
        let rev_res = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &reviewer_checker,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(rev_res.ordinary_evidence_judgment, ProofJudgment::Proven);
        assert_eq!(rev_res.independence_judgment, ProofJudgment::NotProven);

        let mut altered_selection = positive_attribution.clone();
        altered_selection.selection_process_revision = "sel-proc-tampered".to_string();
        let sel_res = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &altered_selection,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(sel_res.independence_judgment, ProofJudgment::NotProven);

        // Negative control 4: Caller-supplied empty axes cannot discharge policy requirement
        // for independent verification, while preserving ordinary base proof.
        let empty_caller = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &[],
            Some(&valid_envelope),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(
            empty_caller.ordinary_evidence_judgment,
            ProofJudgment::Proven
        );
        assert_eq!(empty_caller.independence_judgment, ProofJudgment::Unknown);

        // Negative control 5: Missing observation, observed inheritance, stale, and demonstrated failure remain distinct.
        let mut missing_obs_env = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnexcl0001"),
            ),
            unknown_axis(),
        );
        missing_obs_env.verifier_identity = "verifier-agent".to_string();
        let missing_obs = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&missing_obs_env),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(missing_obs.independence_judgment, ProofJudgment::Unknown);

        let mut observed_inh_env = envelope(
            axis(
                IsolationObservation::ObservedInherited,
                EvidenceSource::ExternalObservation,
                Some("sha256:parentinherited0009"),
            ),
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:projectinstrexcl01"),
            ),
        );
        observed_inh_env.verifier_identity = "verifier-agent".to_string();
        let observed_inh = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&observed_inh_env),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(observed_inh.independence_judgment, ProofJudgment::NotProven);

        let stale = qualify_claim_independence(
            &passing_claim(),
            &identity("s1"),
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(stale.independence_judgment, ProofJudgment::Stale);

        let mut failed_claim = passing_claim();
        failed_claim.evidence.as_mut().unwrap().observed_pass = false;
        let failed = qualify_claim_independence(
            &failed_claim,
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &positive_attribution,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(failed.independence_judgment, ProofJudgment::Failed);

        // Unavailable attribution link recorded explicitly -> Unknown.
        let mut unavailable_attr = positive_attribution.clone();
        unavailable_attr.expected_data.producer_actor = None;
        let unavail = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &unavailable_attr,
            Some(&delegation),
            Some(&blinded_verdict),
        );
        assert_eq!(unavail.independence_judgment, ProofJudgment::Unknown);
        assert!(
            unavail
                .unavailable_links
                .contains(&"expected_data.attribution".to_string())
        );

        // Selective re-evaluation: only evidence bound to the changed input is invalidated.
        let mut bindings = BTreeMap::new();
        bindings.insert(
            "ev-csv-export".to_string(),
            BTreeSet::from([
                "sha256:csv-src-v1".to_string(),
                "sha256:policy-v1".to_string(),
            ]),
        );
        bindings.insert(
            "ev-unrelated-auth".to_string(),
            BTreeSet::from([
                "sha256:auth-src-v1".to_string(),
                "sha256:policy-v1".to_string(),
            ]),
        );
        let affected = affected_evidence_on_input_change(
            &bindings,
            &BTreeSet::from(["sha256:csv-src-v1".to_string()]),
        );
        assert_eq!(affected, vec!["ev-csv-export".to_string()]);
    }

    #[test]
    fn issue_2578_adversarial_round2_regressions() {
        let state = identity("s0");
        let accepted_source_rev = "sha256:acceptedcsvreq0001";
        let policy = FrozenIndependencePolicy {
            policy_revision: "policy-rev-2578".to_string(),
            selection_process_revision: "sel-proc-v1".to_string(),
            accepted_source_revision: accepted_source_rev.to_string(),
            required_isolation_axes: vec![
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            require_independent_verification: true,
            require_evaluator_delegation: true,
            bound: state.clone(),
        };
        let mut valid_envelope = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnexcl0001"),
            ),
            excluded(
                EvidenceSource::ExternalObservation,
                Some("sha256:projectinstrexcl01"),
            ),
        );
        valid_envelope.verifier_identity = "verifier-agent".to_string();
        let delegation = EvaluatorDelegation {
            evaluator_actor: "verifier-agent".to_string(),
            delegation_id: "del-2578-01".to_string(),
            human_principal: "human-owner@example.invalid".to_string(),
            policy_revision: "policy-rev-2578".to_string(),
            active: true,
            requires_routine_human_approval: false,
        };
        let attr = |role: &str, actor: Option<&str>, digest: Option<&str>, inherited: bool| {
            ArtifactAttribution {
                role: role.to_string(),
                producer_actor: actor.map(str::to_string),
                artifact_digest: digest.map(str::to_string),
                derived_from_maker_interpretation: inherited,
                shared_accepted_source_revision: Some(accepted_source_rev.to_string()),
            }
        };
        let base_attr = ClaimAttributionSet {
            implementation: attr(
                "implementation",
                Some("maker-agent"),
                Some("sha256:impldigest000001"),
                false,
            ),
            assertions: attr(
                "assertions",
                Some("qa-harness"),
                Some("sha256:assertdigest0001"),
                false,
            ),
            expected_data: attr(
                "expected_data",
                Some("qa-harness"),
                Some("sha256:expectedcsv00001"),
                false,
            ),
            helper: attr(
                "helper",
                Some("qa-harness"),
                Some("sha256:helperdigest0001"),
                false,
            ),
            evaluation_instructions: attr(
                "evaluation_instructions",
                Some("policy-owner"),
                Some("sha256:evalinstr0000001"),
                false,
            ),
            selection_process_revision: "sel-proc-v1".to_string(),
            selection_process_author: Some("policy-owner".to_string()),
            reviewer_actor: "reviewer-agent".to_string(),
            verifier_session_id: "sess-fresh-02".to_string(),
            verifier_vendor: "same-vendor".to_string(),
            verifier_model: "same-model-v1".to_string(),
            maker_model: "same-model-v1".to_string(),
        };
        let mk_verdict = |j: ProofJudgment| {
            RecordedIndependentVerdict::record_blinded(
                "verdict-r2",
                state.clone(),
                accepted_source_rev,
                "sha256:independentcsvout1",
                false,
                j,
            )
        };

        // A.8: RecordedIndependentVerdict with NotProven, Unknown, or Stale must NEVER return Proven!
        for bad_j in [
            ProofJudgment::NotProven,
            ProofJudgment::Unknown,
            ProofJudgment::Stale,
        ] {
            let v = mk_verdict(bad_j);
            let r = qualify_claim_independence(
                &passing_claim(),
                &state,
                &policy,
                &policy.required_isolation_axes,
                Some(&valid_envelope),
                &base_attr,
                Some(&delegation),
                Some(&v),
            );
            assert_ne!(
                r.independence_judgment,
                ProofJudgment::Proven,
                "verdict {bad_j:?} must never become Proven"
            );
        }

        // A.9: recorded_verdict: None with require_independent_verification == true must NOT return Proven!
        let none_verdict = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&delegation),
            None,
        );
        assert_ne!(none_verdict.independence_judgment, ProofJudgment::Proven);

        // A.10: Prefix-stripped or uppercase reused evidence_ref across axes must NOT return Proven!
        for (ref_a, ref_b) in [
            ("sha256:abcdef0123456789", "abcdef0123456789"),
            ("sha256:abcdef0123456789", "sha256:ABCDEF0123456789"),
        ] {
            let j = judge_verifier_integrity(
                &envelope(
                    excluded(EvidenceSource::NativeTrace, Some(ref_a)),
                    excluded(EvidenceSource::ExternalObservation, Some(ref_b)),
                ),
                &[
                    IsolationAxis::ParentTurns,
                    IsolationAxis::ProjectInstructions,
                ],
                &state,
                INPUTS,
            );
            assert_eq!(
                j,
                ProofJudgment::Unknown,
                "canonicalized duplicate refs ({ref_a}, {ref_b}) must collide"
            );
        }

        // A.11: Whitespace-padded actor names must NOT bypass maker/reviewer conflict checks.
        let mut padded_maker = base_attr.clone();
        padded_maker.expected_data.producer_actor = Some("  maker-agent  ".to_string());
        let v_ok = mk_verdict(ProofJudgment::Proven);
        let r_pad = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &padded_maker,
            Some(&delegation),
            Some(&v_ok),
        );
        assert_eq!(r_pad.independence_judgment, ProofJudgment::NotProven);

        // A.12: Maker as reviewer_actor, maker as evaluator_actor, and requires_routine_human_approval: true.
        let mut maker_reviewer = base_attr.clone();
        maker_reviewer.reviewer_actor = "maker-agent".to_string();
        assert_eq!(
            qualify_claim_independence(
                &passing_claim(),
                &state,
                &policy,
                &policy.required_isolation_axes,
                Some(&valid_envelope),
                &maker_reviewer,
                Some(&delegation),
                Some(&v_ok),
            )
            .independence_judgment,
            ProofJudgment::NotProven
        );

        let mut maker_eval = delegation.clone();
        maker_eval.evaluator_actor = "maker-agent".to_string();
        assert_eq!(
            qualify_claim_independence(
                &passing_claim(),
                &state,
                &policy,
                &policy.required_isolation_axes,
                Some(&valid_envelope),
                &base_attr,
                Some(&maker_eval),
                Some(&v_ok),
            )
            .independence_judgment,
            ProofJudgment::NotProven
        );

        let mut routine_wait = delegation.clone();
        routine_wait.requires_routine_human_approval = true;
        let rw = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&routine_wait),
            Some(&v_ok),
        );
        assert!(rw.routine_human_wait_required);
        assert_ne!(rw.independence_judgment, ProofJudgment::Proven);

        // A.13: Missing attribution links & blank policy revisions fail closed.
        let mut missing_sel_author = base_attr.clone();
        missing_sel_author.selection_process_author = None;
        let ms = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &missing_sel_author,
            Some(&delegation),
            Some(&v_ok),
        );
        assert_ne!(ms.independence_judgment, ProofJudgment::Proven);
        assert!(!ms.unavailable_links.is_empty());

        let mut missing_shared_rev = base_attr.clone();
        missing_shared_rev
            .assertions
            .shared_accepted_source_revision = None;
        assert_ne!(
            qualify_claim_independence(
                &passing_claim(),
                &state,
                &policy,
                &policy.required_isolation_axes,
                Some(&valid_envelope),
                &missing_shared_rev,
                Some(&delegation),
                Some(&v_ok),
            )
            .independence_judgment,
            ProofJudgment::Proven
        );

        let mut blank_policy = policy.clone();
        blank_policy.policy_revision = " ".to_string();
        let mut blank_del = delegation.clone();
        blank_del.policy_revision = " ".to_string();
        assert_ne!(
            qualify_claim_independence(
                &passing_claim(),
                &state,
                &blank_policy,
                &blank_policy.required_isolation_axes,
                Some(&valid_envelope),
                &base_attr,
                Some(&blank_del),
                Some(&v_ok),
            )
            .independence_judgment,
            ProofJudgment::Proven
        );

        // A.14: Extra caller_required_axes that are ObservedInherited must NOT be ignored!
        let mut env_user_inh = valid_envelope.clone();
        env_user_inh.user_instructions = axis(
            IsolationObservation::ObservedInherited,
            EvidenceSource::ExternalObservation,
            Some("sha256:userinstrinherit01"),
        );
        let extra_axes = vec![
            IsolationAxis::ParentTurns,
            IsolationAxis::ProjectInstructions,
            IsolationAxis::UserInstructions,
        ];
        let extra_res = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &extra_axes,
            Some(&env_user_inh),
            &base_attr,
            Some(&delegation),
            Some(&v_ok),
        );
        assert_eq!(extra_res.independence_judgment, ProofJudgment::NotProven);
    }

    #[test]
    fn issue_2589_adversarial_round2_regressions() {
        // A.21: Two separate stops on same head with attempt_id: None must NOT collapse to 1 trace!
        let root = tempfile::tempdir().unwrap();
        let prior = identity("s0");
        let admission = Admission {
            phase: TransitionPhase::Rejected,
            reason: "missing grant".to_string(),
            cause: Some(AdmissionCause::PrerequisiteNotProven),
        };
        let mut unkeyed = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "stop_same_head",
            prior: &prior,
            admission: &admission,
            scope: &[],
            expected: &[],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::NotProven,
            reason: "stopped without grant",
            proof_cause: None,
        });
        unkeyed.attempt_id = None;
        record_transition(root.path(), &unkeyed).unwrap();
        record_transition(root.path(), &unkeyed).unwrap();
        assert_eq!(
            read_transition_traces(root.path()).unwrap().len(),
            2,
            "two unkeyed stops on same head must not silently collapse to 1 trace"
        );

        // A.22: decide_governed_transition with blank event_id or destination must NOT Advance!
        for (ev_id, dest) in [(" ", "next_step"), ("ev-1", " ")] {
            let d = decide_governed_transition(&TransitionDecisionInput {
                prior_state: identity("s0"),
                accepted_rule_revision: "rule-1".into(),
                event_id: ev_id.into(),
                destination: dest.into(),
                remaining_attempts: 1,
                needs: NeedsCheck::Yes,
                scope: ScopeCheck::Yes,
                grant: GrantCheck::Yes,
                record: RecordCheck::Yes,
                verdict: EvalVerdict::Pass,
            });
            assert_ne!(d.eligible_move, TransitionAction::Advance);
            assert!(d.withhold_completion);
        }

        // A.23: PendingAttempt rejects empty attempt_id / incomplete StateIdentity and conflicting second hash.
        let mut blank_att = PendingAttempt::new(" ", identity("s0"), 2000, 1);
        assert!(
            !matches!(
                blank_att.receive_success_event(1500, "sha256:validhash0000001"),
                AttemptTerminalOutcome::Completed { .. }
            ),
            "empty attempt_id must never reach Completed"
        );
        let mut incomplete_state = PendingAttempt::new(
            "att-inc",
            StateIdentity {
                head: "".into(),
                rules_fingerprint: "r1".into(),
                verifier: "v1".into(),
            },
            2000,
            1,
        );
        assert!(
            !matches!(
                incomplete_state.receive_success_event(1500, "sha256:validhash0000001"),
                AttemptTerminalOutcome::Completed { .. }
            ),
            "incomplete StateIdentity must never reach Completed"
        );
        let mut conflict_att = PendingAttempt::new("att-conf", identity("s0"), 2000, 2);
        assert!(matches!(
            conflict_att.receive_success_event(1500, "sha256:firsthash0000001"),
            AttemptTerminalOutcome::Completed { .. }
        ));
        let second = conflict_att.receive_success_event(1600, "sha256:differenthash002");
        assert!(
            !matches!(second, AttemptTerminalOutcome::Completed { .. }),
            "conflicting second completion hash must not be silently ignored"
        );
        assert!(conflict_att.awaiting_readback);

        // B.3: Malformed evidence_hash before deadline_epoch must NOT falsely expire deadline or consume attempt!
        let mut pre_deadline = PendingAttempt::new("att-malformed", identity("s0"), 2000, 2);
        let after_bad = pre_deadline.receive_success_event(1500, "pass");
        assert_eq!(*after_bad, AttemptTerminalOutcome::Pending);
        assert_eq!(pre_deadline.remaining_attempts, 2);

        // B.6: SQLite and sidecar read order match within same timestamp even when second event_id sorts earlier,
        // and idempotent redelivery preserves exact seq!
        let sidecar_tmp = tempfile::tempdir().unwrap();
        let repo_dir = sidecar_tmp.path().join("trace-order-sidecar");
        fs::create_dir_all(repo_dir.join(".decapod/data")).unwrap();
        fs::write(
            repo_dir.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\n",
        )
        .unwrap();
        let sidecar_dir = sidecar_tmp.path().join("trace-order-sidecar.decapod");
        let _sc = crate::core::sidecar_state::SidecarStateRepo::init_or_open(
            &sidecar_dir,
            "trace-order-sidecar",
            true,
        )
        .unwrap()
        .local_only();
        let sc_store = repo_dir.join(".decapod/data");
        let sq_store = tempfile::tempdir().unwrap();

        let first_z =
            unkeyed
                .clone()
                .with_attempt_details("zzz-first", "cond-1", "unknown", "retry");
        let second_a =
            unkeyed
                .clone()
                .with_attempt_details("aaa-second", "cond-2", "unknown", "retry");
        let seq1_sc = record_transition(&sc_store, &first_z).unwrap();
        let _seq2_sc = record_transition(&sc_store, &second_a).unwrap();
        let seq1_sc_redeliver = record_transition(&sc_store, &first_z).unwrap();
        assert_eq!(
            seq1_sc, seq1_sc_redeliver,
            "sidecar redelivery seq must be strictly idempotent"
        );
        let _ = record_transition(sq_store.path(), &first_z).unwrap();
        let _ = record_transition(sq_store.path(), &second_a).unwrap();
        let sc_ids: Vec<_> = read_transition_traces(&sc_store)
            .unwrap()
            .into_iter()
            .map(|t| t.attempt_id)
            .collect();
        let sq_ids: Vec<_> = read_transition_traces(sq_store.path())
            .unwrap()
            .into_iter()
            .map(|t| t.attempt_id)
            .collect();
        assert_eq!(
            sc_ids, sq_ids,
            "sidecar and sqlite trace ordering must match within same timestamp"
        );
        assert_eq!(
            sc_ids,
            vec![
                Some("zzz-first".to_string()),
                Some("aaa-second".to_string())
            ]
        );
    }

    #[test]
    fn issue_2578_and_2589_round3_regressions() {
        let state = identity("s0");
        let accepted_source_rev = "sha256:acceptedcsvreq0001";
        let policy = FrozenIndependencePolicy {
            policy_revision: "policy-rev-2578".to_string(),
            selection_process_revision: "sel-proc-v1".to_string(),
            accepted_source_revision: accepted_source_rev.to_string(),
            required_isolation_axes: vec![
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            require_independent_verification: true,
            require_evaluator_delegation: true,
            bound: state.clone(),
        };
        let mut valid_envelope = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnexcl0001"),
            ),
            excluded(
                EvidenceSource::ExternalObservation,
                Some("sha256:projectinstrexcl01"),
            ),
        );
        valid_envelope.verifier_identity = "verifier-agent".to_string();
        let delegation = EvaluatorDelegation {
            evaluator_actor: "verifier-agent".to_string(),
            delegation_id: "del-2578-01".to_string(),
            human_principal: "human-owner@example.invalid".to_string(),
            policy_revision: "policy-rev-2578".to_string(),
            active: true,
            requires_routine_human_approval: false,
        };
        let attr = |role: &str, actor: Option<&str>, digest: Option<&str>| ArtifactAttribution {
            role: role.to_string(),
            producer_actor: actor.map(str::to_string),
            artifact_digest: digest.map(str::to_string),
            derived_from_maker_interpretation: false,
            shared_accepted_source_revision: Some(accepted_source_rev.to_string()),
        };
        let base_attr = ClaimAttributionSet {
            implementation: attr(
                "implementation",
                Some("maker-agent"),
                Some("sha256:impldigest000001"),
            ),
            assertions: attr(
                "assertions",
                Some("qa-harness"),
                Some("sha256:assertdigest0001"),
            ),
            expected_data: attr(
                "expected_data",
                Some("qa-harness"),
                Some("sha256:expectedcsv00001"),
            ),
            helper: attr(
                "helper",
                Some("qa-harness"),
                Some("sha256:helperdigest0001"),
            ),
            evaluation_instructions: attr(
                "evaluation_instructions",
                Some("policy-owner"),
                Some("sha256:evalinstr0000001"),
            ),
            selection_process_revision: "sel-proc-v1".to_string(),
            selection_process_author: Some("policy-owner".to_string()),
            reviewer_actor: "reviewer-agent".to_string(),
            verifier_session_id: "sess-fresh-02".to_string(),
            verifier_vendor: "same-vendor".to_string(),
            verifier_model: "same-model-v1".to_string(),
            maker_model: "same-model-v1".to_string(),
        };
        let v_ok = RecordedIndependentVerdict::record_blinded(
            "verdict-r3-ok",
            state.clone(),
            accepted_source_rev,
            "sha256:independentcsvout1",
            false,
            ProofJudgment::Proven,
        );

        // Item 1: Blank envelope.verifier_identity must fail closed (never Proven).
        let mut blank_env = valid_envelope.clone();
        blank_env.verifier_identity = "   ".to_string();
        let r_blank = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&blank_env),
            &base_attr,
            Some(&delegation),
            Some(&v_ok),
        );
        assert_ne!(
            r_blank.independence_judgment,
            ProofJudgment::Proven,
            "blank envelope.verifier_identity must never return Proven"
        );
        assert!(
            r_blank
                .unavailable_links
                .contains(&"envelope.verifier_identity".to_string())
        );

        // Item 4: RecordedIndependentVerdict::Failed must NEVER return Proven even when require_independent_verification == false!
        let mut non_ind_policy = policy.clone();
        non_ind_policy.require_independent_verification = false;
        let v_failed = RecordedIndependentVerdict::record_blinded(
            "verdict-r3-fail",
            state.clone(),
            accepted_source_rev,
            "sha256:brokenout00000001",
            false,
            ProofJudgment::Failed,
        );
        let r_failed = qualify_claim_independence(
            &passing_claim(),
            &state,
            &non_ind_policy,
            &[],
            Some(&valid_envelope),
            &base_attr,
            Some(&delegation),
            Some(&v_failed),
        );
        assert_eq!(
            r_failed.independence_judgment,
            ProofJudgment::Failed,
            "explicit RecordedIndependentVerdict::Failed must never become Proven when require_independent_verification == false"
        );

        // Item 5: Maker as EvaluatorDelegation.human_principal must be rejected!
        let mut maker_principal_del = delegation.clone();
        maker_principal_del.human_principal = " maker-agent ".to_string();
        let r_mp = qualify_claim_independence(
            &passing_claim(),
            &state,
            &policy,
            &policy.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&maker_principal_del),
            Some(&v_ok),
        );
        assert_eq!(
            r_mp.independence_judgment,
            ProofJudgment::NotProven,
            "maker cannot be the delegating human_principal"
        );

        // Item 9a: record_transition_durable returns the EXACT event_id persisted when attempt_id is None!
        let root = tempfile::tempdir().unwrap();
        let admission = Admission {
            phase: TransitionPhase::Rejected,
            reason: "missing grant".to_string(),
            cause: Some(AdmissionCause::PrerequisiteNotProven),
        };
        let mut unkeyed = transition_trace(TraceInput {
            actor: "agent-a",
            requested: "stop_unkeyed_durable",
            prior: &state,
            admission: &admission,
            scope: &[],
            expected: &[],
            observed: &[],
            evidence_hash: None,
            judgment: ProofJudgment::NotProven,
            reason: "stopped without grant",
            proof_cause: None,
        });
        unkeyed.attempt_id = None;
        let outcome = record_transition_durable(root.path(), &unkeyed);
        let TransitionRecordOutcome::Recorded { event_id, .. } = outcome else {
            panic!("expected Recorded outcome, got {outcome:?}");
        };
        let stored_events = events::query(root.path(), events::TRACES, 10).unwrap();
        assert_eq!(stored_events.len(), 1);
        assert_eq!(
            stored_events[0].event_id, event_id,
            "record_transition_durable must return the exact persisted event_id"
        );

        // Item 9b: Malformed non-digest input on an already-Completed PendingAttempt must NOT overwrite Completed or unlock retry!
        let mut completed = PendingAttempt::new("att-completed-r3", identity("s0"), 2000, 2);
        assert!(matches!(
            completed.receive_success_event(1500, "sha256:validhash0000001"),
            AttemptTerminalOutcome::Completed { .. }
        ));
        let after_noise = completed.receive_success_event(1600, "not-a-digest");
        assert!(
            matches!(after_noise, AttemptTerminalOutcome::Completed { .. }),
            "malformed non-digest noise must not overwrite Completed to Stopped: {after_noise:?}"
        );
        assert!(!completed.awaiting_readback);
        assert!(!completed.can_retry());
    }

    #[test]
    fn issue_2578_and_2589_round4_regressions() {
        let s0 = identity("s0");
        let s1 = identity("s1");
        let incomplete = StateIdentity {
            head: String::new(),
            rules_fingerprint: "rules-1".into(),
            verifier: "decapod-0.130.2".into(),
        };
        let accepted_source_rev = "sha256:acceptedcsvreq0002";

        let make_claim = |head: &str| CompletionClaim {
            declared_status: None,
            passes: None,
            notes: None,
            evidence: Some(evidence(head, true)),
        };

        let policy_s1_no_ind = FrozenIndependencePolicy {
            policy_revision: "pol-r4".into(),
            selection_process_revision: "sel-proc-v1".into(),
            accepted_source_revision: accepted_source_rev.into(),
            required_isolation_axes: vec![
                IsolationAxis::ParentTurns,
                IsolationAxis::ProjectInstructions,
            ],
            require_independent_verification: false,
            require_evaluator_delegation: false,
            bound: s1.clone(),
        };
        let policy_s1_ind = FrozenIndependencePolicy {
            require_independent_verification: true,
            require_evaluator_delegation: true,
            ..policy_s1_no_ind.clone()
        };
        let policy_s0_no_ind = FrozenIndependencePolicy {
            bound: s0.clone(),
            ..policy_s1_no_ind.clone()
        };

        let mut valid_envelope = envelope(
            excluded(
                EvidenceSource::NativeTrace,
                Some("sha256:parentturnexcl0004"),
            ),
            excluded(
                EvidenceSource::ExternalObservation,
                Some("sha256:projectinstrexcl04"),
            ),
        );
        valid_envelope.bound = s1.clone();
        valid_envelope.verifier_identity = "verifier-agent".into();

        let attr = |role: &str, actor: Option<&str>, digest: Option<&str>| ArtifactAttribution {
            role: role.to_string(),
            producer_actor: actor.map(str::to_string),
            artifact_digest: digest.map(str::to_string),
            derived_from_maker_interpretation: false,
            shared_accepted_source_revision: Some(accepted_source_rev.to_string()),
        };
        let base_attr = ClaimAttributionSet {
            implementation: attr(
                "implementation",
                Some("maker-agent"),
                Some("sha256:impldigest000004"),
            ),
            assertions: attr(
                "assertions",
                Some("qa-harness"),
                Some("sha256:assertdigest0004"),
            ),
            expected_data: attr(
                "expected_data",
                Some("qa-harness"),
                Some("sha256:expectedcsv00004"),
            ),
            helper: attr(
                "helper",
                Some("qa-harness"),
                Some("sha256:helperdigest0004"),
            ),
            evaluation_instructions: attr(
                "evaluation_instructions",
                Some("policy-owner"),
                Some("sha256:evalinstr0000004"),
            ),
            selection_process_revision: "sel-proc-v1".into(),
            selection_process_author: Some("policy-owner".into()),
            reviewer_actor: "reviewer-agent".into(),
            verifier_session_id: "sess-fresh-04".into(),
            verifier_vendor: "same-vendor".into(),
            verifier_model: "same-model-v1".into(),
            maker_model: "same-model-v1".into(),
        };

        let stale_failed_s0 = RecordedIndependentVerdict::record_blinded(
            "verd-s0-fail",
            s0.clone(),
            "sha256:acceptedcsvreq0001",
            "sha256:outfail000000001",
            false,
            ProofJudgment::Failed,
        );
        let current_failed_s1 = RecordedIndependentVerdict::record_blinded(
            "verd-s1-fail",
            s1.clone(),
            accepted_source_rev,
            "sha256:outfail000000002",
            false,
            ProofJudgment::Failed,
        );
        let current_ok_s1 = RecordedIndependentVerdict::record_blinded(
            "verd-s1-ok",
            s1.clone(),
            accepted_source_rev,
            "sha256:outok00000000002",
            false,
            ProofJudgment::Proven,
        );

        // US-1a: Stale s0 Failed verdict against repaired s1 state MUST return Stale (NOT Failed),
        // whether require_independent_verification is false or true.
        let r_stale_no_ind = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_no_ind,
            &policy_s1_no_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            None,
            Some(&stale_failed_s0),
        );
        assert_eq!(
            r_stale_no_ind.independence_judgment,
            ProofJudgment::Stale,
            "US-1: stale s0 Failed verdict must return Stale on repaired s1 state: {r_stale_no_ind:?}"
        );
        let r_stale_ind = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_ind,
            &policy_s1_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            None,
            Some(&stale_failed_s0),
        );
        assert_eq!(
            r_stale_ind.independence_judgment,
            ProofJudgment::Stale,
            "US-1: stale s0 Failed verdict must return Stale when independent verification required: {r_stale_ind:?}"
        );

        // US-1b: Incomplete current state MUST return Unknown even with a Failed recorded_verdict.
        let r_incomplete = qualify_claim_independence(
            &make_claim("s1"),
            &incomplete,
            &policy_s1_no_ind,
            &policy_s1_no_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            None,
            Some(&current_failed_s1),
        );
        assert_eq!(
            r_incomplete.independence_judgment,
            ProofJudgment::Unknown,
            "US-1: incomplete current state must return Unknown, not Failed: {r_incomplete:?}"
        );

        // US-1c: Stale policy.bound (s0 != s1) MUST return Stale even with a Failed recorded_verdict.
        let r_stale_pol = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s0_no_ind,
            &policy_s0_no_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            None,
            Some(&current_failed_s1),
        );
        assert_eq!(
            r_stale_pol.independence_judgment,
            ProofJudgment::Stale,
            "US-1: stale policy.bound must return Stale, not Failed: {r_stale_pol:?}"
        );

        // US-1d: Current-state Failed verdict still returns Failed even when require_independent_verification == false.
        let r_curr_fail = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_no_ind,
            &[],
            Some(&valid_envelope),
            &base_attr,
            None,
            Some(&current_failed_s1),
        );
        assert_eq!(
            r_curr_fail.independence_judgment,
            ProofJudgment::Failed,
            "current-state Failed verdict must still return Failed"
        );

        // Positive baseline: distinct human_principal -> Proven.
        let ok_del = EvaluatorDelegation {
            delegation_id: "del-ok".into(),
            evaluator_actor: "verifier-agent".into(),
            human_principal: "human-owner@example.invalid".into(),
            policy_revision: "pol-r4".into(),
            active: true,
            requires_routine_human_approval: false,
        };
        let r_ok_del = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_ind,
            &policy_s1_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&ok_del),
            Some(&current_ok_s1),
        );
        assert_eq!(
            r_ok_del.independence_judgment,
            ProofJudgment::Proven,
            "baseline distinct human_principal must be Proven: {r_ok_del:?}"
        );

        // FA-3a: Evaluator self-delegation (human_principal == evaluator_actor) -> NotProven.
        let self_del = EvaluatorDelegation {
            delegation_id: "del-self".into(),
            evaluator_actor: "verifier-agent".into(),
            human_principal: " verifier-agent ".into(),
            policy_revision: "pol-r4".into(),
            active: true,
            requires_routine_human_approval: false,
        };
        let r_self_del = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_ind,
            &policy_s1_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&self_del),
            Some(&current_ok_s1),
        );
        assert_eq!(
            r_self_del.independence_judgment,
            ProofJudgment::NotProven,
            "FA-3: self-delegated evaluator (human_principal == evaluator_actor) must be NotProven: {r_self_del:?}"
        );
        assert!(
            r_self_del
                .withheld_reasons
                .contains(&"EVALUATOR_SELF_DELEGATED_PRINCIPAL".to_string())
        );

        // FA-3b: Reviewer as delegating principal (human_principal == reviewer_actor) -> NotProven.
        let rev_del = EvaluatorDelegation {
            delegation_id: "del-rev".into(),
            evaluator_actor: "verifier-agent".into(),
            human_principal: " reviewer-agent ".into(),
            policy_revision: "pol-r4".into(),
            active: true,
            requires_routine_human_approval: false,
        };
        let r_rev_del = qualify_claim_independence(
            &make_claim("s1"),
            &s1,
            &policy_s1_ind,
            &policy_s1_ind.required_isolation_axes,
            Some(&valid_envelope),
            &base_attr,
            Some(&rev_del),
            Some(&current_ok_s1),
        );
        assert_eq!(
            r_rev_del.independence_judgment,
            ProofJudgment::NotProven,
            "FA-3: reviewer as human_principal must be NotProven: {r_rev_del:?}"
        );
        assert!(
            r_rev_del
                .withheld_reasons
                .contains(&"REVIEWER_IS_DELEGATING_PRINCIPAL".to_string())
        );

        // Companion polish 6a (#2589): Conflicting valid completion hash on an already-Completed PendingAttempt
        // sets remaining_attempts = 0 and keeps can_retry() == false even after record_readback_confirmed.
        let mut att = PendingAttempt::new("att-conflict-r4", s1, 2000, 2);
        assert!(matches!(
            att.receive_success_event(1500, "sha256:firsthash0000001"),
            AttemptTerminalOutcome::Completed { .. }
        ));
        let conflict = att.receive_success_event(1600, "sha256:secondhash000002");
        assert!(matches!(
            conflict,
            AttemptTerminalOutcome::Stopped { reason } if reason == "conflicting_completion_evidence"
        ));
        assert_eq!(att.remaining_attempts, 0);
        assert!(!att.can_retry());
        assert!(att.record_readback_confirmed("sha256:readback0000001"));
        assert!(
            !att.can_retry(),
            "conflicting_completion_evidence must not auto-retry even after readback confirmation"
        );
    }
}
