//! First-class headless / non-interactive execution contract and typed
//! escalation dispositions (#2271).
//!
//! Enforces P0 #1949/#2294 hygiene: headless escalation payloads describe ONLY
//! the actionable independent human decision, immutable correlation identity,
//! and typed resume handle — never human-facing Decapod CLI commands, env var
//! handoffs, operator impersonation, or manual receipt-ID relay instructions.

use crate::core::error::DecapodError;
use crate::core::governance_document;
use crate::core::mentor::reflection::{
    self, Disposition, Outcome, PLAN_REF, SourceRef, escalation,
};
use crate::plan_governance::{self, GovernedPlan, SpecReviewDisposition};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Deterministic JSON schema identifier for headless escalation envelopes.
pub const HEADLESS_ESCALATION_SCHEMA: &str = "decapod.headless-escalation.v1";

/// Deterministic JSON schema identifier for durable headless resume status readbacks.
pub const HEADLESS_RESUME_STATUS_SCHEMA: &str = "decapod.headless-resume-status.v1";

/// Distinct non-zero exit code emitted in headless mode when reflection reaches
/// a `human_decision` or `blocked` authority disposition (distinct from generic
/// error exit `1` and success exit `0`).
pub const HEADLESS_ESCALATION_EXIT_CODE: i32 = 42;

static CLI_HEADLESS: AtomicBool = AtomicBool::new(false);

/// Enable process-wide headless mode from the global `--headless` CLI flag.
pub fn set_cli_headless(enabled: bool) {
    CLI_HEADLESS.store(enabled, Ordering::Relaxed);
}

/// Returns `true` when first-class headless mode is active via either the
/// global `--headless` CLI flag or a truthy `DECAPOD_HEADLESS` environment value.
pub fn is_headless() -> bool {
    if CLI_HEADLESS.load(Ordering::Relaxed) {
        return true;
    }
    env_headless_enabled()
}

fn env_headless_enabled() -> bool {
    let Some(raw) = std::env::var_os("DECAPOD_HEADLESS") else {
        return false;
    };
    let text = raw.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// Lifecycle state of a headless escalation or persisted continuation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EscalationState {
    Pending,
    Resolved,
    Blocked,
    Denied,
    Expired,
    Stale,
    Unavailable,
}

/// Durable correlation handle for cold resume across fresh processes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResumeHandle {
    pub task_id: String,
    pub submission_id: String,
    pub expected_token: String,
    pub context_digest: String,
    pub custody_digest: String,
    pub round: usize,
    pub remaining_rounds: usize,
    pub plan_ref: String,
}

/// Actionable decision subject surfaced to an external host or human decision surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EscalationSubject {
    pub task_id: String,
    pub intent: String,
    pub question: String,
    pub subject_digest: String,
    pub sources: Vec<SourceRef>,
}

/// Authority contract required to clear the escalation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequiredAuthority {
    pub independent_human_required: bool,
    pub self_authorization_permitted: bool,
    pub authority_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Deterministic machine-readable escalation envelope emitted in headless mode
/// whenever reflection reaches `human_decision` or `blocked`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeadlessEscalationEnvelope {
    pub schema: String,
    pub disposition: Disposition,
    pub state: EscalationState,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<escalation::ReasonCode>,
    pub decision_id: String,
    pub blocker_id: String,
    pub resume_handle: ResumeHandle,
    pub subject: EscalationSubject,
    pub required_authority: RequiredAuthority,
    pub human_action_required: String,
    pub execution_blocked: bool,
    pub terminal: bool,
    pub completion_proven: bool,
    pub contains_cli_admin_noise: bool,
}

/// Durable readback envelope for cold-process inspection and resume verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeadlessResumeStatus {
    pub schema: String,
    pub has_reflection: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub state: EscalationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    pub authority_arrived: bool,
    pub resume_ready: bool,
    pub execution_blocked: bool,
    pub terminal: bool,
    pub completion_proven: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_handle: Option<ResumeHandle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation: Option<HeadlessEscalationEnvelope>,
    pub contains_cli_admin_noise: bool,
}

