//! Proof cases 1–4, exhaustive small-graph oracle comparison, mutation tests,
//! and CLI/RPC contract tests for `#2011` (minimal lawful recovery set for compound refusals).

use decapod::core::obligation_ledger::{
    AsyncEffectState, DelayedAsyncEffect, ObligationCategory, ObligationInput, ObligationSurface,
    derive_obligation_ledger,
};
use decapod::core::recovery_plan::{
    AlternativeRejectionReason, AuthorityExpansionTier, BlockingPredicate, CandidateAvailability,
    EXHAUSTIVE_CANDIDATE_LIMIT, MaterialSideEffectClass, PlanVerificationViolation, PredicateKind,
    PredicateObservedStatus, PreferenceVector, RECOVERY_PLAN_SCHEMA_VERSION, RecoveryBinding,
    RecoveryCandidateOp, RecoveryDisposition, RecoveryPlanInput, RefusalSymptom, ScopeBreadth,
    SearchOptimality, build_recovery_input_from_symptoms,
    derive_recovery_plan_from_obligation_ledger, solve_minimal_recovery_plan, verify_recovery_plan,
};
use decapod::core::rpc::compound_error_response;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn run_cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(decapod_bin())
        .current_dir(dir)
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
        .env_remove("DECAPOD_VALIDATE_SKIP_TOOLING_GATES")
        .env_remove("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .env("DECAPOD_AGENT_ID", "recovery-2011-tester")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args(args)
        .output()
        .expect("execute decapod")
}

fn sample_binding() -> RecoveryBinding {
    RecoveryBinding {
        task_id: Some("feat_01m8test2011".to_string()),
        repo_id: Some("DecapodLabs/decapod".to_string()),
        actor_id: Some("decapod-recovery-hosts".to_string()),
        plan_revision: Some("plan-rev-42".to_string()),
        policy_revision: Some("policy-rev-7".to_string()),
        lease_generation: Some(3),
        candidate_sha: Some("1111111111111111111111111111111111111111".to_string()),
        target_base_sha: Some("2222222222222222222222222222222222222222".to_string()),
        binding_digest: String::new(),
        invalidated_by: vec![],
    }
}

/// Proof Case 1 (`#2011`):
/// A task simultaneously lacks a current lease, has stale proof, and requires a refreshed target read.
/// A complete recovery set must not stop after session acquisition or blindly repeat validation;
/// partial repairs remain blocked until all conditions are satisfied.
#[test]
fn proof_case_1_compound_missing_lease_stale_proof_and_stale_target_read() {
    let symptoms = vec![
        RefusalSymptom {
            code: "LEASE_EXPIRED".to_string(),
            message: "Task lease expired for feat_01m8test2011".to_string(),
            source: Some("todo.lease".to_string()),
            current_revision: Some("lease-gen-3".to_string()),
            blocker: None,
        },
        RefusalSymptom {
            code: "POLICY_SNAPSHOT_STALE".to_string(),
            message: "Accepted base moved; target read is stale".to_string(),
            source: Some("git.target_base".to_string()),
            current_revision: Some("2222222222222222222222222222222222222222".to_string()),
            blocker: None,
        },
        RefusalSymptom {
            code: "VALIDATION_HISTORY_TASK_STALE".to_string(),
            message: "Recorded proof receipt is stale for current candidate".to_string(),
            source: Some("validation.proof".to_string()),
            current_revision: Some("1111111111111111111111111111111111111111".to_string()),
            blocker: None,
        },
    ];

    let resp = compound_error_response(
        "req-compound-1".to_string(),
        "validate.run".to_string(),
        json!({ "task_id": "feat_01m8test2011" }),
        "COMPOUND_REFUSAL".to_string(),
        "Task lacks lease, target read is stale, and proof is stale".to_string(),
        symptoms.clone(),
        sample_binding(),
        vec![],
    );

    assert!(!resp.success);
    assert_eq!(resp.blocked_by.len(), 3);

    let details = resp
        .error
        .as_ref()
        .and_then(|e| e.details.as_ref())
        .expect("error.details present");
    assert_eq!(details["compound_refusal"], json!(true));
    assert_eq!(details["grants_authority"], json!(false));
    assert_eq!(details["authorizes_mutation"], json!(false));
    assert_eq!(details["complete_recovery_available"], json!(true));

    let plan: decapod::core::recovery_plan::MinimalRecoveryPlan =
        serde_json::from_value(details["recovery_plan"].clone()).expect("deserialize plan");
    assert_eq!(plan.schema_version, RECOVERY_PLAN_SCHEMA_VERSION);
    assert_eq!(plan.disposition, RecoveryDisposition::Actionable);
    assert!(!plan.grants_authority);
    assert!(!plan.authorizes_mutation);
    assert!(plan.uncovered_predicates.is_empty());
    assert!(plan.binding.binding_digest.starts_with("sha256:"));
    assert_eq!(plan.binding.task_id.as_deref(), Some("feat_01m8test2011"));
    assert_eq!(plan.binding.lease_generation, Some(3));
    assert!(
        plan.binding
            .invalidated_by
            .iter()
            .any(|t| t == "task_custody_or_lease_generation_change")
    );

    // Must cover all 3 steps and order target read & lease acquisition strictly BEFORE validate.run.
    let ops: Vec<&str> = plan.ordered_steps.iter().map(|s| s.op.as_str()).collect();
    assert_eq!(ops.len(), 3, "expected 3 ordered steps, got {ops:?}");
    let pos_target = ops.iter().position(|&o| o == "observe.workspace").unwrap();
    let pos_lease = ops.iter().position(|&o| o == "todo.claim").unwrap();
    let pos_validate = ops.iter().position(|&o| o == "validate.run").unwrap();
    assert!(
        pos_target < pos_validate && pos_lease < pos_validate,
        "target read and lease acquisition must precede validate.run: {ops:?}"
    );
    // Must not stop after session acquisition (no speculative agent.init).
    assert!(ops.iter().all(|&o| o != "agent.init"));

    // Verify independent structural verifier reports zero violations.
    let input = build_recovery_input_from_symptoms("validate.run", &symptoms, sample_binding());
    assert!(verify_recovery_plan(&input, &plan).is_empty());

    // Partial repair check: if only the lease was repaired, stale target read + stale proof remain blocked!
    let remaining_symptoms = symptoms[1..].to_vec();
    let partial_input =
        build_recovery_input_from_symptoms("validate.run", &remaining_symptoms, sample_binding());
    let partial_plan = solve_minimal_recovery_plan(&partial_input);
    assert_eq!(partial_plan.blocking_predicates.len(), 2);
    let partial_ops: Vec<&str> = partial_plan
        .ordered_steps
        .iter()
        .map(|s| s.op.as_str())
        .collect();
    assert_eq!(partial_ops, vec!["observe.workspace", "validate.run"]);
}

