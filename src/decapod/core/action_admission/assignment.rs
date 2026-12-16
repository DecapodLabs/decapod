//! Optional, single-use instruction evidence. The verified signature only
//! narrows an operation that independently passes normal action admission.
use super::{
    ActionAdmissionRequest, ActionClass, BoundaryPolicy, DecapodError, KernelCustodyContext,
    PersistedAdmissionRecord,
};
use crate::core::repository_profile::transition_approval::{
    AssignmentSignature, verify_assignment_signature,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const DOMAIN: &str = "decapod.action-assignment.v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedAssignment {
    assignment_id: String,
    base_commit: String,
    instruction_ref: String,
    instruction_version: i64,
    approval: serde_json::Value,
}

// Keep the RPC and legacy admission shape intact. Only the private durable
// record carries the signed envelope, never the caller's instruction text.
#[derive(Serialize, Deserialize)]
pub(super) struct StoredAdmission {
    #[serde(flatten)]
    pub admission: PersistedAdmissionRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<BoundAssignment>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BoundAssignment {
    signed: SignedAssignment,
    pub(super) reference: AssignmentRef,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AssignmentRef {
    schema_version: String,
    transition_id: String,
    instruction_digest: String,
    instruction_version: i64,
    base_commit: String,
    #[serde(flatten)]
    signature: AssignmentSignature,
}

fn invalid() -> DecapodError {
    DecapodError::ValidationError("ACTION_ASSIGNMENT_INVALID: expected a live repository signature over this exact task, instruction, agent and single write".into())
}

impl SignedAssignment {
    pub(super) fn bind(
        &self,
        ctx: &KernelCustodyContext,
        policy: &BoundaryPolicy,
        request: &ActionAdmissionRequest,
        targets: &[String],
    ) -> Result<BoundAssignment, DecapodError> {
        let task = ctx
            .task_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(invalid)?;
        let revision = policy
            .accepted_obligation_revision
            .strip_prefix("task-rev:")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(invalid)?;
        let [resource] = targets else {
            return Err(invalid());
        };
        if request.action_class != ActionClass::WorkspaceWrite
            || request.principal_id != policy.active_principal_id
            || request.org_id != policy.org_id
            || request.repo_id != policy.repo_id
            || policy.org_id == "local"
            || policy.custody_revoked
            || request.obligation_revision != policy.accepted_obligation_revision
            || request.custody_generation != policy.active_custody_generation
            || self.instruction_version <= 0
            || !matches!(self.base_commit.len(), 40 | 64)
            || !self
                .base_commit
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || [&self.assignment_id, &self.instruction_ref]
                .iter()
                .any(|s| {
                    s.is_empty()
                        || s.len() > 256
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
                })
            || resource.is_empty()
            || resource.starts_with('/')
            || resource.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(invalid());
        }
        let instruction_digest = format!(
            "sha256:{:x}",
            Sha256::digest(request.stated_purpose.as_bytes())
        );
        let subject = serde_json::to_vec(&(
            DOMAIN,
            &self.assignment_id,
            &policy.org_id,
            &policy.repo_id,
            &self.base_commit,
            task,
            revision,
            &policy.active_principal_id,
            request.action_class.as_str(),
            resource,
            &self.instruction_ref,
            self.instruction_version,
            &instruction_digest,
        ))
        .map_err(|_| invalid())?;
        let transition_id = format!("{:x}", Sha256::digest(subject));
        // operation_id is already committed by the admission and causal
        // witness digests, so historical v1 hashes remain byte-for-byte stable.
        if request.operation_id != format!("assignment-{transition_id}") {
            return Err(invalid());
        }
        let signature = verify_assignment_signature(
            &ctx.project_root,
            &self.base_commit,
            &serde_json::to_vec(&self.approval).map_err(|_| invalid())?,
            &transition_id,
            i64::try_from(ctx.now_epoch).map_err(|_| invalid())?,
        )
        .ok_or_else(invalid)?;
        Ok(BoundAssignment {
            signed: self.clone(),
            reference: AssignmentRef {
                schema_version: DOMAIN.into(),
                transition_id,
                instruction_digest,
                instruction_version: self.instruction_version,
                base_commit: self.base_commit.clone(),
                signature,
            },
        })
    }
}

impl BoundAssignment {
    pub(super) fn replay_key(&self, policy: &BoundaryPolicy) -> Result<String, DecapodError> {
        let scope = serde_json::to_vec(&(
            DOMAIN,
            &policy.org_id,
            &policy.repo_id,
            &self.signed.assignment_id,
        ))
        .map_err(|_| invalid())?;
        Ok(format!("assigned-action:{:x}", Sha256::digest(scope)))
    }

    pub(super) fn check_execution(
        &self,
        ctx: &KernelCustodyContext,
        policy: &BoundaryPolicy,
        request: &ActionAdmissionRequest,
        record: &PersistedAdmissionRecord,
    ) -> Result<(), DecapodError> {
        if record.task_id != ctx.task_id
            || request.operation_id != record.operation_id
            || record.obligation_revision != policy.accepted_obligation_revision
            || self
                .signed
                .bind(ctx, policy, request, &record.canonical_targets)?
                .reference
                != self.reference
        {
            return Err(invalid());
        }
        Ok(())
    }
}
