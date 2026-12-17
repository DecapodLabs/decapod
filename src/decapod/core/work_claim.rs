//! Governed work-claim projection for the legacy TODO store.
//!
//! A work claim is the bounded-custody view of a TODO.  The TODO database and
//! event log remain the source of truth for lifecycle and ownership; this
//! projection gives trajectory-aware consumers a stable shape without adding
//! a second store.  Trajectory and workspace ownership stay optional until
//! the corresponding run/branch binding is available.

use crate::core::fleet_coord::DependencyReadiness;
use crate::core::todo::{Task, WorkClaimVerification};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkClaimStatus {
    Claimed,
    Active,
    Blocked,
    Complete,
    Abandoned,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkClaimValidationStatus {
    Passed,
    Stale,
    Failed,
    Pending,
    Missing,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkClaim {
    /// Stable projection identity. It is derived from the source TODO ID.
    pub claim_id: String,
    /// The TODO that is being projected; no TODO data is copied into another store.
    pub source_todo_id: String,
    /// Stable local intent anchor for the legacy TODO.
    pub intent_id: String,
    /// Set only when a trajectory explicitly binds this TODO.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trajectory_id: Option<String>,
    /// Reserved for the trajectory loop binding; retries must create a new attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_id: Option<String>,
    pub attempt: u32,
    /// The compatibility value in attempt is not a measured attempt.
    #[serde(default)]
    pub attempt_known: bool,
    #[serde(default)]
    pub task_revision: Option<i64>,
    #[serde(default)]
    pub lease_generation: Option<u32>,
    #[serde(default)]
    pub lease_lifecycle: Option<crate::core::fleet_coord::LeaseLifecycle>,
    #[serde(default)]
    pub verification_details: Option<VerificationDetails>,
    pub scope: String,
    pub paths: Vec<String>,
    /// Workspace owns these fields; TODO does not infer them from task text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub agent: Option<String>,
    pub status: WorkClaimStatus,
    /// References are proof outputs, not proof-plan names.
    pub proof_refs: Vec<String>,
    pub validation_status: WorkClaimValidationStatus,
    /// Typed prerequisite and proof compatibility gate from the TODO graph.
    #[serde(default = "unobserved_dependencies")]
    pub dependency_readiness: DependencyReadiness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
    /// Exclusive-claim lease expiry (epoch-Z). Absent on legacy assignments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<String>,
    /// Derived lease classification for fleet coordination consumers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Convert the existing TODO lifecycle and verification record into a claim.
///
/// This mapping is intentionally pure and deterministic. It is the migration
/// contract for existing TODOs and can later be replaced by a persisted claim
/// record without changing the consumer-facing shape.
pub fn from_todo(
    task: &Task,
    verification: &WorkClaimVerification,
    trajectory_id: Option<String>,
) -> WorkClaim {
    from_todo_with_lease(task, verification, trajectory_id, None, None)
}

/// Like [`from_todo`], with optional lease fields for fleet coordination.
pub fn from_todo_with_lease(
    task: &Task,
    verification: &WorkClaimVerification,
    trajectory_id: Option<String>,
    lease_expires_at: Option<String>,
    now_ts: Option<&str>,
) -> WorkClaim {
    let validation_status = validation_status(crate::core::todo::effective_verification_status(
        verification.last_verified_status.as_deref(),
        verification.verification_artifacts.as_ref(),
        &task.id,
        task.revision,
    ));
    let status = match task.status.as_str() {
        "archived" => WorkClaimStatus::Abandoned,
        "done" | "completed" if validation_status == WorkClaimValidationStatus::Passed => {
            WorkClaimStatus::Complete
        }
        "done" | "completed" | "blocked" => WorkClaimStatus::Blocked,
        _ if validation_status == WorkClaimValidationStatus::Failed => WorkClaimStatus::Blocked,
        "open" | "pending" | "in_progress" if task.assigned_to.is_empty() => {
            WorkClaimStatus::Claimed
        }
        "open" | "pending" | "in_progress" => WorkClaimStatus::Active,
        _ => WorkClaimStatus::Unknown,
    };

    let paths = if task.dir_path.trim().is_empty() {
        Vec::new()
    } else {
        crate::core::fleet_coord::claim_paths(&task.scope, &task.dir_path)
    };

    let lease_expires_at = lease_expires_at.filter(|_| !task.assigned_to.is_empty());
    let lease_state = now_ts.map(|now| {
        match crate::core::fleet_coord::lease_state(lease_expires_at.as_deref(), now) {
            crate::core::fleet_coord::LeaseState::Active => "active".to_string(),
            crate::core::fleet_coord::LeaseState::Expired => "expired".to_string(),
            crate::core::fleet_coord::LeaseState::Unspecified => "unspecified".to_string(),
        }
    });

    WorkClaim {
        claim_id: format!("todo:{}", task.id),
        source_todo_id: task.id.clone(),
        intent_id: format!("intent:todo:{}", task.id),
        trajectory_id,
        loop_id: None,
        attempt: 1,
        attempt_known: false,
        task_revision: Some(task.revision),
        lease_generation: None,
        lease_lifecycle: None,
        verification_details: details(task, verification.verification_artifacts.as_ref()),
        scope: if task.scope.trim().is_empty() {
            "repo".to_string()
        } else {
            task.scope.clone()
        },
        paths,
        branch: None,
        worktree: None,
        agent: (!task.assigned_to.is_empty()).then(|| task.assigned_to.clone()),
        status,
        proof_refs: proof_refs(&task.id, verification.verification_artifacts.as_ref()),
        validation_status,
        dependency_readiness: unobserved_dependencies(),
        external_ref: (!task.r#ref.is_empty()).then(|| task.r#ref.clone()),
        lease_expires_at,
        lease_state,
        created_at: task.created_at.clone(),
        updated_at: task.updated_at.clone(),
    }
}

pub fn apply_dependency_readiness(
    claim: &mut WorkClaim,
    dependency_readiness: DependencyReadiness,
) {
    if !dependency_readiness.is_ready() && claim.status != WorkClaimStatus::Abandoned {
        claim.status = WorkClaimStatus::Blocked;
    }
    claim.dependency_readiness = dependency_readiness;
}

fn validation_status(status: Option<&str>) -> WorkClaimValidationStatus {
    match status.map(|value| value.to_ascii_lowercase()).as_deref() {
        Some("pass" | "passed" | "verified") => WorkClaimValidationStatus::Passed,
        Some("fail" | "failed") => WorkClaimValidationStatus::Failed,
        Some("stale") => WorkClaimValidationStatus::Stale,
        Some("claimed" | "pending") => WorkClaimValidationStatus::Pending,
        Some(_) => WorkClaimValidationStatus::Unknown,
        None => WorkClaimValidationStatus::Missing,
    }
}

fn unobserved_dependencies() -> DependencyReadiness {
    DependencyReadiness {
        state: crate::core::fleet_coord::DependencyReadinessState::Unobserved,
        ..Default::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationDetails {
    pub task_revision: Option<i64>,
    pub binding: String,
    pub rows: Vec<RecordedResult>,
    pub truncated: bool,
    pub malformed_rows: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordedResult {
    pub run_id: Option<String>,
    pub gate: String,
    pub input_digest: Option<String>,
    pub output_hash: String,
    pub outcome: Option<bool>,
    pub conflicting: bool,
}

fn identifier(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
        })
        .map(String::from)
}

fn digest(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let hex = s.strip_prefix("sha256:")?;
    (hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then(|| s.to_string())
}

fn details(task: &Task, value: Option<&Value>) -> Option<VerificationDetails> {
    let artifact = value?;
    let rows = artifact.get("proof_plan_results")?;
    let revision = artifact["task_revision"].as_i64().filter(|r| *r >= 0);
    let binding = match (artifact["task_id"].as_str(), revision) {
        (Some(id), _) if id != task.id => "wrong_task",
        (Some(_), Some(r)) if r == task.revision => "matching",
        (Some(_), Some(_)) => "stale",
        _ => "unknown",
    };
    let mut result = VerificationDetails {
        task_revision: revision,
        binding: binding.into(),
        rows: Vec::new(),
        truncated: false,
        malformed_rows: 0,
    };
    let Some(rows) = rows.as_array() else {
        result.malformed_rows = 1;
        return Some(result);
    };
    // Cap response rows and bytes. The legacy reference index still processes every row.
    // Keep only the first 32 in canonical order, checking conflicts across the full input.
    // Ordered run ID first, so only runs still represented by a retained
    // row need a conflict bit. Earlier evictions cannot re-enter the prefix.
    let mut conflicts = std::collections::BTreeSet::new();
    for row in rows {
        let (Some(gate), Some(output_hash)) =
            (identifier(&row["proof_gate"]), digest(&row["output_hash"]))
        else {
            result.malformed_rows += 1;
            continue;
        };
        let run_id = identifier(&row["run_id"]);
        let input_digest = digest(&row["input_digest"]);
        let outcome = match row["status"].as_str() {
            Some("pass") => Some(true),
            Some("fail") => Some(false),
            _ => None,
        };
        if (row.get("input_digest").is_some() && input_digest.is_none())
            || (row.get("run_id").is_some() && run_id.is_none())
            || (row.get("status").is_some() && outcome.is_none())
        {
            result.malformed_rows += 1;
        }
        let entry = RecordedResult {
            run_id,
            gate,
            input_digest,
            output_hash,
            outcome,
            conflicting: false,
        };
        if let Some(run) = &entry.run_id {
            if result.rows.contains(&entry) {
                continue;
            }
            if result.rows.iter().any(|r| r.run_id.as_ref() == Some(run)) {
                conflicts.insert(run.clone());
            }
        }
        let index = result.rows.partition_point(|other| other < &entry);
        result.rows.insert(index, entry);
        if result.rows.len() > 32 {
            let removed = result.rows.pop().expect("over bound");
            if let Some(id) = removed.run_id
                && !result.rows.iter().any(|r| r.run_id.as_ref() == Some(&id))
            {
                conflicts.remove(&id);
            }
            result.truncated = true;
        }
    }
    for row in &mut result.rows {
        row.conflicting = row.run_id.as_ref().is_some_and(|id| conflicts.contains(id));
    }
    Some(result)
}

pub(crate) fn proof_refs(todo_id: &str, artifacts: Option<&Value>) -> Vec<String> {
    let Some(object) = artifacts.and_then(Value::as_object) else {
        return Vec::new();
    };

    let mut refs = Vec::new();
    if let Some(results) = object.get("proof_plan_results").and_then(Value::as_array) {
        for result in results {
            let Some(result) = result.as_object() else {
                continue;
            };
            let Some(gate) = result.get("proof_gate").and_then(Value::as_str) else {
                continue;
            };
            let Some(hash) = result.get("output_hash").and_then(Value::as_str) else {
                continue;
            };
            refs.push(format!("proof:{todo_id}:{gate}:{hash}"));
        }
    }
    if let Some(artifacts) = object.get("file_artifacts").and_then(Value::as_array) {
        for artifact in artifacts {
            let Some(artifact) = artifact.as_object() else {
                continue;
            };
            let Some(path) = artifact.get("path").and_then(Value::as_str) else {
                continue;
            };
            let Some(hash) = artifact.get("hash").and_then(Value::as_str) else {
                continue;
            };
            refs.push(format!("artifact:{path}:{hash}"));
        }
    }
    refs.sort();
    refs.dedup();
    refs
}
#[cfg(test)]
#[path = "../../../tests/unit/core/work_claim_tests.rs"]
mod tests;