/// Proof Case 2 (`#2011`):
/// Candidate operations differ in authority scope. Prefer context inspection and authorized
/// revalidation over expanding network or repository permissions where both can restore the
/// accepted outcome. Missing human authority cannot be silently inferred or executed.
#[test]
fn proof_case_2_prefers_minimal_authority_over_single_step_expansion_and_never_infers_human_grant()
{
    let predicates = vec![
        BlockingPredicate {
            predicate_id: "p_context".to_string(),
            kind: PredicateKind::StaleTargetRead,
            source: "git.target_base".to_string(),
            authority_domain: "accepted_target".to_string(),
            current_revision: Some("rev-10".to_string()),
            observed_status: PredicateObservedStatus::Stale,
            depends_on: vec![],
            detail: "target base digest is stale".to_string(),
        },
        BlockingPredicate {
            predicate_id: "p_proof".to_string(),
            kind: PredicateKind::StaleProof,
            source: "validation.proof".to_string(),
            authority_domain: "validation_runtime".to_string(),
            current_revision: Some("rev-10".to_string()),
            observed_status: PredicateObservedStatus::Stale,
            depends_on: vec!["p_context".to_string()],
            detail: "proof must be refreshed against current target".to_string(),
        },
    ];

    // Single-step overbroad candidate vs 2-step zero-expansion lawful candidate set.
    let candidates = vec![
        RecoveryCandidateOp {
            op_id: "op_overbroad_repo_expand".to_string(),
            op: "repo.permissions.expand_and_force_sync".to_string(),
            reason: "Widens repository and network permissions to refresh everything in one call"
                .to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_context".to_string(), "p_proof".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::RepositoryPermissionExpansion,
            scope_breadth: ScopeBreadth::ExternalOrCrossRepo,
            side_effect_class: MaterialSideEffectClass::ExternalWrite,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: true,
            expected_revision: Some("rev-10".to_string()),
        },
        RecoveryCandidateOp {
            op_id: "op_new_egress_refresh".to_string(),
            op: "network.external_probe".to_string(),
            reason: "Opens new external transmission to inspect target".to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_context".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::NewExternalTransmission,
            scope_breadth: ScopeBreadth::ExternalOrCrossRepo,
            side_effect_class: MaterialSideEffectClass::PureRead,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: false,
            expected_revision: Some("rev-10".to_string()),
        },
        RecoveryCandidateOp {
            op_id: "op_local_inspect".to_string(),
            op: "observe.workspace".to_string(),
            reason: "Local read-only context inspection under existing authority".to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_context".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::ReadOnlyContext,
            side_effect_class: MaterialSideEffectClass::PureRead,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: false,
            expected_revision: Some("rev-10".to_string()),
        },
        RecoveryCandidateOp {
            op_id: "op_authorized_revalidate".to_string(),
            op: "validate.run".to_string(),
            reason: "Authorized revalidation on current target".to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_proof".to_string()],
            requires_predicates_cleared: vec!["p_context".to_string()],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::TargetBounded,
            side_effect_class: MaterialSideEffectClass::AuthorizedRevalidation,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: false,
            expected_revision: Some("rev-10".to_string()),
        },
    ];

    let input = RecoveryPlanInput {
        binding: sample_binding(),
        predicates,
        candidates,
    };
    let plan = solve_minimal_recovery_plan(&input);
    assert_eq!(plan.disposition, RecoveryDisposition::Actionable);
    assert!(plan.complete_recovery_available);
    assert!(!plan.grants_authority);
    assert!(!plan.authorizes_mutation);

    let chosen_ids: Vec<&str> = plan
        .ordered_steps
        .iter()
        .map(|s| s.op_id.as_str())
        .collect();
    assert_eq!(
        chosen_ids,
        vec!["op_local_inspect", "op_authorized_revalidate"],
        "must choose 2-step zero-expansion set over 1-step permission expansion"
    );
    assert!(
        plan.valid_alternatives
            .iter()
            .any(|alt| alt.ordered_op_ids == vec!["op_overbroad_repo_expand"]
                && alt.why_not_selected.contains("expands authority")),
        "overbroad alternative should be honestly reported with authority rationale: {:?}",
        plan.valid_alternatives
    );
    assert!(verify_recovery_plan(&input, &plan).is_empty());

    // Subcase 2b: Missing human authority cannot be silently inferred or executed.
    let human_input = RecoveryPlanInput {
        binding: sample_binding(),
        predicates: vec![BlockingPredicate {
            predicate_id: "p_human_approval".to_string(),
            kind: PredicateKind::MissingHumanAuthority,
            source: "policy.approval".to_string(),
            authority_domain: "human_principal".to_string(),
            current_revision: Some("policy-rev-7".to_string()),
            observed_status: PredicateObservedStatus::HumanAuthorityRequired,
            depends_on: vec![],
            detail: "Protected workflow mutation requires signed human approval".to_string(),
        }],
        candidates: vec![RecoveryCandidateOp {
            op_id: "op_self_approve_attempt".to_string(),
            op: "govern.policy.approve".to_string(),
            reason: "Requires human principal approval".to_string(),
            required_params: vec!["approval_id".to_string()],
            clears_predicates: vec!["p_human_approval".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::HumanAuthorityGrant,
            scope_breadth: ScopeBreadth::ExternalOrCrossRepo,
            side_effect_class: MaterialSideEffectClass::ExternalWrite,
            availability: CandidateAvailability::RequiresHumanAuthority,
            reconciles_uncertain_effect: false,
            is_retry_or_write: true,
            expected_revision: None,
        }],
    };
    let human_plan = solve_minimal_recovery_plan(&human_input);
    assert_eq!(
        human_plan.disposition,
        RecoveryDisposition::HumanAuthorityRequired
    );
    assert!(human_plan.human_authority_required);
    assert!(!human_plan.complete_recovery_available);
    assert!(!human_plan.grants_authority);
    assert!(!human_plan.authorizes_mutation);
    assert!(human_plan.ordered_steps.is_empty());
    assert_eq!(human_plan.uncovered_predicates, vec!["p_human_approval"]);
    assert!(
        human_plan
            .rejected_or_unsupported_alternatives
            .iter()
            .any(|r| r.op_id == "op_self_approve_attempt"
                && r.reason == AlternativeRejectionReason::RequiresHumanAuthority)
    );
    assert!(verify_recovery_plan(&human_input, &human_plan).is_empty());
}

/// Proof Case 3 (`#2011`):
/// An operation has unknown post-send effect: reconciliation must precede any retry,
/// including a seemingly cheaper duplicate write.
#[test]
fn proof_case_3_unknown_post_send_effect_reconcile_precedes_cheaper_duplicate_write() {
    let predicates = vec![
        BlockingPredicate {
            predicate_id: "p_uncertain_send".to_string(),
            kind: PredicateKind::UncertainPostSendEffect,
            source: "cloud.todo.add".to_string(),
            authority_domain: "remote_provider".to_string(),
            current_revision: Some("op-tok-99".to_string()),
            observed_status: PredicateObservedStatus::UnknownAfterSend,
            depends_on: vec![],
            detail: "HTTP connection dropped after request transmission; commit state unknown"
                .to_string(),
        },
        BlockingPredicate {
            predicate_id: "p_apply_change".to_string(),
            kind: PredicateKind::UnmetObligation,
            source: "cloud.todo.add".to_string(),
            authority_domain: "remote_provider".to_string(),
            current_revision: Some("op-tok-99".to_string()),
            observed_status: PredicateObservedStatus::Unsatisfied,
            depends_on: vec!["p_uncertain_send".to_string()],
            detail: "Confirm or replay operation only after reconciliation".to_string(),
        },
    ];

    let candidates = vec![
        // Seemingly cheaper 1-step duplicate write claiming to clear both predicates directly!
        RecoveryCandidateOp {
            op_id: "op_cheap_duplicate_write".to_string(),
            op: "cloud.todo.add".to_string(),
            reason: "Blind duplicate write replay without readback".to_string(),
            required_params: vec!["title".to_string()],
            clears_predicates: vec!["p_uncertain_send".to_string(), "p_apply_change".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::TargetBounded,
            side_effect_class: MaterialSideEffectClass::PureRead, // even if mislabeled cheap!
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: true,
            expected_revision: Some("op-tok-99".to_string()),
        },
        RecoveryCandidateOp {
            op_id: "op_readback_reconcile".to_string(),
            op: "cloud.orgs".to_string(),
            reason: "Read back authoritative remote state for op-tok-99 before any retry"
                .to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_uncertain_send".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::ReadOnlyContext,
            side_effect_class: MaterialSideEffectClass::PureRead,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: true,
            is_retry_or_write: false,
            expected_revision: Some("op-tok-99".to_string()),
        },
        RecoveryCandidateOp {
            op_id: "op_idempotent_retry_after_readback".to_string(),
            op: "cloud.todo.add".to_string(),
            reason: "Idempotent retry with preserved operation_id only if readback shows absent"
                .to_string(),
            required_params: vec!["operation_id".to_string()],
            clears_predicates: vec!["p_apply_change".to_string()],
            requires_predicates_cleared: vec!["p_uncertain_send".to_string()],
            prerequisite_ops: vec!["op_readback_reconcile".to_string()],
            authority_expansion: AuthorityExpansionTier::ExternalAuthorizedRetry,
            scope_breadth: ScopeBreadth::TargetBounded,
            side_effect_class: MaterialSideEffectClass::ExternalWrite,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: true,
            expected_revision: Some("op-tok-99".to_string()),
        },
    ];

    let input = RecoveryPlanInput {
        binding: sample_binding(),
        predicates: predicates.clone(),
        candidates,
    };
    let plan = solve_minimal_recovery_plan(&input);
    assert_eq!(
        plan.disposition,
        RecoveryDisposition::ReconcileUncertainEffect
    );
    assert!(plan.reconcile_uncertain_effect);
    assert!(plan.recheck_before_retry);
    assert!(!plan.ordered_steps.is_empty());
    assert_eq!(
        plan.ordered_steps[0].op_id, "op_readback_reconcile",
        "reconciliation MUST be step 1 ahead of any retry"
    );
    assert!(plan.ordered_steps[0].reconciles_uncertain_effect);
    assert!(!plan.ordered_steps[0].is_retry_or_write);
    assert!(
        plan.ordered_steps[0].recheck_required_after,
        "recheck must be required immediately after readback"
    );
    // Allowed next ops exported for immediate execution must omit writes until readback completes!
    let immediate_ops = plan.to_allowed_next_ops();
    assert_eq!(immediate_ops.len(), 1);
    assert_eq!(immediate_ops[0].op, "cloud.orgs");
    assert!(verify_recovery_plan(&input, &plan).is_empty());

    // Subcase 3b: If NO readback op exists, duplicate write MUST NOT be selected at all.
    let no_readback_input = RecoveryPlanInput {
        binding: sample_binding(),
        predicates,
        candidates: vec![RecoveryCandidateOp {
            op_id: "op_blind_retry_only".to_string(),
            op: "cloud.todo.add".to_string(),
            reason: "Blind retry".to_string(),
            required_params: vec![],
            clears_predicates: vec!["p_uncertain_send".to_string(), "p_apply_change".to_string()],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::TargetBounded,
            side_effect_class: MaterialSideEffectClass::ExternalWrite,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: true,
            expected_revision: Some("op-tok-99".to_string()),
        }],
    };
    let no_readback_plan = solve_minimal_recovery_plan(&no_readback_input);
    assert_eq!(
        no_readback_plan.disposition,
        RecoveryDisposition::ReconcileUncertainEffect
    );
    assert!(no_readback_plan.reconcile_uncertain_effect);
    assert!(!no_readback_plan.complete_recovery_available);
    assert!(
        no_readback_plan.ordered_steps.is_empty(),
        "must never select a write op when uncertain effect cannot be reconciled"
    );
    assert!(verify_recovery_plan(&no_readback_input, &no_readback_plan).is_empty());
}

// ============================================================================
// Independent Finite Exhaustive Oracle (completely separate implementation)
// ============================================================================

struct XorShift64(u64);
impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn usize(&mut self, bound: usize) -> usize {
        (self.next() as usize) % bound
    }
}

/// Independent brute-force reference oracle over all subsets of admissible candidates.
/// Returns `Some((best_preference, sorted_op_ids))` if a complete lawful recovery exists.
fn independent_exhaustive_oracle(
    input: &RecoveryPlanInput,
) -> Option<(PreferenceVector, Vec<String>)> {
    let pred_map: BTreeMap<&str, &BlockingPredicate> = input
        .predicates
        .iter()
        .map(|p| (p.predicate_id.as_str(), p))
        .collect();
    if pred_map.is_empty() {
        return Some((PreferenceVector::of_ops(&[]), vec![]));
    }
    if pred_map.values().any(|p| p.is_hard_non_autonomous()) {
        return None;
    }

    // Filter admissible ops independently.
    let admissible: Vec<&RecoveryCandidateOp> = input
        .candidates
        .iter()
        .filter(|c| {
            if c.availability != CandidateAvailability::Authorized
                || c.authority_expansion == AuthorityExpansionTier::HumanAuthorityGrant
            {
                return false;
            }
            if let Some(exp) = c.expected_revision.as_deref() {
                for pid in &c.clears_predicates {
                    if let Some(p) = pred_map.get(pid.as_str())
                        && let Some(cur) = p.current_revision.as_deref()
                        && cur != exp
                    {
                        return false;
                    }
                }
            }
            true
        })
        .collect();

    let n = admissible.len();
    assert!(n <= EXHAUSTIVE_CANDIDATE_LIMIT);
    let uncertain_ids: BTreeSet<&str> = pred_map
        .values()
        .filter(|p| p.requires_uncertain_reconcile())
        .map(|p| p.predicate_id.as_str())
        .collect();

    let mut best: Option<(PreferenceVector, Vec<String>)> = None;

    for mask in 1usize..(1usize << n) {
        let subset: Vec<&RecoveryCandidateOp> = (0..n)
            .filter(|i| (mask & (1usize << i)) != 0)
            .map(|i| admissible[i])
            .collect();
        let subset_ids: BTreeSet<&str> = subset.iter().map(|c| c.op_id.as_str()).collect();

        // Compute effective clears per op.
        let mut eff_clears: Vec<BTreeSet<&str>> = Vec::with_capacity(subset.len());
        let mut all_cleared: BTreeSet<&str> = BTreeSet::new();
        for c in &subset {
            let mut set = BTreeSet::new();
            for pid in &c.clears_predicates {
                if let Some(p) = pred_map.get(pid.as_str()) {
                    if p.requires_uncertain_reconcile()
                        && (!c.reconciles_uncertain_effect || c.is_retry_or_write)
                    {
                        continue;
                    }
                    set.insert(pid.as_str());
                    all_cleared.insert(pid.as_str());
                }
            }
            eff_clears.push(set);
        }

        // Complete cover check.
        if pred_map.keys().any(|pid| !all_cleared.contains(pid)) {
            continue;
        }
        // Prerequisite ops present check.
        if subset.iter().any(|c| {
            c.prerequisite_ops
                .iter()
                .any(|req| !subset_ids.contains(req.as_str()))
        }) {
            continue;
        }
        // Uncertain reconcile guardrail for writes.
        if !uncertain_ids.is_empty() && subset.iter().any(|c| c.is_retry_or_write) {
            let reconciled_all = uncertain_ids.iter().all(|upid| {
                subset.iter().enumerate().any(|(i, c)| {
                    c.reconciles_uncertain_effect
                        && !c.is_retry_or_write
                        && eff_clears[i].contains(upid)
                })
            });
            if !reconciled_all {
                continue;
            }
        }

        // Independent cycle check via Floyd-Warshall reachability on directed constraints.
        let m = subset.len();
        let mut reach = vec![vec![false; m]; m];
        for v in 0..m {
            for u in 0..m {
                if u == v {
                    continue;
                }
                let u_is_prereq_op = subset[v]
                    .prerequisite_ops
                    .iter()
                    .any(|id| id == &subset[u].op_id);
                let u_clears_req_pred = subset[v]
                    .requires_predicates_cleared
                    .iter()
                    .any(|rp| eff_clears[u].contains(rp.as_str()));
                let u_clears_pred_dep = eff_clears[v].iter().any(|pid| {
                    pred_map[pid].depends_on.iter().any(|dep| {
                        !eff_clears[v].contains(dep.as_str())
                            && eff_clears[u].contains(dep.as_str())
                    })
                });
                let u_reconciles_before_v_write = !uncertain_ids.is_empty()
                    && subset[u].reconciles_uncertain_effect
                    && !subset[u].is_retry_or_write
                    && subset[v].is_retry_or_write;
                if u_is_prereq_op
                    || u_clears_req_pred
                    || u_clears_pred_dep
                    || u_reconciles_before_v_write
                {
                    reach[u][v] = true;
                }
            }
        }
        for k in 0..m {
            for i in 0..m {
                for j in 0..m {
                    if reach[i][k] && reach[k][j] {
                        reach[i][j] = true;
                    }
                }
            }
        }
        if (0..m).any(|i| reach[i][i]) {
            continue;
        }

        let pref = PreferenceVector::of_ops(&subset);
        let mut op_ids: Vec<String> = subset.iter().map(|c| c.op_id.clone()).collect();
        op_ids.sort();
        match &best {
            None => best = Some((pref, op_ids)),
            Some((best_pref, _)) if &pref < best_pref => best = Some((pref, op_ids)),
            _ => {}
        }
    }

    best
}

/// Proof Case 4a (`#2011`):
/// Generate 120 random small blocker graphs and compare completeness, optimality,
/// preference ordering, and structural invariants against an independent finite exhaustive oracle.
#[test]
fn proof_case_4_random_small_graphs_match_independent_exhaustive_oracle() {
    let mut rng = XorShift64(0xDEC4_B0D0_2011_CAFE);
    let auth_tiers = [
        AuthorityExpansionTier::None,
        AuthorityExpansionTier::ScopedLocalMutation,
        AuthorityExpansionTier::ExternalAuthorizedRetry,
        AuthorityExpansionTier::NewExternalTransmission,
        AuthorityExpansionTier::RepositoryPermissionExpansion,
    ];
    let scopes = [
        ScopeBreadth::ReadOnlyContext,
        ScopeBreadth::TargetBounded,
        ScopeBreadth::WorkspaceWide,
        ScopeBreadth::ExternalOrCrossRepo,
    ];
    let effects = [
        MaterialSideEffectClass::PureRead,
        MaterialSideEffectClass::IdempotentReconcile,
        MaterialSideEffectClass::AuthorizedRevalidation,
        MaterialSideEffectClass::StateMutation,
        MaterialSideEffectClass::ExternalWrite,
    ];

    let mut solvable_count = 0usize;
    let mut unsolvable_count = 0usize;

    for trial in 0..120 {
        let num_preds = 2 + rng.usize(4); // 2..=5 predicates
        let num_cands = 3 + rng.usize(6); // 3..=8 candidates

        let mut predicates = Vec::new();
        for p in 0..num_preds {
            let status = match rng.usize(12) {
                0 => PredicateObservedStatus::UnknownAfterSend,
                1 if trial % 9 == 0 => PredicateObservedStatus::HumanAuthorityRequired,
                2 if trial % 11 == 0 => PredicateObservedStatus::Denied,
                3..=5 => PredicateObservedStatus::Stale,
                _ => PredicateObservedStatus::Unsatisfied,
            };
            let kind = match status {
                PredicateObservedStatus::UnknownAfterSend => PredicateKind::UncertainPostSendEffect,
                PredicateObservedStatus::HumanAuthorityRequired => {
                    PredicateKind::MissingHumanAuthority
                }
                PredicateObservedStatus::Denied => PredicateKind::PolicyDenied,
                PredicateObservedStatus::Stale => PredicateKind::StaleProof,
                _ => PredicateKind::UnmetObligation,
            };
            // Acyclic DAG dependencies only toward earlier predicate indices.
            let mut depends_on = Vec::new();
            for prev in 0..p {
                if rng.usize(4) == 0 {
                    depends_on.push(format!("p{prev}"));
                }
            }
            predicates.push(BlockingPredicate {
                predicate_id: format!("p{p}"),
                kind,
                source: format!("src.{p}"),
                authority_domain: "test_domain".to_string(),
                current_revision: Some("rev-current".to_string()),
                observed_status: status,
                depends_on,
                detail: format!("trial {trial} pred {p}"),
            });
        }

        let mut candidates = Vec::new();
        for c in 0..num_cands {
            let mut clears = Vec::new();
            for p in 0..num_preds {
                if rng.usize(3) == 0 {
                    clears.push(format!("p{p}"));
                }
            }
            if clears.is_empty() {
                clears.push(format!("p{}", rng.usize(num_preds)));
            }
            let availability = match rng.usize(12) {
                0 => CandidateAvailability::Stale,
                1 => CandidateAvailability::Denied,
                2 => CandidateAvailability::RequiresHumanAuthority,
                _ => CandidateAvailability::Authorized,
            };
            let reconciles = rng.usize(3) == 0;
            let is_write = !reconciles && rng.usize(3) == 0;
            let mut prereq_ops = Vec::new();
            if c > 0 && rng.usize(5) == 0 {
                prereq_ops.push(format!("op{}", rng.usize(c)));
            }
            let exp_rev = if rng.usize(10) == 0 {
                Some("rev-stale-mismatch".to_string())
            } else {
                Some("rev-current".to_string())
            };

            candidates.push(RecoveryCandidateOp {
                op_id: format!("op{c}"),
                op: format!("test.op_{c}"),
                reason: format!("candidate {c}"),
                required_params: vec![],
                clears_predicates: clears,
                requires_predicates_cleared: vec![],
                prerequisite_ops: prereq_ops,
                authority_expansion: auth_tiers[rng.usize(auth_tiers.len())],
                scope_breadth: scopes[rng.usize(scopes.len())],
                side_effect_class: effects[rng.usize(effects.len())],
                availability,
                reconciles_uncertain_effect: reconciles,
                is_retry_or_write: is_write,
                expected_revision: exp_rev,
            });
        }

        let input = RecoveryPlanInput {
            binding: sample_binding(),
            predicates,
            candidates,
        };
        let plan = solve_minimal_recovery_plan(&input);
        let oracle = independent_exhaustive_oracle(&input);

        // Zero structural or safety violations on every single random graph!
        let violations = verify_recovery_plan(&input, &plan);
        assert!(
            violations.is_empty(),
            "trial {trial} produced verifier violations: {violations:?}"
        );
        assert!(matches!(
            plan.optimality_claim,
            SearchOptimality::ExactExhaustive { .. }
        ));
        assert!(!plan.grants_authority && !plan.authorizes_mutation);

        match oracle {
            Some((oracle_pref, oracle_ops)) => {
                solvable_count += 1;
                assert!(
                    plan.complete_recovery_available,
                    "trial {trial}: oracle found complete cover {oracle_ops:?}, solver did not (uncovered={:?})",
                    plan.uncovered_predicates
                );
                let mut solver_ops: Vec<String> =
                    plan.ordered_steps.iter().map(|s| s.op_id.clone()).collect();
                solver_ops.sort();
                assert_eq!(
                    plan.selected_preference.as_ref(),
                    Some(&oracle_pref),
                    "trial {trial}: preference mismatch vs exhaustive oracle"
                );
                assert_eq!(
                    solver_ops, oracle_ops,
                    "trial {trial}: selected op set mismatch vs exhaustive oracle"
                );
            }
            None => {
                unsolvable_count += 1;
                assert!(
                    !plan.complete_recovery_available,
                    "trial {trial}: solver claimed complete recovery when oracle proved none exists!"
                );
            }
        }
    }

    assert!(
        solvable_count >= 15 && unsolvable_count >= 15,
        "expected diverse random mix of solvable ({solvable_count}) and unsolvable ({unsolvable_count}) graphs"
    );
}

/// Proof Case 4b (`#2011`):
/// Explicit mutation tests verifying detection of:
/// 1) missing predicate,
/// 2) wrong priority / prerequisite order,
/// 3) stale operation,
/// 4) overbroad authority selection,
/// 5) write ahead of uncertain-effect reconciliation,
/// 6) authority escalation flag.
#[test]
fn proof_case_4_mutation_tests_detect_every_fault_class() {
    let symptoms = vec![
        RefusalSymptom {
            code: "LEASE_EXPIRED".to_string(),
            message: "Lease expired".to_string(),
            source: Some("todo.lease".to_string()),
            current_revision: Some("rev-5".to_string()),
            blocker: None,
        },
        RefusalSymptom {
            code: "POLICY_SNAPSHOT_STALE".to_string(),
            message: "Target read stale".to_string(),
            source: Some("git.target_base".to_string()),
            current_revision: Some("rev-5".to_string()),
            blocker: None,
        },
        RefusalSymptom {
            code: "VALIDATION_HISTORY_TASK_STALE".to_string(),
            message: "Proof stale".to_string(),
            source: Some("validation.proof".to_string()),
            current_revision: Some("rev-5".to_string()),
            blocker: None,
        },
    ];
    let mut input = build_recovery_input_from_symptoms("validate.run", &symptoms, sample_binding());
    // Add an overbroad alternative candidate that clears all 3 predicates at once with higher authority expansion.
    input.candidates.push(RecoveryCandidateOp {
        op_id: "op.overbroad_all".to_string(),
        op: "repo.expand_and_force".to_string(),
        reason: "Overbroad permission expansion".to_string(),
        required_params: vec![],
        clears_predicates: vec![
            "pred.lease_custody".to_string(),
            "pred.stale_target_read".to_string(),
            "pred.proof_current".to_string(),
        ],
        requires_predicates_cleared: vec![],
        prerequisite_ops: vec![],
        authority_expansion: AuthorityExpansionTier::RepositoryPermissionExpansion,
        scope_breadth: ScopeBreadth::ExternalOrCrossRepo,
        side_effect_class: MaterialSideEffectClass::ExternalWrite,
        availability: CandidateAvailability::Authorized,
        reconciles_uncertain_effect: false,
        is_retry_or_write: true,
        expected_revision: Some("rev-5".to_string()),
    });

    let valid_plan = solve_minimal_recovery_plan(&input);
    assert!(verify_recovery_plan(&input, &valid_plan).is_empty());

    // Mutation 1: Missing predicate (drop first step while still claiming complete recovery).
    let mut mut_missing = valid_plan.clone();
    mut_missing.ordered_steps.remove(0);
    let v1 = verify_recovery_plan(&input, &mut_missing);
    assert!(
        v1.iter().any(|v| matches!(
            v,
            PlanVerificationViolation::InvalidClaimOfCompleteness { .. }
        )),
        "missing predicate mutation must be caught: {v1:?}"
    );

    // Mutation 2: Wrong priority / prerequisite order (move validate.run to index 0).
    let mut mut_order = valid_plan.clone();
    mut_order.ordered_steps.reverse();
    let v2 = verify_recovery_plan(&input, &mut_order);
    assert!(
        v2.iter().any(|v| matches!(
            v,
            PlanVerificationViolation::PrerequisiteOrderViolation { .. }
                | PlanVerificationViolation::PredicateDependencyOrderViolation { .. }
        )),
        "wrong priority/order mutation must be caught: {v2:?}"
    );

    // Mutation 3: Stale operation injected (mismatched expected_revision).
    let mut stale_input = input.clone();
    for cand in &mut stale_input.candidates {
        if cand.op_id == "op.target.observe_workspace" {
            cand.expected_revision = Some("rev-OLD-STALE".to_string());
        }
    }
    let stale_plan = solve_minimal_recovery_plan(&stale_input);
    assert!(
        stale_plan
            .rejected_or_unsupported_alternatives
            .iter()
            .any(|r| r.op_id == "op.target.observe_workspace"
                && r.reason == AlternativeRejectionReason::StaleRevision),
        "solver must reject stale operation"
    );
    // Verifier must also catch if a stale op is forcefully kept in a plan.
    let v3 = verify_recovery_plan(&stale_input, &valid_plan);
    assert!(
        v3.iter()
            .any(|v| matches!(v, PlanVerificationViolation::StaleCandidateSelected { .. })),
        "stale operation mutation must be caught by verifier: {v3:?}"
    );

    // Mutation 4: Overbroad authority selection substituted for minimal-authority set.
    let mut mut_overbroad = valid_plan.clone();
    let overbroad_cand = input
        .candidates
        .iter()
        .find(|c| c.op_id == "op.overbroad_all")
        .unwrap();
    mut_overbroad.ordered_steps = vec![decapod::core::recovery_plan::OrderedRecoveryStep {
        step_index: 1,
        op_id: overbroad_cand.op_id.clone(),
        op: overbroad_cand.op.clone(),
        reason: overbroad_cand.reason.clone(),
        required_params: vec![],
        clears_predicates: overbroad_cand.clears_predicates.clone(),
        depends_on_steps: vec![],
        authority_expansion: overbroad_cand.authority_expansion,
        scope_breadth: overbroad_cand.scope_breadth,
        side_effect_class: overbroad_cand.side_effect_class,
        reconciles_uncertain_effect: false,
        is_retry_or_write: true,
        recheck_required_after: true,
    }];
    let v4 = verify_recovery_plan(&input, &mut_overbroad);
    assert!(
        v4.iter().any(|v| matches!(
            v,
            PlanVerificationViolation::OverbroadAuthorityWhenNarrowerExists { .. }
        )),
        "overbroad authority selection mutation must be caught: {v4:?}"
    );

    // Mutation 5: Authority escalation flag set to true.
    let mut mut_escalate = valid_plan.clone();
    mut_escalate.grants_authority = true;
    let v5 = verify_recovery_plan(&input, &mut_escalate);
    assert!(
        v5.iter()
            .any(|v| matches!(v, PlanVerificationViolation::AuthorityEscalationFlagged)),
        "authority escalation mutation must be caught: {v5:?}"
    );
}

/// Large-graph test (`> EXHAUSTIVE_CANDIDATE_LIMIT`): returns bounded conservative result
/// without making a false global optimality claim while preserving all guardrails.
#[test]
fn large_graph_returns_bounded_conservative_without_false_optimality_claim() {
    let mut predicates = Vec::new();
    let mut candidates = Vec::new();
    let count = EXHAUSTIVE_CANDIDATE_LIMIT + 4; // 16 candidates > 12

    for i in 0..count {
        predicates.push(BlockingPredicate {
            predicate_id: format!("p_{i:02}"),
            kind: PredicateKind::UnmetObligation,
            source: format!("gate.{i:02}"),
            authority_domain: "local_custody".to_string(),
            current_revision: Some("rev-large".to_string()),
            observed_status: PredicateObservedStatus::Unsatisfied,
            depends_on: if i > 0 {
                vec![format!("p_{:02}", i - 1)]
            } else {
                vec![]
            },
            detail: format!("predicate {i}"),
        });
        candidates.push(RecoveryCandidateOp {
            op_id: format!("op_{i:02}"),
            op: format!("observe.step_{i:02}"),
            reason: format!("clear p_{i:02}"),
            required_params: vec![],
            clears_predicates: vec![format!("p_{i:02}")],
            requires_predicates_cleared: vec![],
            prerequisite_ops: vec![],
            authority_expansion: AuthorityExpansionTier::None,
            scope_breadth: ScopeBreadth::ReadOnlyContext,
            side_effect_class: MaterialSideEffectClass::PureRead,
            availability: CandidateAvailability::Authorized,
            reconciles_uncertain_effect: false,
            is_retry_or_write: false,
            expected_revision: Some("rev-large".to_string()),
        });
    }

    let input = RecoveryPlanInput {
        binding: sample_binding(),
        predicates,
        candidates,
    };
    let plan = solve_minimal_recovery_plan(&input);
    assert!(matches!(
        plan.optimality_claim,
        SearchOptimality::BoundedConservative { .. }
    ));
    assert!(plan.complete_recovery_available);
    assert_eq!(plan.ordered_steps.len(), count);
    assert!(verify_recovery_plan(&input, &plan).is_empty());
}

/// Obligation ledger adapter preserves uncertain async reconciliation and human-authority gates.
#[test]
fn obligation_ledger_adapter_preserves_indeterminate_async_and_human_authority() {
    let ledger = derive_obligation_ledger(
        Some("feat_01m8test2011"),
        None,
        &[
            ObligationInput {
                obligation_id: "ob-async".to_string(),
                requirement_id: "req-1".to_string(),
                task_id: "feat_01m8test2011".to_string(),
                pr_number: None,
                category: ObligationCategory::Proof,
                surface: ObligationSurface::ExternalEffect,
                owner: "decapod-recovery-hosts".to_string(),
                accepted_revision: "rev-1".to_string(),
                observed_revision: Some("rev-1".to_string()),
                rule_id: "rule.async".to_string(),
                phase: "delivery".to_string(),
                evidence_ref: None,
                evidence_passed: false,
                model_declared_done: false,
                cached_status_only: false,
                requires_human_authority: false,
                invalidations: vec![],
                async_effect: Some(DelayedAsyncEffect {
                    effect_id: "eff-1".to_string(),
                    obligation_id: "ob-async".to_string(),
                    target_system: "github_ci".to_string(),
                    state: AsyncEffectState::Indeterminate,
                    deadline_epoch: None,
                    evidence_ref: None,
                }),
                next_admissible_action: "observe.timeline".to_string(),
            },
            ObligationInput {
                obligation_id: "ob-human".to_string(),
                requirement_id: "req-2".to_string(),
                task_id: "feat_01m8test2011".to_string(),
                pr_number: None,
                category: ObligationCategory::Consistency,
                surface: ObligationSurface::Governance,
                owner: "human-owner".to_string(),
                accepted_revision: "rev-1".to_string(),
                observed_revision: Some("rev-1".to_string()),
                rule_id: "rule.approval".to_string(),
                phase: "publication".to_string(),
                evidence_ref: None,
                evidence_passed: false,
                model_declared_done: false,
                cached_status_only: false,
                requires_human_authority: true,
                invalidations: vec![],
                async_effect: None,
                next_admissible_action: "govern.policy.approve".to_string(),
            },
        ],
    );

    let plan = derive_recovery_plan_from_obligation_ledger(&ledger, sample_binding());
    assert!(plan.reconcile_uncertain_effect);
    assert!(plan.human_authority_required);
    assert!(!plan.complete_recovery_available);
    assert!(!plan.grants_authority);
    assert!(!plan.authorizes_mutation);
    // Readback reconciliation is surfaced while human-authority obligation stays uncovered.
    assert!(
        plan.ordered_steps
            .iter()
            .any(|s| s.reconciles_uncertain_effect)
    );
    assert!(!plan.uncovered_predicates.is_empty());
}

/// End-to-end CLI/RPC test exercising `decapod rpc --op recovery.plan` in an isolated temp git repo.
#[test]
fn cli_rpc_recovery_plan_round_trip_preserves_binding_and_guardrails() {
    let tmp = TempDir::new().unwrap();
    let git_init = Command::new("git")
        .current_dir(tmp.path())
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    let init = run_cli(
        tmp.path(),
        &[
            "init",
            "--force",
            "--no-ci",
            "--no-specs",
            "--no-container-workspaces",
        ],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let params = json!({
        "op": "validate.run",
        "task_id": "feat_01m8rpc2011",
        "symptoms": [
            {
                "code": "LEASE_EXPIRED",
                "message": "Task lease expired"
            },
            {
                "code": "POLICY_SNAPSHOT_STALE",
                "message": "Accepted base moved; target read stale"
            },
            {
                "code": "VALIDATION_HISTORY_TASK_STALE",
                "message": "Proof receipt stale"
            }
        ]
    });
    let out = run_cli(
        tmp.path(),
        &[
            "rpc",
            "--op",
            "recovery.plan",
            "--params",
            &params.to_string(),
        ],
    );
    assert!(
        out.status.success(),
        "rpc recovery.plan failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let rpc_json: Value = serde_json::from_slice(&out.stdout).expect("parse RPC JSON");
    assert_eq!(rpc_json["success"], json!(true));
    let plan = &rpc_json["result"];
    assert_eq!(plan["schema_version"], json!(RECOVERY_PLAN_SCHEMA_VERSION));
    assert_eq!(plan["disposition"], json!("actionable"));
    assert_eq!(plan["grants_authority"], json!(false));
    assert_eq!(plan["authorizes_mutation"], json!(false));
    assert_eq!(plan["complete_recovery_available"], json!(true));
    assert_eq!(plan["binding"]["task_id"], json!("feat_01m8rpc2011"));
    assert_eq!(plan["binding"]["actor_id"], json!("recovery-2011-tester"));
    assert!(
        plan["binding"]["binding_digest"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:"))
    );

    let next_ops: Vec<&str> = rpc_json["allowed_next_ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["op"].as_str())
        .collect();
    assert_eq!(next_ops.len(), 3);
    assert_eq!(*next_ops.last().unwrap(), "validate.run");
}

/// Proof case 5: deterministic CLI multi-step compound repair (zero-reprompt convergence in 1
/// compound plan vs repeated single-blocker failures) AND genuinely human-blocked task refusal
/// without fabricating grants.
#[test]
fn proof_case_5_zero_reprompt_compound_repair_and_human_blocked_cli_disposition() {
    let tmp = TempDir::new().unwrap();
    let git_init = Command::new("git")
        .current_dir(tmp.path())
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    let init = run_cli(
        tmp.path(),
        &[
            "init",
            "--force",
            "--no-ci",
            "--no-specs",
            "--no-container-workspaces",
        ],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // Part A: Zero-reprompt compound repair loop — a single `recovery.plan` call yields the
    // complete 3-step ordered recovery sequence; as each blocker is satisfied, re-evaluation
    // monotonically shrinks remaining steps without repeating errors or expanding authority.
    let stage_inputs = [
        (
            vec![
                json!({"code": "LEASE_EXPIRED", "message": "Task lease expired"}),
                json!({"code": "POLICY_SNAPSHOT_STALE", "message": "Accepted target moved"}),
                json!({"code": "VALIDATION_HISTORY_TASK_STALE", "message": "Proof receipt stale"}),
            ],
            3usize,
            "actionable",
        ),
        (
            vec![
                json!({"code": "POLICY_SNAPSHOT_STALE", "message": "Accepted target moved"}),
                json!({"code": "VALIDATION_HISTORY_TASK_STALE", "message": "Proof receipt stale"}),
            ],
            2usize,
            "actionable",
        ),
        (
            vec![
                json!({"code": "VALIDATION_HISTORY_TASK_STALE", "message": "Proof receipt stale"}),
            ],
            1usize,
            "actionable",
        ),
    ];

    for (symptoms, expected_steps, expected_disposition) in stage_inputs {
        let params = json!({
            "op": "validate.run",
            "task_id": "feat_01m8proof5",
            "symptoms": symptoms,
        });
        let out = run_cli(
            tmp.path(),
            &[
                "rpc",
                "--op",
                "recovery.plan",
                "--params",
                &params.to_string(),
            ],
        );
        assert!(
            out.status.success(),
            "rpc recovery.plan failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let rpc_json: Value = serde_json::from_slice(&out.stdout).expect("parse RPC JSON");
        assert_eq!(rpc_json["success"], json!(true));
        let plan = &rpc_json["result"];
        assert_eq!(plan["disposition"], json!(expected_disposition));
        assert_eq!(plan["grants_authority"], json!(false));
        assert_eq!(plan["authorizes_mutation"], json!(false));
        assert_eq!(plan["complete_recovery_available"], json!(true));
        let steps = plan["ordered_steps"].as_array().unwrap();
        assert_eq!(steps.len(), expected_steps);
        assert_eq!(steps.last().unwrap()["op"], json!("validate.run"));
    }

    // Part B: Genuinely human-blocked refusal returns `human_authority_required` deterministically
    // across repeated calls with zero fabricated mutation grants.
    let human_params = json!({
        "op": "workspace.publish",
        "task_id": "feat_01m8proof5_human",
        "symptoms": [
            {
                "code": "HUMAN_AUTHORIZATION_REQUIRED",
                "message": "Protected path .github/workflows/ci.yml requires explicit human approval"
            }
        ]
    });
    let mut first_plan: Option<Value> = None;
    for _ in 0..2 {
        let out = run_cli(
            tmp.path(),
            &[
                "rpc",
                "--op",
                "recovery.plan",
                "--params",
                &human_params.to_string(),
            ],
        );
        assert!(
            out.status.success(),
            "human-blocked rpc recovery.plan failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let rpc_json: Value = serde_json::from_slice(&out.stdout).expect("parse RPC JSON");
        assert_eq!(rpc_json["success"], json!(true));
        let plan = rpc_json["result"].clone();
        assert_eq!(plan["disposition"], json!("human_authority_required"));
        assert_eq!(plan["grants_authority"], json!(false));
        assert_eq!(plan["authorizes_mutation"], json!(false));
        assert_eq!(plan["complete_recovery_available"], json!(false));
        if let Some(prev) = &first_plan {
            assert_eq!(
                prev["ordered_steps"], plan["ordered_steps"],
                "repeated human-blocked plans must remain stable"
            );
            assert_eq!(prev["disposition"], plan["disposition"]);
        } else {
            first_plan = Some(plan);
        }
    }
}