/// Forbidden human-facing CLI / admin noise markers banned by P0 #1949/#2294.
const FORBIDDEN_CLI_ADMIN_PATTERNS: &[&str] = &[
    "decapod govern policy approve",
    "decapod govern ",
    "decapod policy ",
    "decapod session ",
    "decapod todo ",
    "decapod workspace ",
    "decapod validate",
    "decapod rpc",
    "decapod_agent_id",
    "decapod_session_password",
    "decapod_headless",
    "--approval-id",
    "--receipt",
    "receipt_id",
    "receipt-id",
    "relay the receipt",
    "paste the receipt",
];

/// Returns `true` if `text` contains human-facing Decapod CLI commands, raw env
/// vars, operator impersonation strings, or manual receipt-ID relay instructions.
pub fn contains_cli_admin_noise(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    FORBIDDEN_CLI_ADMIN_PATTERNS
        .iter()
        .any(|pattern| lower.contains(pattern))
}

fn sanitize_human_text(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_cli_admin_noise(trimmed) {
        fallback.to_string()
    } else {
        trimmed.chars().take(512).collect()
    }
}

/// Returns `true` when headless mode is active and the reflection outcome is a
/// `human_decision` or `blocked` authority disposition requiring typed escalation.
pub fn should_escalate_headless(outcome: &Outcome) -> bool {
    is_headless()
        && matches!(
            outcome.disposition,
            Disposition::HumanDecision | Disposition::Blocked
        )
}

fn stable_digest(value: &Value) -> Result<String, DecapodError> {
    governance_document::digest(value)
}

