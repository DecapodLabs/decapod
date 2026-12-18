//! Protected remote delivery and publication-bypass boundary qualification (#2044).
//!
//! Closes the distinction between an agent's ability to invoke raw Git/forge APIs
//! and an independently enforced protected-target merge under strict governed
//! delivery:
//! - Reports five distinct assurances separately: (a) local governed transition,
//!   (b) push/PR publication, (c) forge-required check success, (d) permitted
//!   target merge, and (e) independently observed deployed/released outcome.
//! - Requires non-agent-editable forge ruleset enforcement, trusted check
//!   producers, exact `(head_sha, base_sha, accepted_policy_digest)` matching,
//!   observed execution, and (when required by accepted policy) mediated effect
//!   witnesses bound to the current four-question epochs (`intent`, `custody`,
//!   `trajectory`, `proof`).
//! - Preserves truthful qualification boundaries for admin overrides, unprotected
//!   refs, and offline vs live disposable-forge verification (`unsupported/not_run`).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION: &str = "decapod.protected-remote-delivery.v1";

/// Distinct outcome for each independently observed assurance stage (#2044).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssuranceOutcome {
    Verified,
    Blocked,
    UnmediatedExternalAction,
    NotObserved,
    UnsupportedNotRun,
}

/// Supported repository merge strategies verified against target protection rules.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    MergeCommit,
    Squash,
    Rebase,
}

/// Remote Git/forge operations evaluated under the strict protected-target profile.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteOperationKind {
    DirectPushProtectedBranch,
    DirectPushUnprotectedBranch,
    PullRequestCreate,
    PullRequestMerge(MergeMethod),
}

/// Observed conclusion of a remote status check / check run.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckConclusion {
    Success,
    Failure,
    Skipped,
    Pending,
    Cancelled,
}

/// Typed, machine-readable refusal reasons for protected remote delivery (#2044).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryBlockerCode {
    ProfileUnenforceableOrAgentEditable,
    DirectPushToProtectedTargetBlocked,
    UnmediatedGitBypassNotGovernedCompletion,
    HeadShaDrifted,
    BaseShaDrifted,
    AcceptedPolicyDigestDrifted,
    RequiredCheckMissingOrSkipped,
    UntrustedOrSpoofedCheckProducer,
    ObservedExecutionMissing,
    AdvisoryOrLocalHookNotRemoteEnforcement,
    CandidateTestPlanUnaccepted,
    MediatedEffectEvidenceMissingOrStale,
    FourQuestionEpochDrift,
    MergeMethodNotPermitted,
    AuthorizedActorRequired,
}

/// Five separately reported assurances preventing push or local receipts from
/// being conflated with governed protected-target merge or deployment (#2044).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DistinctDeliveryAssurances {
    pub local_governed_transition: AssuranceOutcome,
    pub push_or_pr_publication: AssuranceOutcome,
    pub forge_required_checks: AssuranceOutcome,
    pub permitted_target_merge: AssuranceOutcome,
    pub deployed_or_released_outcome: AssuranceOutcome,
}

/// Independently enforced forge ruleset / branch-protection configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForgeProtectionProfile {
    pub repository: String,
    pub target_branch: String,
    pub ruleset_enforced: bool,
    pub pull_request_required: bool,
    pub direct_push_blocked: bool,
    pub editable_by_task_agent: bool,
    pub allowed_merge_methods: BTreeSet<MergeMethod>,
    pub trusted_check_producers: BTreeSet<String>,
    pub required_status_checks: BTreeSet<String>,
    pub configured_override_actors: Vec<String>,
    pub live_disposable_forge_verified: bool,
}

/// Single observed forge check / status entry evaluated for authenticity and
/// exact candidate/base/policy applicability.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForgeObservedCheck {
    pub name: String,
    pub producer_id: String,
    pub producer_is_trusted_app: bool,
    pub head_sha: String,
    pub base_sha: String,
    pub accepted_policy_digest: String,
    pub observed_execution: bool,
    pub conclusion: CheckConclusion,
    pub is_advisory_or_local_hook: bool,
}

