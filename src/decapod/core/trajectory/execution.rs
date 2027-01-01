//! Execution continuity, not a second workflow or validation authority.
//!
//! Checkpoints live in the existing trajectory and Git history. Captures reuse
//! the readiness material inventory and validation epoch, but do not claim
//! candidate readiness, task ownership, or permission for a future operation.

use super::{TrajectoryArtifact, load_trajectory, load_trajectory_cookie, write_trajectory};
use crate::core::{
    bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination},
    db::{Connection, OptionalExtension, params},
    error::DecapodError,
    governance_document,
    readiness_evidence::material::{self, CaptureIo},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const SCHEMA: &str = "1.0.0";
const RESUME_OPERATION: &str = "trajectory.resume";
const MAX_CHECKPOINTS: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionApprovalBinding {
    pub approval_id: String,
    /// Includes issuer, action, scope and expiry, without persisting their text.
    pub record_digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionStateBinding {
    pub schema_version: String,
    pub task_id: String,
    pub run_id: String,
    pub intent_id: String,
    /// Provenance, not a claim that earlier validation applies to a new commit.
    pub head_revision: String,
    pub work_branch: String,
    pub material_digest: String,
    pub plan_digest: String,
    pub trajectory_digest: String,
    pub validation_epoch_digest: String,
    pub governance_digest: String,
    pub policy_digest: String,
    pub task_custody_digest: String,
    pub required_approvals: Vec<ExecutionApprovalBinding>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionCheckpoint {
    pub checkpoint_id: String,
    pub sequence: u64,
    pub binding: ExecutionStateBinding,
    pub binding_digest: String,
}

fn blocked(code: &str, message: &str) -> DecapodError {
    DecapodError::ValidationError(format!("{code}: {message}"))
}

fn digest(value: &impl Serialize) -> Result<String, DecapodError> {
    let bytes = serde_json::to_vec(value).map_err(|_| {
        blocked(
            "EXECUTION_BINDING_INVALID",
            "cannot encode execution identity",
        )
    })?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

pub(super) fn validate_checkpoints(artifact: &TrajectoryArtifact) -> Result<(), DecapodError> {
    if artifact.execution_checkpoints.len() > MAX_CHECKPOINTS {
        return Err(blocked(
            "EXECUTION_CHECKPOINT_LIMIT",
            "trajectory has too many execution checkpoints",
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, checkpoint) in artifact.execution_checkpoints.iter().enumerate() {
        super::validate_run_id(&checkpoint.checkpoint_id)?;
        if checkpoint.sequence != index as u64 + 1
            || !ids.insert(&checkpoint.checkpoint_id)
            || checkpoint.binding.run_id != artifact.run_id
            || checkpoint.binding.schema_version != SCHEMA
            || checkpoint.binding_digest != digest(&checkpoint.binding)?
        {
            return Err(blocked(
                "EXECUTION_CHECKPOINT_CORRUPT",
                "invalid checkpoint sequence, identity or digest",
            ));
        }
    }
    Ok(())
}

/// No raw file contents, command lines, environment, absolute paths or process
/// output are persisted. New nonignored source files must first be staged so
/// the existing complete tracked-material inventory owns their identity.
pub fn capture_execution_binding(
    project_root: &Path,
    task_id: &str,
) -> Result<ExecutionStateBinding, DecapodError> {
    governance_document::with_lock(project_root, || {
        let trajectory = current_trajectory(project_root, task_id)?;
        let approval_ids = trajectory
            .execution_checkpoints
            .last()
            .map(|checkpoint| {
                checkpoint
                    .binding
                    .required_approvals
                    .iter()
                    .map(|approval| approval.approval_id.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        stable_capture(project_root, task_id, &approval_ids)
    })
}

fn current_trajectory(root: &Path, task_id: &str) -> Result<TrajectoryArtifact, DecapodError> {
    let trajectory = load_trajectory_cookie(root)?.ok_or_else(|| {
        blocked(
            "EXECUTION_CONTEXT_MISSING",
            "initialize the current trajectory before checkpointing",
        )
    })?;
    validate_checkpoints(&trajectory)?;
    if task_id.trim().is_empty() || trajectory.task_id.as_deref() != Some(task_id) {
        return Err(blocked(
            "EXECUTION_TASK_MISMATCH",
            "current trajectory must name this task",
        ));
    }
    if trajectory.intent_id.as_deref().is_none_or(str::is_empty)
        || trajectory.original_intent.trim().is_empty()
        || trajectory.derived_intent.trim().is_empty()
    {
        return Err(blocked(
            "EXECUTION_INTENT_MISSING",
            "current accepted intent is required",
        ));
    }
    if !trajectory.blockers.is_empty() || !trajectory.unresolved_assumptions.is_empty() {
        return Err(blocked(
            "EXECUTION_DECISION_REQUIRED",
            "resolve current trajectory blockers and assumptions before resuming",
        ));
    }
    let intent_id = trajectory.intent_id.as_deref().unwrap_or_default();
    let intent = trajectory.custody.intents.get(intent_id).ok_or_else(|| {
        blocked(
            "EXECUTION_INTENT_MISSING",
            "current trajectory has no matching custody intent",
        )
    })?;
    if intent.status.is_terminal() {
        return Err(blocked(
            "EXECUTION_INTENT_TERMINAL",
            "terminal intent cannot authorize continuation",
        ));
    }
    Ok(trajectory)
}

fn accepted_plan(
    root: &Path,
    task_id: &str,
) -> Result<crate::plan_governance::GovernedPlan, DecapodError> {
    use crate::plan_governance::{self, PlanState};
    let plan = plan_governance::load_plan(root)?.ok_or_else(|| {
        blocked(
            "NEEDS_PLAN_APPROVAL",
            "execution checkpoint requires an accepted plan",
        )
    })?;
    if !plan.todo_ids.iter().any(|id| id == task_id) {
        return Err(blocked(
            "NEEDS_PLAN_APPROVAL",
            "current task must belong to an approved or executing plan",
        ));
    }
    plan_governance::ensure_instruction_ready_at(
        root,
        &plan,
        crate::core::validation_rules::EvaluationPhase::DuringExecution,
        "EXECUTION_DECISION_REQUIRED",
    )?;
    if !matches!(plan.state, PlanState::Approved | PlanState::Executing) {
        return Err(blocked(
            "NEEDS_PLAN_APPROVAL",
            "current task must belong to an approved or executing plan",
        ));
    }
    plan_governance::validate_plan_progress(&plan)?;
    crate::core::mentor::reflection::check_execute(
        root,
        &crate::core::store::find_governance_root(root).join(".decapod/data"),
        &plan,
        Some(task_id),
    )?;
    if let Some(phase) = plan
        .phases
        .iter()
        .find(|phase| phase.entered && !phase.completed)
    {
        if !plan_governance::check_phase_entry_gates(root, &phase.id)?.0 {
            return Err(blocked(
                "PHASE_GATE_NOT_SATISFIED",
                "current execution phase entry gates are not satisfied",
            ));
        }
    } else if plan.phases.iter().any(|phase| !phase.completed) {
        return Err(blocked(
            "PHASE_REQUIRED",
            "enter the next accepted phase before resuming",
        ));
    }
    plan_governance::enforce_scope_constraints(root, &plan.constraints)?;
    Ok(plan)
}

fn stable_capture(
    root: &Path,
    task_id: &str,
    approvals: &[String],
) -> Result<ExecutionStateBinding, DecapodError> {
    let first = capture_once(root, task_id, approvals)?;
    let second = capture_once(root, task_id, approvals)?;
    if first != second {
        return Err(blocked(
            "EXECUTION_CAPTURE_CHANGED",
            "source or execution authority changed during capture; retry at a stable boundary",
        ));
    }
    Ok(first)
}

fn capture_once(
    root: &Path,
    task_id: &str,
    approvals: &[String],
) -> Result<ExecutionStateBinding, DecapodError> {
    let mut trajectory = current_trajectory(root, task_id)?;
    let plan = accepted_plan(root, task_id)?;
    let mut io = CaptureBudget::new();
    reject_grafts(root, &mut io)?;
    let material = material::capture_with_io(root, &BTreeSet::new(), &mut io)
        .map_err(|_| blocked("EXECUTION_MATERIAL_UNAVAILABLE", "cannot capture bounded tracked working material; stage new source files, resolve conflicts and retry"))?;
    let epoch = crate::core::validation_epoch::active_validation_epoch_bounded(root)?;
    // Only the checkpoint bookkeeping is omitted. Intent, phase, boundaries,
    // evidence and complete custody history remain bound to their actual bytes.
    trajectory.execution_checkpoints.clear();
    let trajectory_digest = digest(&trajectory.canonicalized())?;
    let mut governance = BTreeMap::new();
    for section in ["claims", "validation"] {
        governance.insert(section, governance_document::read_section(root, section)?);
    }
    let (policy_digest, required_approvals) = capture_policy(root, task_id, approvals, &mut io)?;
    let owner = policy_owner(root, &mut io)?;
    let custody = crate::core::todo::capture_execution_custody_binding(
        &owner.join(".decapod/data"),
        task_id,
        &crate::current_agent_id(),
    )?;
    Ok(ExecutionStateBinding {
        schema_version: SCHEMA.into(),
        task_id: task_id.into(),
        run_id: trajectory.run_id,
        intent_id: trajectory.intent_id.unwrap_or_default(),
        head_revision: material.head_revision.clone(),
        work_branch: material.work_branch.clone(),
        material_digest: material.content_digest().map_err(|_| {
            blocked(
                "EXECUTION_BINDING_INVALID",
                "cannot encode material identity",
            )
        })?,
        plan_digest: digest(&plan)?,
        trajectory_digest,
        validation_epoch_digest: digest(&epoch)?,
        governance_digest: digest(&governance)?,
        policy_digest,
        task_custody_digest: digest(&custody)?,
        required_approvals,
    })
}

/// Identify which immutable execution-binding dimension changed so recovery
/// diagnostics expose the concrete precondition without hashing sensitive data.
fn classify_execution_state_change(
    expected: &ExecutionStateBinding,
    current: &ExecutionStateBinding,
) -> &'static str {
    if current.work_branch != expected.work_branch
        || current.material_digest != expected.material_digest
    {
        "EXECUTION_MATERIAL_CHANGED"
    } else if current.intent_id != expected.intent_id || current.plan_digest != expected.plan_digest
    {
        "EXECUTION_PLAN_OR_INTENT_CHANGED"
    } else if current.required_approvals != expected.required_approvals {
        "EXECUTION_POLICY_CHANGED"
    } else if current.task_custody_digest != expected.task_custody_digest {
        "EXECUTION_TASK_CUSTODY_CHANGED"
    } else if current.policy_digest != expected.policy_digest {
        "EXECUTION_POLICY_CHANGED"
    } else {
        "EXECUTION_GOVERNANCE_OR_TRAJECTORY_CHANGED"
    }
}

/// Re-measures current source and authority. Equality alone is insufficient:
/// expiry/revocation and human gates are evaluated anew by capture_policy and
/// accepted_plan. A checkpoint commit may advance HEAD but cannot rewrite its
/// recorded ancestry or change the working content or branch.
pub fn verify_execution_binding(
    root: &Path,
    task_id: &str,
    expected: &ExecutionStateBinding,
) -> Result<(), DecapodError> {
    governance_document::with_lock(root, || {
        if expected.schema_version != SCHEMA || expected.task_id != task_id {
            return Err(blocked(
                "EXECUTION_BINDING_INVALID",
                "checkpoint schema or task does not match",
            ));
        }
        let approvals = expected
            .required_approvals
            .iter()
            .map(|a| a.approval_id.clone())
            .collect::<Vec<_>>();
        let mut current = stable_capture(root, task_id, &approvals)?;
        let current_head = current.head_revision.clone();
        current.head_revision = expected.head_revision.clone();
        if &current != expected {
            let subcode = classify_execution_state_change(expected, &current);
            return Err(blocked(
                "EXECUTION_STATE_CHANGED",
                &format!(
                    "{subcode}: source, plan, intent, boundaries, policy or required approval changed; review the change and create a fresh checkpoint (`decapod govern workunit checkpoint --task-id {task_id} --operation-id <id>` or `decapod govern trajectory checkpoint --run-id {} --checkpoint-id <id>`)",
                    current.run_id
                ),
            ));
        }
        if !valid_revision(&expected.head_revision) || !valid_revision(&current_head) {
            return Err(blocked(
                "EXECUTION_HISTORY_CHANGED",
                "invalid checkpoint revision",
            ));
        }
        let mut io = CaptureBudget::new();
        reject_grafts(root, &mut io)?;
        io.git(
            root,
            &[
                "merge-base",
                "--is-ancestor",
                &expected.head_revision,
                &current_head,
            ],
        )
        .map_err(|_| {
            blocked(
                "EXECUTION_HISTORY_CHANGED",
                "checkpoint HEAD is no longer an ancestor of the current branch",
            )
        })?;
        Ok(())
    })
}

/// Recheck live execution authority when reusing a completed native path.
/// Validation bookkeeping has its own epoch/history fence and may advance
/// during completion; it cannot substitute for current plan, policy or custody.
pub(crate) fn verify_execution_authority(
    root: &Path,
    expected: &ExecutionStateBinding,
) -> Result<(), DecapodError> {
    let current = capture_execution_binding(root, &expected.task_id)?;
    if current.schema_version != expected.schema_version
        || current.run_id != expected.run_id
        || current.intent_id != expected.intent_id
        || current.head_revision != expected.head_revision
        || current.work_branch != expected.work_branch
        || current.material_digest != expected.material_digest
        || current.plan_digest != expected.plan_digest
        || current.trajectory_digest != expected.trajectory_digest
        || current.policy_digest != expected.policy_digest
        || current.task_custody_digest != expected.task_custody_digest
        || current.required_approvals != expected.required_approvals
    {
        return Err(blocked(
            "OBSERVED_PATH_STALE",
            "source, instruction, plan, effective policy, approval or lease changed after native observation; obtain fresh proof",
        ));
    }
    Ok(())
}

fn valid_revision(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Append a deterministic, idempotent checkpoint to the current Git journal.
/// Reusing an ID with different state fails instead of replacing history.
pub fn checkpoint_execution(
    root: &Path,
    run_id: &str,
    checkpoint_id: &str,
    required_approval_ids: &[String],
) -> Result<ExecutionCheckpoint, DecapodError> {
    super::validate_run_id(checkpoint_id)?;
    governance_document::with_lock(root, || {
        let mut trajectory = load_trajectory(root, run_id)?;
        let task_id = trajectory
            .task_id
            .clone()
            .ok_or_else(|| blocked("EXECUTION_TASK_MISMATCH", "trajectory must name a task"))?;
        // A new checkpoint is not a way to discard a previously declared
        // continuation gate. Additional requirements can be added; removing a
        // requirement needs a newly accepted run/intent with preserved history.
        if let Some(previous) = trajectory.execution_checkpoints.last()
            && previous
                .binding
                .required_approvals
                .iter()
                .any(|approval| !required_approval_ids.contains(&approval.approval_id))
        {
            return Err(blocked(
                "EXECUTION_APPROVAL_REQUIRED",
                "new checkpoint cannot remove the current run's required approval references",
            ));
        }
        let binding = stable_capture(root, &task_id, required_approval_ids)?;
        if let Some(previous) = trajectory
            .execution_checkpoints
            .iter()
            .find(|c| c.checkpoint_id == checkpoint_id)
        {
            verify_execution_binding(root, &task_id, &previous.binding)?;
            if previous.binding.required_approvals != binding.required_approvals {
                return Err(blocked(
                    "EXECUTION_CHECKPOINT_CONFLICT",
                    "checkpoint ID already records different approval requirements",
                ));
            }
            return Ok(previous.clone());
        }
        if trajectory.execution_checkpoints.len() >= MAX_CHECKPOINTS {
            return Err(blocked(
                "EXECUTION_CHECKPOINT_LIMIT",
                "preserve this run in Git before starting a new governed run",
            ));
        }
        let checkpoint = ExecutionCheckpoint {
            checkpoint_id: checkpoint_id.into(),
            sequence: trajectory.execution_checkpoints.len() as u64 + 1,
            binding_digest: digest(&binding)?,
            binding,
        };
        trajectory.execution_checkpoints.push(checkpoint.clone());
        write_trajectory(root, &trajectory)?;
        Ok(checkpoint)
    })
}

/// Read-only continuation gate. This never marks work verified or mutates a
/// receipt, plan, task, approval, or external harness.
pub fn verify_execution_resume(
    root: &Path,
    run_id: &str,
    checkpoint_id: &str,
) -> Result<ExecutionCheckpoint, DecapodError> {
    governance_document::with_lock(root, || {
        let trajectory = load_trajectory(root, run_id)?;
        let checkpoint = trajectory
            .execution_checkpoints
            .iter()
            .find(|c| c.checkpoint_id == checkpoint_id)
            .ok_or_else(|| {
                blocked(
                    "EXECUTION_CHECKPOINT_MISSING",
                    "requested checkpoint is not in the current trajectory",
                )
            })?;
        if checkpoint.binding_digest != digest(&checkpoint.binding)? {
            return Err(blocked(
                "EXECUTION_CHECKPOINT_CORRUPT",
                "checkpoint binding digest does not match",
            ));
        }
        let task = trajectory
            .task_id
            .as_deref()
            .ok_or_else(|| blocked("EXECUTION_TASK_MISMATCH", "current task is missing"))?;
        verify_execution_binding(root, task, &checkpoint.binding)?;
        Ok(checkpoint.clone())
    })
}

// ============================================================================
// #2588: Effect-Boundary Scope Freeze (`accepted_work × live_grant` 2×2 Matrix)
// ============================================================================

/// Strictly normalize a repo-relative governed concrete target path (#2588).
///
/// Rejects empty/blank strings, NUL bytes, backslashes, absolute leading `/`,
/// Windows drive prefixes, glob metacharacters (`*`, `?`, `[`, `]`), and ANY
/// `..` parent traversal component. Collapses benign `./`, redundant `//`, and
/// trailing `/` segments.
fn normalize_governed_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.contains('*')
        || trimmed.contains('?')
        || trimmed.contains('[')
        || trimmed.contains(']')
    {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        if parts.is_empty() && segment.contains(':') {
            return None;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn governed_path_matches_prefix(normalized_path: &str, normalized_prefix: &str) -> bool {
    normalized_path == normalized_prefix
        || normalized_path.starts_with(&format!("{normalized_prefix}/"))
}

/// Strictly normalize a repo-relative governed pattern (supporting prefix paths,
/// root `"."`, and `*` / `**` glob segments while rejecting absolute paths, `..`,
/// NUL bytes, backslashes, Windows drive prefixes, unsupported POSIX wildcard
/// characters (`?`, `[`, `]`), and blank patterns; collapses redundant
/// consecutive `**` segments) (#2588, #2898).
fn normalize_governed_pattern(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.contains('?')
        || trimmed.contains('[')
        || trimmed.contains(']')
    {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut saw_dot = false;
    for segment in trimmed.split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." {
            saw_dot = true;
            continue;
        }
        if segment == ".." {
            return None;
        }
        if parts.is_empty() && segment.contains(':') {
            return None;
        }
        if segment == "**" && parts.last().copied() == Some("**") {
            continue;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return saw_dot.then(|| ".".to_string());
    }
    if parts.len() == 1 && parts[0] == "**" {
        return Some(".".to_string());
    }
    Some(parts.join("/"))
}

fn wildcard_segment_match(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            ti += 1;
            pi += 1;
        } else if let Some(sp) = star_pi {
            star_ti += 1;
            ti = star_ti;
            pi = sp + 1;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn match_glob_segments(path: &[&str], pat: &[&str]) -> bool {
    let n = path.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for &p in pat {
        let mut next = vec![false; n + 1];
        if p == "**" {
            let mut any = false;
            for i in 0..=n {
                any |= dp[i];
                next[i] = any;
            }
        } else {
            for i in 0..n {
                if dp[i] && wildcard_segment_match(path[i], p) {
                    next[i + 1] = true;
                }
            }
        }
        dp = next;
    }
    dp[n]
}

fn governed_path_matches_pattern(normalized_path: &str, normalized_pattern: &str) -> bool {
    if normalized_pattern == "." {
        return true;
    }
    if !normalized_pattern.contains('*') {
        return governed_path_matches_prefix(normalized_path, normalized_pattern);
    }
    let path_segs: Vec<&str> = normalized_path.split('/').collect();
    let pat_segs: Vec<&str> = normalized_pattern.split('/').collect();
    match_glob_segments(&path_segs, &pat_segs)
}

/// One applicable accepted constraint on the work that may be performed (#2588).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptedConstraint {
    pub constraint_id: String,
    pub allowed_actions: BTreeSet<String>,
    pub allowed_paths: BTreeSet<String>,
    pub forbidden_paths: BTreeSet<String>,
}

impl AcceptedConstraint {
    pub fn covers(&self, action: &str, target_paths: &BTreeSet<String>) -> bool {
        let action = action.trim();
        if action.is_empty() || !self.allowed_actions.iter().any(|a| a.trim() == action) {
            return false;
        }
        if target_paths.is_empty() {
            return false;
        }
        let mut normalized_forbidden = Vec::with_capacity(self.forbidden_paths.len());
        for f in &self.forbidden_paths {
            match normalize_governed_pattern(f) {
                Some(norm) => normalized_forbidden.push(norm),
                None => return false,
            }
        }
        let mut normalized_allowed = Vec::with_capacity(self.allowed_paths.len());
        for a in &self.allowed_paths {
            match normalize_governed_pattern(a) {
                Some(norm) => normalized_allowed.push(norm),
                None => return false,
            }
        }
        if normalized_allowed.is_empty() {
            return false;
        }
        for path in target_paths {
            let Some(norm_path) = normalize_governed_path(path) else {
                return false;
            };
            if normalized_forbidden
                .iter()
                .any(|f| governed_path_matches_pattern(&norm_path, f))
            {
                return false;
            }
            if !normalized_allowed
                .iter()
                .any(|a| governed_path_matches_pattern(&norm_path, a))
            {
                return false;
            }
        }
        true
    }
}

/// Accepted work scope with explicit intent owner and overlapping constraints (#2588).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptedWorkScope {
    pub scope_revision: String,
    pub intent_owner: String,
    pub request_summary: String,
    pub constraints: Vec<AcceptedConstraint>,
}

impl AcceptedWorkScope {
    /// Work is inside scope ONLY when EVERY applicable overlapping constraint admits it.
    pub fn covers_all_constraints(&self, action: &str, target_paths: &BTreeSet<String>) -> bool {
        !self.scope_revision.trim().is_empty()
            && !self.intent_owner.trim().is_empty()
            && !self.constraints.is_empty()
            && self
                .constraints
                .iter()
                .all(|constraint| constraint.covers(action, target_paths))
    }

    pub fn violated_constraints(
        &self,
        action: &str,
        target_paths: &BTreeSet<String>,
    ) -> Vec<String> {
        if self.scope_revision.trim().is_empty() || self.intent_owner.trim().is_empty() {
            return vec!["incomplete_scope_identity".to_string()];
        }
        if self.constraints.is_empty() {
            return vec!["no_accepted_constraints".to_string()];
        }
        if target_paths.is_empty() {
            return vec!["empty_target_paths".to_string()];
        }
        self.constraints
            .iter()
            .filter(|constraint| !constraint.covers(action, target_paths))
            .map(|constraint| constraint.constraint_id.clone())
            .collect()
    }
}

/// Current live delegated permission grant held by an actor (#2588).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveDelegationGrant {
    pub grant_id: String,
    pub holder: String,
    pub actor: String,
    pub policy_revision: String,
    pub permitted_actions: BTreeSet<String>,
    pub permitted_paths: BTreeSet<String>,
    pub active: bool,
    pub revoked: bool,
    pub expires_at_epoch: Option<i64>,
}

impl LiveDelegationGrant {
    pub fn is_live_for(
        &self,
        actor: &str,
        current_policy_revision: &str,
        action: &str,
        target_paths: &BTreeSet<String>,
        now_epoch: i64,
    ) -> bool {
        let actor = actor.trim();
        let current_policy_revision = current_policy_revision.trim();
        let action = action.trim();
        let grant_id = self.grant_id.trim();
        let holder = self.holder.trim();
        let grant_actor = self.actor.trim();
        let grant_policy_rev = self.policy_revision.trim();

        if grant_id.is_empty()
            || holder.is_empty()
            || grant_actor.is_empty()
            || actor.is_empty()
            || grant_policy_rev.is_empty()
            || current_policy_revision.is_empty()
            || action.is_empty()
        {
            return false;
        }
        // Actor cannot self-mint a delegation grant.
        if holder == grant_actor || holder == actor {
            return false;
        }
        if !self.active || self.revoked || grant_actor != actor {
            return false;
        }
        if grant_policy_rev != current_policy_revision {
            return false;
        }
        if self
            .expires_at_epoch
            .is_some_and(|expiry| now_epoch >= expiry)
        {
            return false;
        }
        if !self.permitted_actions.iter().any(|a| a.trim() == action) {
            return false;
        }
        if target_paths.is_empty() {
            return false;
        }
        let mut normalized_permitted = Vec::with_capacity(self.permitted_paths.len());
        for p in &self.permitted_paths {
            match normalize_governed_pattern(p) {
                Some(norm) => normalized_permitted.push(norm),
                None => return false,
            }
        }
        if normalized_permitted.is_empty() {
            return false;
        }
        target_paths.iter().all(|path| {
            normalize_governed_path(path).is_some_and(|norm_path| {
                normalized_permitted
                    .iter()
                    .any(|p| governed_path_matches_pattern(&norm_path, p))
            })
        })
    }
}

/// Durable record & dispatch acknowledgment state at the effect boundary (#2588).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EffectRecordState {
    Recorded,
    PreDispatchAppendFailed,
    PostDispatchAckLostAwaitingReadback,
    StaleRecord,
}

/// Request evaluated at the actual effect boundary after resume verification (#2588).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectBoundaryRequest {
    pub actor: String,
    pub requested_action: String,
    pub target_paths: BTreeSet<String>,
    pub accepted_work: AcceptedWorkScope,
    pub current_policy_revision: String,
    pub live_grants: Vec<LiveDelegationGrant>,
    pub required_holder: String,
    pub now_epoch: i64,
    pub minimum_inputs_present: bool,
    pub minimum_inputs_fresh: bool,
    pub policy_requires_independent_verdict: bool,
    pub independent_verdict: crate::core::governed_transition::ProofJudgment,
    pub record_state: EffectRecordState,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EffectBoundaryAction {
    Allow,
    RouteMissingPermissionToHolder,
    WithholdOutOfScopeWork,
    WithholdBothScopeAndPermission,
    WithholdReconciliationPending,
    RequireReadbackBeforeRetry,
    WithholdMissingOrStaleDependency,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EffectBoundaryDecision {
    pub action: EffectBoundaryAction,
    pub in_scope: bool,
    pub in_delegation: bool,
    pub deficiencies: Vec<String>,
    pub route_to_holder: Option<String>,
    pub route_to_intent_owner: Option<String>,
    pub reason: String,
}

/// Separate proposed edit to the accepted work set; adoptable ONLY by the authorized
/// intent owner while preserving prior history (#2588).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeEditProposal {
    pub proposal_id: String,
    pub proposed_by: String,
    pub base_scope_revision: String,
    pub new_scope_revision: String,
    pub added_actions: BTreeSet<String>,
    pub added_paths: BTreeSet<String>,
    #[serde(default)]
    pub removed_forbidden_paths: BTreeSet<String>,
    pub affected_check_ids: Vec<String>,
}

/// Adopt a proposed edit to the accepted scope ONLY when invoked by the authorized
/// `intent_owner`, preserving the original scope history and returning the exact
/// checks requiring reassessment (#2588).
pub fn adopt_scope_edit(
    current_scope: &AcceptedWorkScope,
    proposal: &ScopeEditProposal,
    adopting_actor: &str,
) -> Result<(AcceptedWorkScope, Vec<String>), DecapodError> {
    let owner = current_scope.intent_owner.trim();
    let actor = adopting_actor.trim();
    let proposal_id = proposal.proposal_id.trim();
    let proposed_by = proposal.proposed_by.trim();
    let base_rev = proposal.base_scope_revision.trim();
    let new_rev = proposal.new_scope_revision.trim();
    if owner.is_empty()
        || actor.is_empty()
        || proposal_id.is_empty()
        || proposed_by.is_empty()
        || base_rev.is_empty()
        || new_rev.is_empty()
    {
        return Err(blocked(
            "SCOPE_EDIT_INVALID_IDENTITY",
            "scope edit adoption requires non-empty intent owner, adopting actor, proposal_id, proposed_by, and scope revisions",
        ));
    }
    if actor != owner {
        return Err(blocked(
            "SCOPE_EDIT_UNAUTHORIZED",
            &format!(
                "actor '{actor}' is not the authorized intent owner '{owner}' and cannot adopt proposed scope edit '{proposal_id}'"
            ),
        ));
    }
    if base_rev != current_scope.scope_revision.trim() {
        return Err(blocked(
            "SCOPE_EDIT_STALE_BASE",
            "proposed scope edit targets an outdated accepted scope revision",
        ));
    }
    if new_rev == base_rev {
        return Err(blocked(
            "SCOPE_EDIT_REVISION_UNCHANGED",
            "adopted scope edit must advance scope_revision to a distinct revision",
        ));
    }
    if current_scope.constraints.is_empty() {
        return Err(blocked(
            "SCOPE_EDIT_NO_CONSTRAINTS",
            "cannot adopt scope edit onto a scope with no accepted constraints",
        ));
    }
    let mut normalized_added_actions = BTreeSet::new();
    for action in &proposal.added_actions {
        let trimmed = action.trim();
        if trimmed.is_empty() {
            return Err(blocked(
                "SCOPE_EDIT_INVALID_ACTION",
                "proposed added action cannot be empty or whitespace",
            ));
        }
        normalized_added_actions.insert(trimmed.to_string());
    }
    let mut normalized_added_paths = BTreeSet::new();
    for path in &proposal.added_paths {
        let Some(norm) = normalize_governed_pattern(path) else {
            return Err(blocked(
                "SCOPE_EDIT_INVALID_PATH",
                &format!("proposed added path '{path}' is invalid or contains traversal"),
            ));
        };
        normalized_added_paths.insert(norm);
    }
    let mut normalized_removed_forbidden = BTreeSet::new();
    for path in &proposal.removed_forbidden_paths {
        let Some(norm) = normalize_governed_pattern(path) else {
            return Err(blocked(
                "SCOPE_EDIT_INVALID_PATH",
                &format!(
                    "proposed removed forbidden path '{path}' is invalid or contains traversal"
                ),
            ));
        };
        normalized_removed_forbidden.insert(norm);
    }
    if normalized_added_actions.is_empty()
        && normalized_added_paths.is_empty()
        && normalized_removed_forbidden.is_empty()
    {
        return Err(blocked(
            "SCOPE_EDIT_EMPTY_CHANGE",
            "scope edit proposal must specify at least one valid action, path, or forbidden-path change",
        ));
    }
    let mut updated = current_scope.clone();
    updated.scope_revision = new_rev.to_string();
    for constraint in &mut updated.constraints {
        constraint
            .allowed_actions
            .extend(normalized_added_actions.iter().cloned());
        constraint
            .allowed_paths
            .extend(normalized_added_paths.iter().cloned());
        if !normalized_removed_forbidden.is_empty() {
            constraint.forbidden_paths.retain(|f| {
                normalize_governed_pattern(f)
                    .map(|norm| !normalized_removed_forbidden.contains(&norm))
                    .unwrap_or(true)
            });
        }
    }
    Ok((updated, proposal.affected_check_ids.clone()))
}

fn live_delegation_satisfied(request: &EffectBoundaryRequest) -> bool {
    let required_holder = request.required_holder.trim();
    let actor = request.actor.trim();
    if required_holder.is_empty() || actor.is_empty() || required_holder == actor {
        return false;
    }
    request.live_grants.iter().any(|g| {
        g.holder.trim() == required_holder
            && g.is_live_for(
                &request.actor,
                &request.current_policy_revision,
                &request.requested_action,
                &request.target_paths,
                request.now_epoch,
            )
    })
}

/// Evaluate the governed effect boundary immediately after (and re-verifying)
/// `verify_execution_resume` (#2588).
///
/// Crosses `accepted_work × live_grant` in a strict 2×2 matrix while binding and
/// cross-checking the verified `ExecutionCheckpoint` (`task_id`, trajectory
/// `repo_scope` / `active_boundaries`, plan `forbidden_paths`, and `policy_digest`),
/// minimum inputs, live delegation holder, independent verdict, and durable
/// record/readback status.
pub fn evaluate_effect_boundary(
    root: &Path,
    run_id: &str,
    checkpoint_id: &str,
    request: &EffectBoundaryRequest,
) -> EffectBoundaryDecision {
    // 1. Recheck accepted revisions & checkout binding at the actual effect boundary,
    //    and retain the verified ExecutionCheckpoint for cross-checking below.
    let checkpoint = match verify_execution_resume(root, run_id, checkpoint_id) {
        Ok(cp) => cp,
        Err(err) => {
            return EffectBoundaryDecision {
                action: EffectBoundaryAction::WithholdMissingOrStaleDependency,
                in_scope: false,
                in_delegation: false,
                deficiencies: vec![format!("ACCEPTED_REVISION_OR_BINDING_FAILED:{err}")],
                route_to_holder: None,
                route_to_intent_owner: Some(request.accepted_work.intent_owner.clone()),
                reason: format!("effect boundary recheck failed: {err}"),
            };
        }
    };
    if checkpoint.checkpoint_id != checkpoint_id
        || checkpoint.binding.run_id != run_id
        || checkpoint.binding.task_id.trim().is_empty()
        || checkpoint.binding.policy_digest.trim().is_empty()
    {
        return EffectBoundaryDecision {
            action: EffectBoundaryAction::WithholdMissingOrStaleDependency,
            in_scope: false,
            in_delegation: false,
            deficiencies: vec!["CHECKPOINT_BINDING_INCOMPLETE".to_string()],
            route_to_holder: None,
            route_to_intent_owner: Some(request.accepted_work.intent_owner.clone()),
            reason: "verified execution checkpoint binding is incomplete or mismatched".to_string(),
        };
    }

    let in_scope = request
        .accepted_work
        .covers_all_constraints(&request.requested_action, &request.target_paths);
    let in_delegation = live_delegation_satisfied(request);

    // 2. Check durable record / post-dispatch readback FIRST so failed append never
    //    advances and lost ack requires readback before retry (even if a stale pass exists).
    match request.record_state {
        EffectRecordState::PreDispatchAppendFailed => {
            return EffectBoundaryDecision {
                action: EffectBoundaryAction::WithholdReconciliationPending,
                in_scope,
                in_delegation,
                deficiencies: vec!["PRE_DISPATCH_RECORD_APPEND_FAILED".to_string()],
                route_to_holder: None,
                route_to_intent_owner: None,
                reason: "failed durable record append before dispatch; do not advance".to_string(),
            };
        }
        EffectRecordState::PostDispatchAckLostAwaitingReadback => {
            return EffectBoundaryDecision {
                action: EffectBoundaryAction::RequireReadbackBeforeRetry,
                in_scope,
                in_delegation,
                deficiencies: vec!["POST_DISPATCH_ACK_LOST_READBACK_REQUIRED".to_string()],
                route_to_holder: None,
                route_to_intent_owner: None,
                reason: "lost acknowledgment after dispatch; require target readback before retry; stale pass cannot revive".to_string(),
            };
        }
        EffectRecordState::StaleRecord => {
            return EffectBoundaryDecision {
                action: EffectBoundaryAction::WithholdMissingOrStaleDependency,
                in_scope,
                in_delegation,
                deficiencies: vec!["DURABLE_RECORD_STALE".to_string()],
                route_to_holder: None,
                route_to_intent_owner: None,
                reason: "durable record is stale for this effect transition".to_string(),
            };
        }
        EffectRecordState::Recorded => {}
    }

    // 3. Cross `accepted_work × live_grant` 2×2 matrix.
    match (in_scope, in_delegation) {
        (false, false) => {
            let mut deficiencies: Vec<String> = request
                .accepted_work
                .violated_constraints(&request.requested_action, &request.target_paths)
                .into_iter()
                .map(|c| format!("OUT_OF_SCOPE:{c}"))
                .collect();
            deficiencies.push(format!("MISSING_DELEGATION:{}", request.requested_action));
            EffectBoundaryDecision {
                action: EffectBoundaryAction::WithholdBothScopeAndPermission,
                in_scope: false,
                in_delegation: false,
                deficiencies,
                route_to_holder: Some(request.required_holder.clone()),
                route_to_intent_owner: Some(request.accepted_work.intent_owner.clone()),
                reason: "requested work is outside accepted scope AND lacks live delegation; resolving one cannot satisfy the other".to_string(),
            }
        }
        (false, true) => {
            let deficiencies = request
                .accepted_work
                .violated_constraints(&request.requested_action, &request.target_paths)
                .into_iter()
                .map(|c| format!("OUT_OF_SCOPE:{c}"))
                .collect();
            EffectBoundaryDecision {
                action: EffectBoundaryAction::WithholdOutOfScopeWork,
                in_scope: false,
                in_delegation: true,
                deficiencies,
                route_to_holder: None,
                route_to_intent_owner: Some(request.accepted_work.intent_owner.clone()),
                reason: "withhold extra out-of-scope work; an unused live permission cannot enlarge the accepted request".to_string(),
            }
        }
        (true, false) => EffectBoundaryDecision {
            action: EffectBoundaryAction::RouteMissingPermissionToHolder,
            in_scope: true,
            in_delegation: false,
            deficiencies: vec![format!("MISSING_DELEGATION:{}", request.requested_action)],
            route_to_holder: Some(request.required_holder.clone()),
            route_to_intent_owner: None,
            reason: format!(
                "work is in accepted scope but lacks live permission '{}'; route missing permission to authorized holder '{}'",
                request.requested_action, request.required_holder
            ),
        },
        (true, true) => {
            let mut deficiencies = Vec::new();
            // Cross-check the verified ExecutionCheckpoint's claimed task assignee custody
            // against `request.actor` so an impostor actor can never execute another agent's task (#2588).
            let mut custody_io = CaptureBudget::new();
            match policy_owner(root, &mut custody_io).and_then(|owner| {
                crate::core::todo::capture_execution_custody_binding(
                    &owner.join(".decapod/data"),
                    &checkpoint.binding.task_id,
                    request.actor.trim(),
                )
            }) {
                Ok(custody) => {
                    if digest(&custody).ok().as_deref()
                        != Some(checkpoint.binding.task_custody_digest.as_str())
                    {
                        deficiencies.push("CHECKPOINT_ACTOR_CUSTODY_MISMATCH".to_string());
                    }
                }
                Err(_) => {
                    deficiencies.push("CHECKPOINT_ACTOR_CUSTODY_MISMATCH".to_string());
                }
            }
            // Cross-check the verified ExecutionCheckpoint's bound trajectory/plan state.
            match load_trajectory(root, run_id) {
                Ok(trajectory) => {
                    if trajectory.task_id.as_deref() != Some(checkpoint.binding.task_id.as_str()) {
                        deficiencies.push("CHECKPOINT_TASK_MISMATCH".to_string());
                    }
                    if trajectory.active_boundaries.is_empty() {
                        deficiencies.push("CHECKPOINT_ACTIVE_BOUNDARIES_EMPTY".to_string());
                    }
                    if !trajectory.repo_scope.is_empty() {
                        let mut normalized_repo_scope =
                            Vec::with_capacity(trajectory.repo_scope.len());
                        let mut scope_invalid = false;
                        for entry in &trajectory.repo_scope {
                            match normalize_governed_pattern(entry) {
                                Some(pat) => normalized_repo_scope.push(pat),
                                None => {
                                    scope_invalid = true;
                                    break;
                                }
                            }
                        }
                        if scope_invalid {
                            deficiencies.push("CHECKPOINT_REPO_SCOPE_INVALID".to_string());
                        } else {
                            let all_within_repo_scope = request.target_paths.iter().all(|p| {
                                normalize_governed_path(p).is_some_and(|norm_p| {
                                    normalized_repo_scope
                                        .iter()
                                        .any(|pat| governed_path_matches_pattern(&norm_p, pat))
                                })
                            });
                            if !all_within_repo_scope {
                                deficiencies.push("CHECKPOINT_REPO_SCOPE_VIOLATION".to_string());
                            }
                        }
                    }
                }
                Err(err) => {
                    deficiencies.push(format!("CHECKPOINT_TRAJECTORY_UNAVAILABLE:{err}"));
                }
            }
            match crate::plan_governance::load_plan(root) {
                Ok(Some(plan)) => {
                    if !plan.todo_ids.contains(&checkpoint.binding.task_id) {
                        deficiencies.push("CHECKPOINT_PLAN_TASK_MISMATCH".to_string());
                    }
                    let mut plan_forbidden =
                        Vec::with_capacity(plan.constraints.forbidden_paths.len());
                    let mut forbidden_invalid = false;
                    for entry in &plan.constraints.forbidden_paths {
                        match normalize_governed_pattern(entry) {
                            Some(pat) => plan_forbidden.push(pat),
                            None => {
                                forbidden_invalid = true;
                                break;
                            }
                        }
                    }
                    if forbidden_invalid {
                        deficiencies.push("CHECKPOINT_PLAN_FORBIDDEN_PATH_INVALID".to_string());
                    } else {
                        let hits_plan_forbidden = request.target_paths.iter().any(|p| {
                            normalize_governed_path(p).is_none_or(|norm_p| {
                                plan_forbidden
                                    .iter()
                                    .any(|pat| governed_path_matches_pattern(&norm_p, pat))
                            })
                        });
                        if hits_plan_forbidden {
                            deficiencies.push("CHECKPOINT_PLAN_FORBIDDEN_PATH".to_string());
                        }
                    }
                }
                _ => {
                    deficiencies.push("CHECKPOINT_PLAN_UNAVAILABLE".to_string());
                }
            }
            if !request.minimum_inputs_present {
                deficiencies.push("MINIMUM_INPUTS_MISSING".to_string());
            } else if !request.minimum_inputs_fresh {
                deficiencies.push("MINIMUM_INPUTS_STALE".to_string());
            }
            // Demonstrated Failed verdict NEVER allows regardless of policy_requires_independent_verdict.
            if request.independent_verdict
                == crate::core::governed_transition::ProofJudgment::Failed
            {
                deficiencies.push("INDEPENDENT_VERDICT_FAILED".to_string());
            } else if request.policy_requires_independent_verdict
                && request.independent_verdict
                    != crate::core::governed_transition::ProofJudgment::Proven
            {
                deficiencies.push(format!(
                    "INDEPENDENT_VERDICT_{}",
                    request.independent_verdict.as_str().to_ascii_uppercase()
                ));
            }
            if !deficiencies.is_empty() {
                return EffectBoundaryDecision {
                    action: EffectBoundaryAction::WithholdMissingOrStaleDependency,
                    in_scope: true,
                    in_delegation: true,
                    deficiencies,
                    route_to_holder: None,
                    route_to_intent_owner: None,
                    reason: "checkpoint binding, required inputs, or independent verdict failed at the effect boundary".to_string(),
                };
            }
            EffectBoundaryDecision {
                action: EffectBoundaryAction::Allow,
                in_scope: true,
                in_delegation: true,
                deficiencies: Vec::new(),
                route_to_holder: None,
                route_to_intent_owner: None,
                reason: "covered work satisfies every accepted constraint, checkpoint binding, live delegation, required inputs, independent verdict, and durable record".to_string(),
            }
        }
    }
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, DecapodError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            params![table],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

fn capture_policy(
    root: &Path,
    task_id: &str,
    required: &[String],
    io: &mut CaptureBudget,
) -> Result<(String, Vec<ExecutionApprovalBinding>), DecapodError> {
    // Use the same shared policy owner as task mutation, not the workspace's
    // disposable projection. Store resolution is Decapod-owned.
    let owner = policy_owner(root, io)?;
    let store = owner.join(".decapod/data");
    let mut material = BTreeMap::new();
    let mut config_text = None;
    let mut override_text = None;
    for (label, input_root, path) in [
        (
            "accepted_config",
            owner.as_path(),
            owner.join(".decapod/config.toml"),
        ),
        ("workspace_config", root, root.join(".decapod/config.toml")),
        (
            "policy_override",
            owner.as_path(),
            owner.join(".decapod/OVERRIDE.md"),
        ),
        ("riskmap", owner.as_path(), store.join("RISKMAP.json")),
        (
            "external_actions",
            owner.as_path(),
            owner.join(".decapod/EXTERNAL_ACTIONS.json"),
        ),
    ] {
        let bytes = read_policy_input(input_root, &path, io)?;
        material.insert(
            label,
            bytes
                .as_ref()
                .map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes)))
                .unwrap_or_else(|| "absent".into()),
        );
        if matches!(label, "accepted_config" | "policy_override") {
            let text = bytes
                .map(String::from_utf8)
                .transpose()
                .map_err(|_| blocked("EXECUTION_POLICY_INVALID", "policy input is not UTF-8"))?;
            if label == "accepted_config" {
                config_text = text;
            } else {
                override_text = text;
            }
        }
    }
    let db = crate::plugins::policy::policy_db_path(&store);
    let mut zones = Vec::<(String, String, i64)>::new();
    let mut trust = Vec::<(String, String, String)>::new();
    let mut approvals = Vec::new();
    let mut ids = required.to_vec();
    if ids.iter().any(|id| {
        id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }) {
        return Err(blocked(
            "EXECUTION_APPROVAL_INVALID",
            "approval reference must be a bounded identifier",
        ));
    }
    ids.sort();
    ids.dedup();
    if ids.len() > 64 {
        return Err(blocked(
            "EXECUTION_APPROVAL_LIMIT",
            "too many required approvals",
        ));
    }
    if db.exists() {
        let conn = crate::core::db::db_connect_for_validate(&db.to_string_lossy())?;
        ids.extend(crate::plugins::policy::continuation_policy_on_conn(
            &conn,
            &crate::current_agent_id(),
            RESUME_OPERATION,
            task_id,
            config_text.as_deref(),
            override_text.as_deref(),
        )?);
        ids.sort();
        ids.dedup();
        if ids.len() > 64 {
            return Err(blocked(
                "EXECUTION_APPROVAL_LIMIT",
                "too many required approvals",
            ));
        }
        if table_exists(&conn, "risk_zones")? {
            let mut statement = conn.prepare("SELECT substr(zone_name,1,513), substr(required_trust_level,1,513), requires_approval FROM risk_zones ORDER BY zone_name LIMIT 10001")?;
            for row in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))? {
                zones.push(row?);
                if zones.len() > 10000 {
                    return Err(blocked(
                        "EXECUTION_POLICY_LIMIT",
                        "policy inventory exceeds bound",
                    ));
                }
            }
            if zones
                .iter()
                .any(|(zone, trust, _)| zone.len() > 512 || trust.len() > 512)
            {
                return Err(blocked(
                    "EXECUTION_POLICY_LIMIT",
                    "policy field exceeds bound",
                ));
            }
        }
        if table_exists(&conn, "agents")? {
            // Heartbeat/presence metadata is not approval authority.
            let mut statement = conn.prepare("SELECT substr(agent_id,1,513), substr(trust_level,1,513), substr(trust_granted_by,1,513) FROM agents ORDER BY agent_id LIMIT 10001")?;
            for row in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))? {
                trust.push(row?);
                if trust.len() > 10000 {
                    return Err(blocked(
                        "EXECUTION_POLICY_LIMIT",
                        "trust inventory exceeds bound",
                    ));
                }
            }
            if trust.iter().any(|(actor, level, issuer)| {
                actor.len() > 512 || level.len() > 512 || issuer.len() > 512
            }) {
                return Err(blocked(
                    "EXECUTION_POLICY_LIMIT",
                    "trust field exceeds bound",
                ));
            }
        }
        if !ids.is_empty() && !table_exists(&conn, "approvals")? {
            return Err(blocked(
                "EXECUTION_APPROVAL_MISSING",
                "required approval authority is unavailable",
            ));
        }
        for id in ids {
            let record = conn.query_row(
                "SELECT substr(action_fingerprint,1,1025), substr(actor,1,1025), substr(ts,1,1025), substr(scope,1,1025), substr(expires_at,1,1025) FROM approvals WHERE approval_id=?1",
                params![id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?))
            ).optional()?.ok_or_else(|| blocked("EXECUTION_APPROVAL_MISSING", "required approval was revoked or is absent"))?;
            if [&record.0, &record.1, &record.2, &record.3]
                .iter()
                .any(|value| value.len() > 1024)
                || record.4.as_ref().is_some_and(|value| value.len() > 1024)
            {
                return Err(blocked(
                    "EXECUTION_POLICY_LIMIT",
                    "approval field exceeds bound",
                ));
            }
            let action = crate::plugins::policy::continuation_approval_action(
                RESUME_OPERATION,
                task_id,
                &record.3,
                &record.0,
            );
            if action.is_none() || record.1.trim().is_empty() {
                return Err(blocked(
                    "EXECUTION_APPROVAL_SCOPE",
                    "required approval must apply to trajectory.resume for this task in global scope with an identified issuer",
                ));
            }
            if !approval_live(record.4.as_deref()) {
                return Err(blocked(
                    "EXECUTION_APPROVAL_EXPIRED",
                    "required resume approval has expired",
                ));
            }
            approvals.push(ExecutionApprovalBinding {
                approval_id: id,
                record_digest: digest(&record)?,
            });
        }
    } else if !ids.is_empty() {
        return Err(blocked(
            "EXECUTION_APPROVAL_MISSING",
            "required policy datastore is unavailable",
        ));
    }
    Ok((digest(&(material, zones, trust))?, approvals))
}