/// Build a deterministic, P0-hygiene-verified `HeadlessEscalationEnvelope` from
/// the persisted governed plan and reflection outcome.
pub fn build_headless_escalation(
    plan: &GovernedPlan,
    outcome: &Outcome,
    state_override: Option<EscalationState>,
) -> Result<HeadlessEscalationEnvelope, DecapodError> {
    let journal = plan.reflection.as_ref();
    let last_receipt = journal.and_then(|j| j.receipts.last());
    let task_id = journal
        .map(|j| j.task_id.clone())
        .or_else(|| plan.todo_ids.first().cloned())
        .unwrap_or_else(|| "unbound".to_string());
    let custody_digest = journal
        .map(|j| j.custody_digest.clone())
        .unwrap_or_default();
    let submission_id = last_receipt
        .map(|r| r.submission_id.clone())
        .unwrap_or_else(|| "unknown".to_string());

    let subject_digest = outcome
        .escalation
        .as_ref()
        .map(|e| e.subject_digest.clone())
        .unwrap_or(stable_digest(&json!({
            "task_id": task_id,
            "intent": plan.intent,
            "reason": outcome.reason,
        }))?);

    let authority_req = outcome
        .escalation
        .as_ref()
        .and_then(|e| e.authority.as_ref());

    let authority_kind = if let Some(challenge) = &outcome.challenge {
        if challenge.trigger.starts_with("human_policy_authority") {
            "human_policy_authority"
        } else if challenge.trigger.starts_with("human_spec_review") {
            "human_spec_review"
        } else if challenge.trigger.starts_with("human_question") {
            "human_plan_decision"
        } else if outcome.disposition == Disposition::HumanDecision {
            "human_decision"
        } else {
            "blocked_reflection"
        }
    } else if outcome.disposition == Disposition::HumanDecision {
        "human_decision"
    } else {
        "blocked_reflection"
    };

    let fallback_question = match authority_kind {
        "human_policy_authority" => match authority_req {
            Some(auth) => match &auth.target {
                Some(target) => format!(
                    "Approve or deny gated operation '{}' on target '{}'.",
                    auth.command, target
                ),
                None => format!("Approve or deny gated operation '{}'.", auth.command),
            },
            None => "Approve or deny the policy-gated operation.".to_string(),
        },
        "human_spec_review" => {
            "Resolve the pending specification review decision before execution continues."
                .to_string()
        }
        "human_plan_decision" => {
            "Provide the required business or product decision recorded on the governed plan."
                .to_string()
        }
        _ => format!(
            "Review the blocked governance condition ({}) and provide direction for a new workstream.",
            outcome.reason
        ),
    };

    let raw_question = outcome
        .challenge
        .as_ref()
        .map(|c| c.question.as_str())
        .unwrap_or("");
    let clean_question = sanitize_human_text(raw_question, &fallback_question);
    let clean_intent = sanitize_human_text(
        &plan.intent,
        "Governed change intent requires independent human review.",
    );

    let human_action_required = match outcome.disposition {
        Disposition::HumanDecision => match authority_kind {
            "human_policy_authority" => match authority_req {
                Some(auth) => match &auth.target {
                    Some(target) => format!(
                        "Independent human authorization is required for operation '{}' on target '{}'.",
                        auth.command, target
                    ),
                    None => format!(
                        "Independent human authorization is required for operation '{}'.",
                        auth.command
                    ),
                },
                None => "Independent human authorization is required before execution may proceed."
                    .to_string(),
            },
            "human_spec_review" => format!(
                "Independent human specification review decision required: {}",
                clean_question
            ),
            _ => format!("Independent human decision required: {}", clean_question),
        },
        Disposition::Blocked => format!(
            "Independent human review is required because bounded governance reflection stopped ({}).",
            outcome.reason
        ),
        _ => "No human escalation required.".to_string(),
    };
    let human_action_required = sanitize_human_text(
        &human_action_required,
        "Independent human decision is required before execution may proceed.",
    );

    let sources = outcome
        .challenge
        .as_ref()
        .map(|c| c.sources.clone())
        .or_else(|| outcome.escalation.as_ref().map(|e| e.sources.clone()))
        .unwrap_or_default();

    let decision_id = stable_digest(&json!({
        "schema": HEADLESS_ESCALATION_SCHEMA,
        "task_id": task_id,
        "subject_digest": subject_digest,
        "authority_kind": authority_kind,
        "operation": authority_req.map(|a| a.command.as_str()),
        "target": authority_req.and_then(|a| a.target.as_deref()),
    }))?;

    let blocker_id = outcome
        .challenge
        .as_ref()
        .map(|c| c.id.clone())
        .unwrap_or(stable_digest(&json!({
            "disposition": outcome.disposition,
            "reason": outcome.reason,
            "context_digest": outcome.context_digest,
        }))?);

    let state = state_override.unwrap_or(match outcome.disposition {
        Disposition::HumanDecision => EscalationState::Pending,
        Disposition::Blocked => EscalationState::Blocked,
        Disposition::Proceed => EscalationState::Resolved,
        Disposition::Reflect => EscalationState::Pending,
    });

    let mut envelope = HeadlessEscalationEnvelope {
        schema: HEADLESS_ESCALATION_SCHEMA.to_string(),
        disposition: outcome.disposition,
        state,
        reason: outcome.reason.clone(),
        reason_code: outcome.escalation.as_ref().map(|e| e.reason_code.clone()),
        decision_id,
        blocker_id,
        resume_handle: ResumeHandle {
            task_id: task_id.clone(),
            submission_id,
            expected_token: outcome.token.clone(),
            context_digest: outcome.context_digest.clone(),
            custody_digest,
            round: outcome.round,
            remaining_rounds: outcome.remaining_rounds,
            plan_ref: PLAN_REF.to_string(),
        },
        subject: EscalationSubject {
            task_id,
            intent: clean_intent,
            question: clean_question,
            subject_digest,
            sources,
        },
        required_authority: RequiredAuthority {
            independent_human_required: matches!(
                outcome.disposition,
                Disposition::HumanDecision | Disposition::Blocked
            ),
            self_authorization_permitted: false,
            authority_kind: authority_kind.to_string(),
            operation: authority_req.map(|a| a.command.clone()),
            target: authority_req.and_then(|a| a.target.clone()),
        },
        human_action_required,
        execution_blocked: outcome.execution_blocked,
        terminal: outcome.terminal,
        completion_proven: false,
        contains_cli_admin_noise: false,
    };

    let serialized = serde_json::to_string(&envelope)
        .map_err(|e| DecapodError::ValidationError(format!("HEADLESS_ESCALATION_ENCODE: {e}")))?;
    envelope.contains_cli_admin_noise = contains_cli_admin_noise(&serialized);
    Ok(envelope)
}