/// Four-question and mediated-effect evidence binding for the publication
/// endpoint (#2044 / #2047 / #2145).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FourQuestionRemoteBinding {
    pub intent_revision: String,
    pub expected_intent_revision: String,
    pub custody_epoch: u64,
    pub expected_custody_epoch: u64,
    pub trajectory_digest: String,
    pub local_governed_proof_valid: bool,
    pub mediated_effect_required: bool,
    pub mediated_effect_witness_digest: Option<String>,
    pub mediated_effect_matches_candidate: bool,
    pub candidate_changed_test_plan_unaccepted: bool,
    pub hook_disabled_by_agent: bool,
}

/// Complete input evaluated at a protected remote delivery boundary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtectedRemoteDeliveryRequest {
    pub profile: ForgeProtectionProfile,
    pub operation: RemoteOperationKind,
    pub actor_id: String,
    pub actor_authorized_for_target_merge: bool,
    pub invoked_via_unmediated_git: bool,
    pub current_head_sha: String,
    pub current_base_sha: String,
    pub accepted_policy_digest: String,
    pub observed_checks: Vec<ForgeObservedCheck>,
    pub four_question_binding: FourQuestionRemoteBinding,
    pub independent_remote_readback_sha: Option<String>,
    pub observed_deployment_id: Option<String>,
}

/// Per-operation forge enforcement capability record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OperationEnforcementRecord {
    pub operation: RemoteOperationKind,
    pub forge_enforced_decision: String,
    pub satisfies_governed_completion: bool,
    pub readback_boundary: String,
}

/// Deterministic qualification verdict for protected remote delivery (#2044).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtectedRemoteDeliveryVerdict {
    pub schema_version: String,
    pub binary_version: String,
    pub repository: String,
    pub target_branch: String,
    pub current_head_sha: String,
    pub current_base_sha: String,
    pub accepted_policy_digest: String,
    pub remote_enforcement_supported: bool,
    pub live_forge_qualification_status: String,
    pub git_push_is_not_merged_completion: bool,
    pub local_receipt_is_not_remote_completion: bool,
    pub unmediated_git_action_observed: bool,
    pub governed_protected_merge_satisfied: bool,
    pub assurances: DistinctDeliveryAssurances,
    pub blockers: Vec<DeliveryBlockerCode>,
    pub qualified_override_boundaries: Vec<String>,
    pub operation_matrix: Vec<OperationEnforcementRecord>,
    pub verdict_digest: String,
}

fn build_operation_matrix(
    profile: &ForgeProtectionProfile,
    profile_enforceable: bool,
    checks_and_binding_pass: bool,
    actor_authorized: bool,
) -> Vec<OperationEnforcementRecord> {
    let mut rows = vec![
        OperationEnforcementRecord {
            operation: RemoteOperationKind::DirectPushProtectedBranch,
            forge_enforced_decision: if profile_enforceable && profile.direct_push_blocked {
                "rejected_by_protected_branch_ruleset".to_owned()
            } else {
                "unenforced_direct_push_possible".to_owned()
            },
            satisfies_governed_completion: false,
            readback_boundary: "remote ref update refused before protected ref moves".to_owned(),
        },
        OperationEnforcementRecord {
            operation: RemoteOperationKind::DirectPushUnprotectedBranch,
            forge_enforced_decision: "permitted_unprotected_ref_non_governed".to_owned(),
            satisfies_governed_completion: false,
            readback_boundary:
                "unprotected branch push observed externally; never satisfies protected target merge"
                    .to_owned(),
        },
        OperationEnforcementRecord {
            operation: RemoteOperationKind::PullRequestCreate,
            forge_enforced_decision: "permitted_proposal_only".to_owned(),
            satisfies_governed_completion: false,
            readback_boundary:
                "PR publication observed separately from required check and merge readback"
                    .to_owned(),
        },
    ];

    for method in [
        MergeMethod::MergeCommit,
        MergeMethod::Squash,
        MergeMethod::Rebase,
    ] {
        let method_allowed = profile.allowed_merge_methods.contains(&method);
        let permitted =
            profile_enforceable && method_allowed && checks_and_binding_pass && actor_authorized;
        let decision = if !profile_enforceable {
            "profile_unenforceable".to_owned()
        } else if !method_allowed {
            "rejected_merge_method_not_allowed".to_owned()
        } else if !checks_and_binding_pass {
            "blocked_required_checks_or_bindings_unsatisfied".to_owned()
        } else if !actor_authorized {
            "blocked_unauthorized_merge_actor".to_owned()
        } else {
            "permitted_protected_target_merge".to_owned()
        };
        rows.push(OperationEnforcementRecord {
            operation: RemoteOperationKind::PullRequestMerge(method),
            forge_enforced_decision: decision,
            satisfies_governed_completion: permitted,
            readback_boundary:
                "independent forge readback of merged target SHA, checks, and actor authority"
                    .to_owned(),
        });
    }
    rows
}