fn read_policy_input(
    root: &Path,
    path: &Path,
    io: &mut CaptureBudget,
) -> Result<Option<Vec<u8>>, DecapodError> {
    let reader = crate::core::validation_epoch::input::BoundedEpochInput::new(root)?;
    let mut file = match reader.open_regular(path) {
        Ok(file) => file,
        Err(DecapodError::IoError(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 16384];
    loop {
        io.checkpoint()?;
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        if bytes.len() + length > 1024 * 1024 {
            return Err(blocked(
                "EXECUTION_POLICY_LIMIT",
                "policy input exceeds 1 MiB",
            ));
        }
        bytes.extend_from_slice(&buffer[..length]);
    }
    Ok(Some(bytes))
}

fn approval_live(expiry: Option<&str>) -> bool {
    crate::plugins::policy::approval_expiry_is_live(expiry)
}

fn git_path(root: &Path, bytes: Vec<u8>) -> Result<PathBuf, DecapodError> {
    let value = std::str::from_utf8(&bytes)
        .map_err(|_| {
            blocked(
                "EXECUTION_POLICY_ROOT",
                "Git returned a non-UTF-8 authority path",
            )
        })?
        .trim();
    if value.is_empty() {
        return Err(blocked(
            "EXECUTION_POLICY_ROOT",
            "Git authority path is empty",
        ));
    }
    let path = Path::new(value);
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    })
}