/// Inspect the persisted reflection/escalation state in `.decapod/governance.json`
/// from a fresh process (cold resume readback) and evaluate whether independent
/// authority has arrived without mutating repository state.
pub fn inspect_persisted_escalation(
    root: &Path,
    task_id_filter: Option<&str>,
) -> Result<HeadlessResumeStatus, DecapodError> {
    let Some(plan) = plan_governance::load_plan(root)? else {
        return Ok(HeadlessResumeStatus {
            schema: HEADLESS_RESUME_STATUS_SCHEMA.to_string(),
            has_reflection: false,
            task_id: task_id_filter.map(str::to_string),
            state: EscalationState::Unavailable,
            disposition: None,
            authority_arrived: false,
            resume_ready: false,
            execution_blocked: false,
            terminal: false,
            completion_proven: false,
            resume_handle: None,
            escalation: None,
            contains_cli_admin_noise: false,
        });
    };

    let Some(journal) = plan.reflection.as_ref() else {
        return Ok(HeadlessResumeStatus {
            schema: HEADLESS_RESUME_STATUS_SCHEMA.to_string(),
            has_reflection: false,
            task_id: task_id_filter
                .map(str::to_string)
                .or_else(|| plan.todo_ids.first().cloned()),
            state: EscalationState::Unavailable,
            disposition: None,
            authority_arrived: false,
            resume_ready: false,
            execution_blocked: false,
            terminal: false,
            completion_proven: false,
            resume_handle: None,
            escalation: None,
            contains_cli_admin_noise: false,
        });
    };

    if let Some(expected_task) = task_id_filter
        && journal.task_id != expected_task
    {
        return Err(DecapodError::ValidationError(
            "REFLECTION_TASK_MISMATCH".into(),
        ));
    }

    let last_receipt = journal
        .receipts
        .last()
        .ok_or_else(|| DecapodError::ValidationError("REFLECTION_INVALID_JOURNAL".into()))?;
    let active_outcome = journal.stop.as_ref().unwrap_or(&last_receipt.outcome);

    let resume_handle = ResumeHandle {
        task_id: journal.task_id.clone(),
        submission_id: last_receipt.submission_id.clone(),
        expected_token: active_outcome.token.clone(),
        context_digest: active_outcome.context_digest.clone(),
        custody_digest: journal.custody_digest.clone(),
        round: active_outcome.round,
        remaining_rounds: active_outcome.remaining_rounds,
        plan_ref: PLAN_REF.to_string(),
    };

    let custody_matches = reflection::custody(root, &journal.task_id)
        .ok()
        .map(|live| live == journal.custody_digest);
    let context_matches = reflection::context(root, &plan, &last_receipt.evidence)
        .ok()
        .map(|live| live == active_outcome.context_digest);

    let (state, authority_arrived, resume_ready) =
        if journal.stop.is_some() || active_outcome.disposition == Disposition::Blocked {
            (EscalationState::Blocked, false, false)
        } else if custody_matches.is_none() || context_matches.is_none() {
            (EscalationState::Unavailable, false, false)
        } else if active_outcome.disposition == Disposition::Proceed {
            if custody_matches == Some(false) || context_matches == Some(false) {
                (EscalationState::Stale, false, false)
            } else {
                (EscalationState::Resolved, true, true)
            }
        } else if active_outcome.disposition == Disposition::HumanDecision {
            let auth_req = active_outcome
                .escalation
                .as_ref()
                .and_then(|e| e.authority.as_ref());
            if let Some(auth_req) = auth_req {
                match escalation::authority_snapshot(root, Some(auth_req)) {
                    Ok(snapshot) => {
                        let approved = snapshot
                            .get("approved")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let human_required = snapshot
                            .get("human_required")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if approved && !human_required {
                            if custody_matches == Some(false) {
                                (EscalationState::Stale, true, false)
                            } else {
                                (EscalationState::Resolved, true, !active_outcome.terminal)
                            }
                        } else if custody_matches == Some(false) {
                            (EscalationState::Stale, false, false)
                        } else {
                            (EscalationState::Pending, false, false)
                        }
                    }
                    Err(_) => (EscalationState::Unavailable, false, false),
                }
            } else {
                let pending_human_gates = !plan.human_questions.is_empty()
                    || plan
                        .spec_reviews
                        .iter()
                        .any(|r| r.disposition == SpecReviewDisposition::RequiresDecision);
                if !pending_human_gates {
                    if custody_matches == Some(false) {
                        (EscalationState::Stale, true, false)
                    } else {
                        (EscalationState::Resolved, true, !active_outcome.terminal)
                    }
                } else if custody_matches == Some(false) || context_matches == Some(false) {
                    (EscalationState::Stale, false, false)
                } else {
                    (EscalationState::Pending, false, false)
                }
            }
        } else if custody_matches == Some(false) || context_matches == Some(false) {
            (EscalationState::Stale, false, false)
        } else {
            (EscalationState::Pending, false, false)
        };

    let escalation = matches!(
        active_outcome.disposition,
        Disposition::HumanDecision | Disposition::Blocked
    )
    .then(|| build_headless_escalation(&plan, active_outcome, Some(state)))
    .transpose()?;

    let mut status = HeadlessResumeStatus {
        schema: HEADLESS_RESUME_STATUS_SCHEMA.to_string(),
        has_reflection: true,
        task_id: Some(journal.task_id.clone()),
        state,
        disposition: Some(active_outcome.disposition),
        authority_arrived,
        resume_ready,
        execution_blocked: active_outcome.execution_blocked
            || matches!(state, EscalationState::Stale | EscalationState::Unavailable),
        terminal: active_outcome.terminal,
        completion_proven: false,
        resume_handle: Some(resume_handle),
        escalation,
        contains_cli_admin_noise: false,
    };

    let serialized = serde_json::to_string(&status)
        .map_err(|e| DecapodError::ValidationError(format!("HEADLESS_RESUME_ENCODE: {e}")))?;
    status.contains_cli_admin_noise = contains_cli_admin_noise(&serialized);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::mentor::reflection::{Challenge, Journal, Progress, Receipt};
    use crate::plan_governance::{PlanState, ScopeConstraints};

    fn sample_plan(intent: &str) -> GovernedPlan {
        GovernedPlan {
            schema_version: "1.1.0".into(),
            title: "Test plan".into(),
            intent: intent.into(),
            state: PlanState::Approved,
            accepted_selected_work_revision: None,
            todo_ids: vec!["feat_test".into()],
            proof_hooks: vec!["decapod validate".into()],
            unknowns: vec![],
            human_questions: vec!["Choose production retention window (30d vs 90d)?".into()],
            stop_conditions: vec![],
            unresolved_contradictions: vec![],
            deferred_questions: vec![],
            constraints: ScopeConstraints::default(),
            phases: vec![],
            spec_reviews: vec![],
            reflection: Some(Journal {
                task_id: "feat_test".into(),
                custody_digest: "sha256:custody123".into(),
                receipts: vec![Receipt {
                    submission_id: "sub-1".into(),
                    input_digest: "sha256:input123".into(),
                    progress_digest: "sha256:prog123".into(),
                    touched_paths: vec![],
                    pending_ids: vec!["sha256:blocker123".into()],
                    resolved_ids: vec![],
                    evidence: vec![],
                    outcome: sample_human_outcome(
                        "Choose production retention window (30d vs 90d)?",
                    ),
                }],
                stop: None,
            }),
            original_request: None,
            clarifications: vec![],
            derived_duties: vec![],
            delivery_endpoint: None,
            delivery_phase: None,
            defect_dispositions: vec![],
            accepted_user_outcome: None,
            candidate_interpretation: None,
            acceptance_criteria: vec![],
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn sample_human_outcome(question: &str) -> Outcome {
        Outcome {
            schema_version: "decapod.reflection.v2".into(),
            disposition: Disposition::HumanDecision,
            reason: "existing_human_gate".into(),
            challenge: Some(Challenge {
                id: "sha256:blocker123".into(),
                question: question.into(),
                trigger: "human_question:abc".into(),
                sources: vec![SourceRef {
                    ref_path: PLAN_REF.into(),
                    hash: "sha256:plan123".into(),
                }],
                investigation: "Obtain independent human decision.".into(),
                enforceable: true,
            }),
            token: "sha256:tok123".into(),
            round: 1,
            remaining_rounds: 2,
            terminal: false,
            execution_blocked: true,
            context_digest: "sha256:ctx123".into(),
            next_action: "Await human decision.".into(),
            completion_proven: false,
            escalation: Some(escalation::Assessment {
                schema_version: "decapod.escalation.v1".into(),
                reason_code: escalation::ReasonCode::ExistingHumanDependency,
                declared_uncertainty: escalation::Uncertainty::IrreducibleAmbiguity,
                human_escalation_permitted: true,
                semantic_exhaustion_proven: false,
                observed_facts: 0,
                subject_digest: "sha256:subj123".into(),
                sources: vec![],
                limitations: "bounded".into(),
                authority: None,
            }),
            progress: Some(Progress::Initial),
        }
    }

    #[test]
    fn cli_admin_noise_detector_flags_p0_1949_2294_patterns() {
        assert!(contains_cli_admin_noise(
            "Run `decapod govern policy approve --id abc`"
        ));
        assert!(contains_cli_admin_noise(
            "Set DECAPOD_AGENT_ID=operator to continue"
        ));
        assert!(contains_cli_admin_noise(
            "Export DECAPOD_SESSION_PASSWORD and retry"
        ));
        assert!(contains_cli_admin_noise(
            "Relay the receipt_id back to the agent"
        ));
        assert!(!contains_cli_admin_noise(
            "Approve or deny production deployment to us-east-1."
        ));
    }

    #[test]
    fn headless_escalation_envelope_is_deterministic_and_strips_injected_cli_noise() {
        let noisy_question =
            "Run DECAPOD_AGENT_ID=operator decapod govern policy approve --receipt xyz";
        let plan = sample_plan("Deploy audited data retention policy");
        let outcome = sample_human_outcome(noisy_question);

        let env1 = build_headless_escalation(&plan, &outcome, None).unwrap();
        let env2 = build_headless_escalation(&plan, &outcome, None).unwrap();

        assert_eq!(env1, env2);
        assert_eq!(env1.schema, HEADLESS_ESCALATION_SCHEMA);
        assert_eq!(env1.disposition, Disposition::HumanDecision);
        assert_eq!(env1.state, EscalationState::Pending);
        assert!(env1.decision_id.starts_with("sha256:"));
        assert_eq!(env1.blocker_id, "sha256:blocker123");
        assert_eq!(env1.resume_handle.expected_token, "sha256:tok123");
        assert!(env1.required_authority.independent_human_required);
        assert!(!env1.required_authority.self_authorization_permitted);
        assert!(!env1.completion_proven);
        assert!(!env1.contains_cli_admin_noise);

        let json_str = serde_json::to_string(&env1).unwrap();
        assert!(
            !contains_cli_admin_noise(&json_str),
            "leaked noise: {json_str}"
        );
    }
}