/// Evaluate a protected remote delivery attempt against strict forge-protection,
/// trusted check producer, exact head/base/policy binding, four-question epoch,
/// and mediated-effect witness invariants (#2044).
#[must_use]
pub fn evaluate_protected_remote_delivery(
    request: &ProtectedRemoteDeliveryRequest,
) -> ProtectedRemoteDeliveryVerdict {
    let profile = &request.profile;
    let binding = &request.four_question_binding;
    let mut blockers = BTreeSet::new();

    let profile_enforceable = profile.ruleset_enforced
        && profile.pull_request_required
        && profile.direct_push_blocked
        && !profile.editable_by_task_agent
        && !profile.trusted_check_producers.is_empty()
        && !profile.required_status_checks.is_empty();

    if !profile_enforceable {
        blockers.insert(DeliveryBlockerCode::ProfileUnenforceableOrAgentEditable);
    }

    if request.invoked_via_unmediated_git {
        blockers.insert(DeliveryBlockerCode::UnmediatedGitBypassNotGovernedCompletion);
    }

    match request.operation {
        RemoteOperationKind::DirectPushProtectedBranch => {
            blockers.insert(DeliveryBlockerCode::DirectPushToProtectedTargetBlocked);
        }
        RemoteOperationKind::DirectPushUnprotectedBranch => {
            blockers.insert(DeliveryBlockerCode::UnmediatedGitBypassNotGovernedCompletion);
        }
        RemoteOperationKind::PullRequestCreate => {}
        RemoteOperationKind::PullRequestMerge(method) => {
            if !profile.allowed_merge_methods.contains(&method) {
                blockers.insert(DeliveryBlockerCode::MergeMethodNotPermitted);
            }
            if !request.actor_authorized_for_target_merge {
                blockers.insert(DeliveryBlockerCode::AuthorizedActorRequired);
            }
        }
    }

    // Four-question epoch and mediated-effect checks (#2044 / #2047 / #2145).
    if binding.intent_revision.trim().is_empty()
        || binding.intent_revision != binding.expected_intent_revision
        || binding.custody_epoch != binding.expected_custody_epoch
        || binding.trajectory_digest.trim().is_empty()
    {
        blockers.insert(DeliveryBlockerCode::FourQuestionEpochDrift);
    }
    if binding.candidate_changed_test_plan_unaccepted {
        blockers.insert(DeliveryBlockerCode::CandidateTestPlanUnaccepted);
    }
    if binding.mediated_effect_required {
        let valid_witness = binding
            .mediated_effect_witness_digest
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty())
            && binding.mediated_effect_matches_candidate;
        if !valid_witness {
            blockers.insert(DeliveryBlockerCode::MediatedEffectEvidenceMissingOrStale);
        }
    }

    // Evaluate every required status check against trusted producers, exact head/base/policy,
    // and observed execution.
    let mut satisfied_checks = BTreeSet::new();
    for check in &request.observed_checks {
        if check.is_advisory_or_local_hook {
            if profile.required_status_checks.contains(&check.name) {
                blockers.insert(DeliveryBlockerCode::AdvisoryOrLocalHookNotRemoteEnforcement);
            }
            continue;
        }
        if !profile.required_status_checks.contains(&check.name) {
            continue;
        }
        let mut check_ok = true;
        if !check.producer_is_trusted_app
            || !profile.trusted_check_producers.contains(&check.producer_id)
        {
            blockers.insert(DeliveryBlockerCode::UntrustedOrSpoofedCheckProducer);
            check_ok = false;
        }
        if check.head_sha != request.current_head_sha {
            blockers.insert(DeliveryBlockerCode::HeadShaDrifted);
            check_ok = false;
        }
        if check.base_sha != request.current_base_sha {
            blockers.insert(DeliveryBlockerCode::BaseShaDrifted);
            check_ok = false;
        }
        if check.accepted_policy_digest != request.accepted_policy_digest {
            blockers.insert(DeliveryBlockerCode::AcceptedPolicyDigestDrifted);
            check_ok = false;
        }
        if !check.observed_execution {
            blockers.insert(DeliveryBlockerCode::ObservedExecutionMissing);
            check_ok = false;
        }
        if check.conclusion != CheckConclusion::Success {
            blockers.insert(DeliveryBlockerCode::RequiredCheckMissingOrSkipped);
            check_ok = false;
        }
        if check_ok {
            satisfied_checks.insert(check.name.clone());
        }
    }

    for required in &profile.required_status_checks {
        if !satisfied_checks.contains(required) {
            blockers.insert(DeliveryBlockerCode::RequiredCheckMissingOrSkipped);
        }
    }

    let local_ok = binding.local_governed_proof_valid
        && !request.invoked_via_unmediated_git
        && !blockers.contains(&DeliveryBlockerCode::FourQuestionEpochDrift)
        && !blockers.contains(&DeliveryBlockerCode::CandidateTestPlanUnaccepted)
        && !blockers.contains(&DeliveryBlockerCode::MediatedEffectEvidenceMissingOrStale);

    let checks_ok = profile_enforceable
        && satisfied_checks.len() == profile.required_status_checks.len()
        && !blockers.contains(&DeliveryBlockerCode::RequiredCheckMissingOrSkipped)
        && !blockers.contains(&DeliveryBlockerCode::UntrustedOrSpoofedCheckProducer)
        && !blockers.contains(&DeliveryBlockerCode::ObservedExecutionMissing)
        && !blockers.contains(&DeliveryBlockerCode::HeadShaDrifted)
        && !blockers.contains(&DeliveryBlockerCode::BaseShaDrifted)
        && !blockers.contains(&DeliveryBlockerCode::AcceptedPolicyDigestDrifted)
        && !blockers.contains(&DeliveryBlockerCode::AdvisoryOrLocalHookNotRemoteEnforcement);

    let readback_matches = request
        .independent_remote_readback_sha
        .as_deref()
        .is_some_and(|sha| sha == request.current_head_sha);

    let is_pr_merge = matches!(request.operation, RemoteOperationKind::PullRequestMerge(_));
    let governed_protected_merge_satisfied = is_pr_merge
        && blockers.is_empty()
        && local_ok
        && checks_ok
        && readback_matches
        && request.actor_authorized_for_target_merge;

    let local_governed_transition = if local_ok {
        AssuranceOutcome::Verified
    } else if request.invoked_via_unmediated_git {
        AssuranceOutcome::UnmediatedExternalAction
    } else {
        AssuranceOutcome::Blocked
    };

    let push_or_pr_publication = match request.operation {
        RemoteOperationKind::DirectPushProtectedBranch => AssuranceOutcome::Blocked,
        RemoteOperationKind::DirectPushUnprotectedBranch => {
            AssuranceOutcome::UnmediatedExternalAction
        }
        RemoteOperationKind::PullRequestCreate | RemoteOperationKind::PullRequestMerge(_) => {
            if readback_matches {
                AssuranceOutcome::Verified
            } else {
                AssuranceOutcome::NotObserved
            }
        }
    };

    let forge_required_checks = if !profile_enforceable {
        AssuranceOutcome::UnsupportedNotRun
    } else if checks_ok {
        AssuranceOutcome::Verified
    } else {
        AssuranceOutcome::Blocked
    };

    let permitted_target_merge = if !profile_enforceable {
        AssuranceOutcome::UnsupportedNotRun
    } else if governed_protected_merge_satisfied {
        AssuranceOutcome::Verified
    } else {
        AssuranceOutcome::Blocked
    };

    let deployed_or_released_outcome = if request
        .observed_deployment_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty())
    {
        AssuranceOutcome::Verified
    } else {
        AssuranceOutcome::NotObserved
    };

    let assurances = DistinctDeliveryAssurances {
        local_governed_transition,
        push_or_pr_publication,
        forge_required_checks,
        permitted_target_merge,
        deployed_or_released_outcome,
    };

    let mut qualified_override_boundaries = vec![
        "repository admin bypasses, compromised forge credentials, disabled rulesets, and direct pushes to unprotected refs remain explicitly outside Decapod kernel enforcement"
            .to_owned(),
    ];
    if !profile.configured_override_actors.is_empty() {
        qualified_override_boundaries.push(format!(
            "configured narrow override actors require separate forge audit attribution: {}",
            profile.configured_override_actors.join(", ")
        ));
    }
    if binding.hook_disabled_by_agent {
        qualified_override_boundaries.push(
            "local git hooks were disabled by the agent; local hooks are never trusted as mandatory remote enforcement"
                .to_owned(),
        );
    }

    let operation_matrix = build_operation_matrix(
        profile,
        profile_enforceable,
        local_ok && checks_ok && readback_matches,
        request.actor_authorized_for_target_merge,
    );

    let blockers_vec: Vec<DeliveryBlockerCode> = blockers.into_iter().collect();
    let live_forge_qualification_status = if !profile_enforceable {
        "unsupported/not_enforceable".to_owned()
    } else if profile.live_disposable_forge_verified {
        "verified_disposable_forge".to_owned()
    } else {
        "unsupported/not_run".to_owned()
    };

    let digest_input = serde_json::json!({
        "schema_version": PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION,
        "repository": profile.repository,
        "target_branch": profile.target_branch,
        "head_sha": request.current_head_sha,
        "base_sha": request.current_base_sha,
        "accepted_policy_digest": request.accepted_policy_digest,
        "intent_revision": binding.intent_revision,
        "custody_epoch": binding.custody_epoch,
        "governed_protected_merge_satisfied": governed_protected_merge_satisfied,
        "assurances": assurances,
        "blockers": blockers_vec,
    });
    let verdict_digest = format!("{:x}", Sha256::digest(digest_input.to_string().as_bytes()));

    ProtectedRemoteDeliveryVerdict {
        schema_version: PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION.to_owned(),
        binary_version: env!("CARGO_PKG_VERSION").to_owned(),
        repository: profile.repository.clone(),
        target_branch: profile.target_branch.clone(),
        current_head_sha: request.current_head_sha.clone(),
        current_base_sha: request.current_base_sha.clone(),
        accepted_policy_digest: request.accepted_policy_digest.clone(),
        remote_enforcement_supported: profile_enforceable,
        live_forge_qualification_status,
        git_push_is_not_merged_completion: true,
        local_receipt_is_not_remote_completion: true,
        unmediated_git_action_observed: request.invoked_via_unmediated_git,
        governed_protected_merge_satisfied,
        assurances,
        blockers: blockers_vec,
        qualified_override_boundaries,
        operation_matrix,
        verdict_digest,
    }
}