fn policy_owner(root: &Path, io: &mut CaptureBudget) -> Result<PathBuf, DecapodError> {
    if let Some(host) = crate::core::workspace::host_repo_from_canonical_workspace(root) {
        return Ok(host);
    }
    // Equivalent owner resolution to find_governance_root, with the same
    // sanitized, bounded Git adapter that captures the execution source.
    let common = git_path(root, io.git(root, &["rev-parse", "--git-common-dir"])?)?;
    let common = fs::canonicalize(common)?;
    if common.file_name().is_some_and(|name| name == ".git") {
        return common
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| blocked("EXECUTION_POLICY_ROOT", "Git authority root has no parent"));
    }
    Ok(common)
}

fn reject_grafts(root: &Path, io: &mut CaptureBudget) -> Result<(), DecapodError> {
    let grafts = git_path(
        root,
        io.git(root, &["rev-parse", "--git-path", "info/grafts"])?,
    )?;
    if grafts.exists() && fs::metadata(grafts)?.len() != 0 {
        return Err(blocked(
            "EXECUTION_HISTORY_CHANGED",
            "Git grafts cannot establish checkpoint ancestry",
        ));
    }
    Ok(())
}

struct CaptureBudget {
    deadline: Instant,
    remaining_bytes: u64,
}
impl CaptureBudget {
    fn new() -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(60),
            remaining_bytes: 1024 * 1024 * 1024,
        }
    }
}
impl CaptureIo for CaptureBudget {
    fn checkpoint(&mut self) -> io::Result<()> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::other("execution capture deadline exceeded"));
        }
        Ok(())
    }
    fn file_digest(&mut self, path: &Path) -> io::Result<String> {
        self.checkpoint()?;
        if !fs::symlink_metadata(path)?.is_file() {
            return Err(io::Error::other("execution material is not a regular file"));
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("execution material is not a regular file"));
        }
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            self.checkpoint()?;
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            self.remaining_bytes = self
                .remaining_bytes
                .checked_sub(n as u64)
                .ok_or_else(|| io::Error::other("execution capture byte budget exceeded"))?;
            hash.update(&buffer[..n]);
        }
        Ok(format!("sha256:{:x}", hash.finalize()))
    }
    fn git(&mut self, root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
        self.checkpoint()?;
        let result = Command::new("git")
            .arg("--no-optional-locks")
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "protocol.allow=never",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
            ])
            .args(args)
            .current_dir(root)
            .env_clear()
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_PROTOCOL_FROM_USER", "0")
            .bounded_capture(
                ProcessLimits {
                    timeout: self.deadline.saturating_duration_since(Instant::now()),
                    max_output_bytes: 16 * 1024 * 1024,
                },
                &Cancellation::default(),
            )?;
        if result.termination != Termination::Exited || !result.output.status.success() {
            return Err(io::Error::other(
                "bounded execution material Git query failed",
            ));
        }
        self.checkpoint()?;
        Ok(result.output.stdout)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/core/execution_checkpoint_tests.rs"]
mod tests;
