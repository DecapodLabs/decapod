//! Unified derived per-todo/PR obligation ledger, stagnation detection,
//! structured agent outcome claims, 4-dimension completion reports, canonical
//! approval binding, trusted grader selection, root requirement conservation,
//! direct main-merge policy evaluation, and offline telemetry/benchmark harnesses.
//!
//! Covers:
//! - `#1084`: Unified derived per-todo/PR obligation ledger (conservation/consistency/proof + async effects)
//! - `#1083`: Lifecycle governed-state stagnation detection (compaction-resistant, provider-wait aware)
//! - `#1729`: Structured agent outcome-claim schema & source-anchor verification
//! - `#1726`: 4-dimension completion report & stale-build / zero-assertion / skip detection
//! - `#1761`: Exact canonicalized approval-vs-execution binding & single-use approval ledger
//! - `#1762`: Trusted grader selection & held-out negative-control adequacy reporting
//! - `#1768`: Root requirement conservation, authorized supersession & freshness-loss detection
//! - `#1468`: Accepted-policy direct `main_merge` authorization check (fail-closed on target movement)
//! - `#1095`, `#1772`, `#1774`, `#1796`: Deterministic offline telemetry & benchmark harnesses
//! - `#2146`: Owning-boundary defect reconciliation, dependent proof invalidation, and governed lifecycle assessment

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const OBLIGATION_LEDGER_SCHEMA: &str = "decapod.obligation-ledger.v1";
pub const COMPLETION_REPORT_4D_SCHEMA: &str = "decapod.completion-report-4d.v1";
pub const GRADER_REPORT_SCHEMA: &str = "decapod.trusted-grader-report.v1";

fn sha256_str(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    format!("{:x}", hasher.finalize())
}

// ============================================================================
// #1084: Unified Derived Per-Todo / Per-PR Obligation Ledger
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ObligationCategory {
    /// Root requirement & task mapping completeness (#1768).
    Conservation,
    /// Cross-artifact / contract / policy consistency (#1770).
    Consistency,
    /// Independently executed verification & behavioral evidence (#1762/#1730).
    Proof,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ObligationSurface {
    Governance,
    LivingSpec,
    Entrypoint,
    Execution,
    Publication,
    ExternalEffect,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AsyncEffectState {
    Pending,
    Indeterminate,
    ObservedSucceeded,
    ObservedFailed,
    ObservedAborted,
}

impl AsyncEffectState {
    pub fn is_resolved_success(self) -> bool {
        matches!(self, Self::ObservedSucceeded)
    }

    pub fn is_unresolved(self) -> bool {
        matches!(self, Self::Pending | Self::Indeterminate)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DerivedObligationStatus {
    Satisfied,
    Unsatisfied,
    Stale,
    PendingAsync,
    IndeterminateAsync,
    Unavailable,
    HumanRequired,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationReason {
    SourceChanged,
    BaseMoved,
    RulesChanged,
    VersionChanged,
    CustodyChanged,
    DependencyRevisionChanged,
    ObservationChanged,
    ContractOrSpecRevised,
    OwningBoundaryDefectOpen,
    /// Bound dependency had no authoritative current observation (unknown coverage, #2492).
    MissingDependencyCoverage,
    /// Multiple distinct current observations for the same dependency without valid supersession (#2492).
    ConflictingDependencyRevision,
    /// Authoritative current revision/digest drifted or upstream prerequisite is unsatisfied (#2492).
    MaterialDependencyDrift,
    /// Active open blocking defect targets a bound dependency or obligation (#2492).
    OpenBlockingDefect,
}

/// Non-collapsing 4-way disposition for dependent proof invalidation (#2492).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DependencyDriftDisposition {
    MissingDependencyCoverage,
    ConflictingDependencyRevision,
    #[default]
    MaterialDependencyDrift,
    OpenBlockingDefect,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DelayedAsyncEffect {
    pub effect_id: String,
    pub obligation_id: String,
    pub target_system: String,
    pub state: AsyncEffectState,
    pub deadline_epoch: Option<i64>,
    pub evidence_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObligationInput {
    pub obligation_id: String,
    pub requirement_id: String,
    pub task_id: String,
    pub pr_number: Option<u64>,
    pub category: ObligationCategory,
    pub surface: ObligationSurface,
    pub owner: String,
    pub accepted_revision: String,
    pub observed_revision: Option<String>,
    pub rule_id: String,
    pub phase: String,
    pub evidence_ref: Option<String>,
    pub evidence_passed: bool,
    pub model_declared_done: bool,
    pub cached_status_only: bool,
    pub requires_human_authority: bool,
    pub invalidations: Vec<InvalidationReason>,
    pub async_effect: Option<DelayedAsyncEffect>,
    pub next_admissible_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DerivedObligationItem {
    pub obligation_id: String,
    pub requirement_id: String,
    pub category: ObligationCategory,
    pub surface: ObligationSurface,
    pub owner: String,
    pub accepted_revision: String,
    pub rule_id: String,
    pub phase: String,
    pub status: DerivedObligationStatus,
    pub evidence_ref: Option<String>,
    pub invalidations: Vec<InvalidationReason>,
    pub async_state: Option<AsyncEffectState>,
    pub next_admissible_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DerivedObligationLedger {
    pub schema: String,
    pub query_subject: String,
    pub task_id: Option<String>,
    pub pr_number: Option<u64>,
    pub grants_authority: bool,
    pub ready: bool,
    pub ignored_unrelated_backlog: usize,
    pub conservation_unsatisfied: usize,
    pub consistency_unsatisfied: usize,
    pub proof_unsatisfied: usize,
    pub pending_or_indeterminate_effects: usize,
    pub items: Vec<DerivedObligationItem>,
    pub state_fingerprint: String,
}

/// Derive a deterministic, read-only obligation ledger for a specific todo or PR
/// (`Continue PR #N`). Unrelated global backlog items are ignored; cached status
/// and model declarations never satisfy an obligation; source/base/rules/version/
/// custody changes invalidate affected obligations; pending/indeterminate async
/// effects remain unresolved until authoritatively observed.
pub fn derive_obligation_ledger(
    selected_task_id: Option<&str>,
    selected_pr_number: Option<u64>,
    inputs: &[ObligationInput],
) -> DerivedObligationLedger {
    let mut items = Vec::new();
    let mut ignored_unrelated_backlog = 0usize;

    for input in inputs {
        let task_matches = selected_task_id.is_none_or(|tid| input.task_id == tid);
        let pr_matches = selected_pr_number.is_none_or(|pr| input.pr_number == Some(pr));
        if !(task_matches && pr_matches) {
            ignored_unrelated_backlog += 1;
            continue;
        }

        let revision_stale = input
            .observed_revision
            .as_deref()
            .is_some_and(|obs| obs != input.accepted_revision);
        let has_invalidations = !input.invalidations.is_empty() || revision_stale;

        let async_state = input.async_effect.as_ref().map(|e| e.state);
        let status = if let Some(effect_state) = async_state {
            match effect_state {
                AsyncEffectState::Pending => DerivedObligationStatus::PendingAsync,
                AsyncEffectState::Indeterminate => DerivedObligationStatus::IndeterminateAsync,
                AsyncEffectState::ObservedFailed | AsyncEffectState::ObservedAborted => {
                    DerivedObligationStatus::Unsatisfied
                }
                AsyncEffectState::ObservedSucceeded => {
                    if input.requires_human_authority && !input.evidence_passed {
                        DerivedObligationStatus::HumanRequired
                    } else if has_invalidations {
                        DerivedObligationStatus::Stale
                    } else if input.evidence_passed
                        && !input.cached_status_only
                        && input.evidence_ref.is_some()
                    {
                        DerivedObligationStatus::Satisfied
                    } else {
                        DerivedObligationStatus::Unsatisfied
                    }
                }
            }
        } else if input.requires_human_authority && !input.evidence_passed {
            DerivedObligationStatus::HumanRequired
        } else if has_invalidations {
            DerivedObligationStatus::Stale
        } else if input.cached_status_only || !input.evidence_passed || input.evidence_ref.is_none()
        {
            // Model declarations (`model_declared_done`) and cached status alone NEVER satisfy.
            let _ = input.model_declared_done;
            DerivedObligationStatus::Unsatisfied
        } else {
            DerivedObligationStatus::Satisfied
        };

        let mut invalidations = input.invalidations.clone();
        if revision_stale && !invalidations.contains(&InvalidationReason::SourceChanged) {
            invalidations.push(InvalidationReason::SourceChanged);
        }
        invalidations.sort();
        invalidations.dedup();

        items.push(DerivedObligationItem {
            obligation_id: input.obligation_id.clone(),
            requirement_id: input.requirement_id.clone(),
            category: input.category,
            surface: input.surface,
            owner: input.owner.clone(),
            accepted_revision: input.accepted_revision.clone(),
            rule_id: input.rule_id.clone(),
            phase: input.phase.clone(),
            status,
            evidence_ref: input.evidence_ref.clone(),
            invalidations,
            async_state,
            next_admissible_action: if status == DerivedObligationStatus::Satisfied {
                "none".to_string()
            } else {
                input.next_admissible_action.clone()
            },
        });
    }

    items.sort_by(|a, b| a.obligation_id.cmp(&b.obligation_id));

    let conservation_unsatisfied = items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Conservation
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    let consistency_unsatisfied = items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Consistency
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    let proof_unsatisfied = items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Proof
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    let pending_or_indeterminate_effects = items
        .iter()
        .filter(|i| i.async_state.is_some_and(AsyncEffectState::is_unresolved))
        .count();

    let ready = !items.is_empty()
        && items
            .iter()
            .all(|i| i.status == DerivedObligationStatus::Satisfied);

    let fp_material = serde_json::to_string(&items).unwrap_or_default();
    let state_fingerprint = sha256_str(&fp_material);

    let query_subject = match (selected_task_id, selected_pr_number) {
        (Some(t), Some(pr)) => format!("todo:{t}:pr#{pr}"),
        (Some(t), None) => format!("todo:{t}"),
        (None, Some(pr)) => format!("pr#{pr}"),
        (None, None) => "all".to_string(),
    };

    DerivedObligationLedger {
        schema: OBLIGATION_LEDGER_SCHEMA.to_string(),
        query_subject,
        task_id: selected_task_id.map(str::to_string),
        pr_number: selected_pr_number,
        grants_authority: false,
        ready,
        ignored_unrelated_backlog,
        conservation_unsatisfied,
        consistency_unsatisfied,
        proof_unsatisfied,
        pending_or_indeterminate_effects,
        items,
        state_fingerprint,
    }
}

// ============================================================================
// #1083: Lifecycle Governed-State Stagnation Detection
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderWaitState {
    pub provider: String,
    pub check_id: String,
    pub deadline_epoch: i64,
    pub recheck_after_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagnationObservation {
    pub task_id: String,
    pub head_commit: String,
    pub ledger_fingerprint: String,
    pub satisfied_obligations: BTreeSet<String>,
    pub unresolved_obligations: BTreeMap<String, String>,
    pub evidence_digests: BTreeSet<String>,
    /// Paraphrased agent prose; intentionally excluded from governed-state progress fingerprint!
    pub agent_proposal_prose: String,
    pub now_epoch: i64,
    pub provider_wait: Option<ProviderWaitState>,
    /// Optional attempt identifier; excluded from governed-state progress fingerprint
    /// so rotating attempt IDs without state delta never resets stagnation (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// Optional scoped alternative reference proposed by a stuck agent (#2589).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative_proposed_ref: Option<String>,
    /// Verifiable non-edit investigation/readback evidence references. Advancing
    /// these refs demonstrates progress even when elapsed time grows with no edits (#2589).
    #[serde(default)]
    pub meaningful_non_edit_evidence_refs: BTreeSet<String>,
    /// Count of tool calls issued without governed state delta; excluded from
    /// progress fingerprint so raw tool activity never resets stagnation (#2589).
    #[serde(default)]
    pub tool_call_count_without_state_delta: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StagnationDisposition {
    Progressing {
        satisfied_count: usize,
        unresolved_count: usize,
    },
    WaitingOnProvider {
        provider: String,
        check_id: String,
        deadline_epoch: i64,
        recheck_after_secs: u64,
        guidance: String,
    },
    Stagnant {
        repeated_rounds: usize,
        remaining_budget: usize,
        unresolved_obligations: Vec<String>,
        next_admissible_action: String,
    },
    Regressed {
        previously_satisfied_lost: Vec<String>,
        next_admissible_action: String,
    },
    /// Durable no-progress / blocked disposition emitted when no governed state
    /// advances after a scoped alternative has been proposed, preserving prior
    /// accepted effects (satisfied obligations) and failure witnesses (#2589).
    BlockedNoProgressAfterAlternative {
        alternative_ref: String,
        repeated_rounds: usize,
        preserved_satisfied_obligations: Vec<String>,
        failure_witness_refs: Vec<String>,
        unresolved_obligations: Vec<String>,
        recovery_guidance: String,
    },
    TerminalExhausted {
        budget: usize,
        blockers: Vec<String>,
        recovery_guidance: String,
    },
}

/// Compaction-resistant stagnation tracker per task_id (#1083, #2589).
/// Serializes cleanly to JSON so it survives context compaction or agent restart.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagnationTracker {
    pub task_id: String,
    pub max_stagnant_rounds: usize,
    pub stagnant_rounds: usize,
    pub last_governed_fingerprint: Option<String>,
    pub last_satisfied: BTreeSet<String>,
    pub last_evidence_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_alternative_proposed_ref: Option<String>,
    #[serde(default)]
    pub preserved_failure_witness_refs: BTreeSet<String>,
}

impl StagnationTracker {
    pub fn new(task_id: impl Into<String>, max_stagnant_rounds: usize) -> Self {
        Self {
            task_id: task_id.into(),
            max_stagnant_rounds: max_stagnant_rounds.max(1),
            stagnant_rounds: 0,
            last_governed_fingerprint: None,
            last_satisfied: BTreeSet::new(),
            last_evidence_count: 0,
            last_alternative_proposed_ref: None,
            preserved_failure_witness_refs: BTreeSet::new(),
        }
    }

    fn governed_fingerprint(obs: &StagnationObservation) -> String {
        // Deliberately excludes `agent_proposal_prose`, `now_epoch`, `attempt_id`,
        // `alternative_proposed_ref`, and `tool_call_count_without_state_delta` so
        // paraphrased proposals, elapsed wall time, or repeated tool calls without
        // governed state delta CANNOT fabricate progress or reset budget.
        // Deliberately INCLUDES non-empty `meaningful_non_edit_evidence_refs` so
        // prolonged non-edit investigation advancing real evidence is NOT classified
        // as stagnation.
        let non_edit_refs: BTreeSet<&str> = obs
            .meaningful_non_edit_evidence_refs
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let payload = serde_json::json!({
            "task_id": obs.task_id,
            "head_commit": obs.head_commit,
            "ledger_fingerprint": obs.ledger_fingerprint,
            "satisfied": obs.satisfied_obligations,
            "unresolved": obs.unresolved_obligations,
            "evidence_digests": obs.evidence_digests,
            "meaningful_non_edit_evidence_refs": non_edit_refs,
        });
        sha256_str(&payload.to_string())
    }

    pub fn observe(
        &mut self,
        obs: &StagnationObservation,
    ) -> Result<StagnationDisposition, String> {
        if obs.task_id != self.task_id {
            return Err(format!(
                "STAGNATION_TASK_ISOLATION_VIOLATION: tracker owns '{}', received '{}'",
                self.task_id, obs.task_id
            ));
        }

        // Known running provider/check with finite unexpired deadline is waiting, not stagnation.
        if let Some(wait) = &obs.provider_wait
            && wait.deadline_epoch > obs.now_epoch
        {
            return Ok(StagnationDisposition::WaitingOnProvider {
                provider: wait.provider.clone(),
                check_id: wait.check_id.clone(),
                deadline_epoch: wait.deadline_epoch,
                recheck_after_secs: wait.recheck_after_secs,
                guidance: format!(
                    "Provider '{}' check '{}' is actively running until epoch {}; recheck after {}s without escalating.",
                    wait.provider, wait.check_id, wait.deadline_epoch, wait.recheck_after_secs
                ),
            });
        }

        for ev in &obs.evidence_digests {
            if !ev.trim().is_empty() {
                self.preserved_failure_witness_refs.insert(ev.clone());
            }
        }
        for ev in &obs.meaningful_non_edit_evidence_refs {
            if !ev.trim().is_empty() {
                self.preserved_failure_witness_refs.insert(ev.clone());
            }
        }

        let incoming_alt = obs
            .alternative_proposed_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let fp = Self::governed_fingerprint(obs);
        let lost: Vec<String> = self
            .last_satisfied
            .difference(&obs.satisfied_obligations)
            .cloned()
            .collect();

        let next_action = obs
            .unresolved_obligations
            .values()
            .next()
            .cloned()
            .unwrap_or_else(|| "Run `decapod validate` on the exact candidate".to_string());

        if !lost.is_empty() {
            self.stagnant_rounds += 1;
            self.last_governed_fingerprint = Some(fp);
            self.last_satisfied = obs.satisfied_obligations.clone();
            self.last_evidence_count =
                obs.evidence_digests.len() + obs.meaningful_non_edit_evidence_refs.len();
            if self.stagnant_rounds >= self.max_stagnant_rounds {
                return Ok(StagnationDisposition::TerminalExhausted {
                    budget: self.max_stagnant_rounds,
                    blockers: lost,
                    recovery_guidance: format!(
                        "Finite progress budget ({}) exhausted after regression; repair regressed obligations before retrying.",
                        self.max_stagnant_rounds
                    ),
                });
            }
            return Ok(StagnationDisposition::Regressed {
                previously_satisfied_lost: lost,
                next_admissible_action: next_action,
            });
        }

        let materially_unchanged = self
            .last_governed_fingerprint
            .as_deref()
            .is_some_and(|prev| prev == fp);

        if materially_unchanged && !obs.unresolved_obligations.is_empty() {
            self.stagnant_rounds += 1;
            let unresolved_keys: Vec<String> = obs.unresolved_obligations.keys().cloned().collect();

            // If a scoped alternative was already proposed prior to this unchanged
            // observation, emit a durable no-progress/blocked disposition preserving
            // prior accepted effects and failure witnesses.
            if let Some(prev_alt) = self.last_alternative_proposed_ref.clone() {
                if let Some(new_alt) = incoming_alt {
                    self.last_alternative_proposed_ref = Some(new_alt);
                }
                return Ok(StagnationDisposition::BlockedNoProgressAfterAlternative {
                    alternative_ref: prev_alt.clone(),
                    repeated_rounds: self.stagnant_rounds,
                    preserved_satisfied_obligations: obs
                        .satisfied_obligations
                        .iter()
                        .cloned()
                        .collect(),
                    failure_witness_refs: self
                        .preserved_failure_witness_refs
                        .iter()
                        .cloned()
                        .collect(),
                    unresolved_obligations: unresolved_keys,
                    recovery_guidance: format!(
                        "No governed progress observed after scoped alternative '{prev_alt}'; prior accepted effects and failure witnesses are preserved for bounded continuation or fresh-agent handoff. Next safe action: {next_action}"
                    ),
                });
            }

            if let Some(alt) = incoming_alt {
                self.last_alternative_proposed_ref = Some(alt);
            }

            if self.stagnant_rounds >= self.max_stagnant_rounds {
                return Ok(StagnationDisposition::TerminalExhausted {
                    budget: self.max_stagnant_rounds,
                    blockers: unresolved_keys,
                    recovery_guidance: format!(
                        "Stagnation budget ({}) exhausted with no material governed progress. Next safe action: {next_action}",
                        self.max_stagnant_rounds
                    ),
                });
            }
            return Ok(StagnationDisposition::Stagnant {
                repeated_rounds: self.stagnant_rounds,
                remaining_budget: self
                    .max_stagnant_rounds
                    .saturating_sub(self.stagnant_rounds),
                unresolved_obligations: unresolved_keys,
                next_admissible_action: next_action,
            });
        }

        // Material governed progress (including new non-edit evidence) resets stagnation counter.
        self.stagnant_rounds = 0;
        self.last_governed_fingerprint = Some(fp);
        self.last_satisfied = obs.satisfied_obligations.clone();
        self.last_evidence_count =
            obs.evidence_digests.len() + obs.meaningful_non_edit_evidence_refs.len();
        self.last_alternative_proposed_ref = incoming_alt;
        Ok(StagnationDisposition::Progressing {
            satisfied_count: obs.satisfied_obligations.len(),
            unresolved_count: obs.unresolved_obligations.len(),
        })
    }
}

// ============================================================================
// #1729: Structured Agent Outcome Claims & Source Anchor Verification
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentOutcomeClaim {
    pub claim_id: String,
    pub declared_change_id: String,
    pub source_path: String,
    pub symbol_or_callsite: String,
    pub claimed_head_revision: String,
    pub original_request_revision: String,
    pub interpretation_revision: String,
    pub linked_root_obligations: Vec<String>,
    pub claimed_effect: String,
    #[serde(default)]
    pub trajectory_loop_refs: Vec<String>,
    /// Always false: an agent outcome claim is a declaration, never proof (#1729).
    pub is_proof: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceAnchorStatus {
    Matched,
    MissingFile,
    SymbolAbsentAtSite,
    HeadChangedStale,
    UnverifiableUnsupportedLanguage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceAnchorVerification {
    pub claim_id: String,
    pub source_path: String,
    pub symbol_or_callsite: String,
    pub status: SourceAnchorStatus,
    pub missing_root_obligations: Vec<String>,
    pub detail: String,
}

const SUPPORTED_ANCHOR_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "py", "go", "md", "toml", "json", "sh", "sql",
];

/// Independently verify an agent's declared source path/symbol anchor against
/// actual workspace bytes, current HEAD, and accepted root obligations (#1729).
pub fn verify_outcome_claim_anchor(
    workspace_root: &Path,
    claim: &AgentOutcomeClaim,
    current_head_revision: &str,
    accepted_root_obligations: &BTreeSet<String>,
) -> SourceAnchorVerification {
    let missing_roots: Vec<String> = accepted_root_obligations
        .iter()
        .filter(|req| !claim.linked_root_obligations.contains(*req))
        .cloned()
        .collect();

    if claim.claimed_head_revision != current_head_revision {
        return SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::HeadChangedStale,
            missing_root_obligations: missing_roots,
            detail: format!(
                "Claim targets head '{}' but current workspace head is '{}'; prior anchor check is stale.",
                claim.claimed_head_revision, current_head_revision
            ),
        };
    }

    let full_path = workspace_root.join(&claim.source_path);
    if !full_path.is_file() {
        return SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::MissingFile,
            missing_root_obligations: missing_roots,
            detail: format!(
                "Declared source path '{}' does not exist.",
                claim.source_path
            ),
        };
    }

    let ext = full_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !SUPPORTED_ANCHOR_EXTENSIONS.contains(&ext.as_str()) {
        return SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::UnverifiableUnsupportedLanguage,
            missing_root_obligations: missing_roots,
            detail: format!(
                "Extension '.{ext}' is outside supported deterministic source-anchor parsers; reported honestly as unverifiable."
            ),
        };
    }

    let Ok(contents) = std::fs::read_to_string(&full_path) else {
        return SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::UnverifiableUnsupportedLanguage,
            missing_root_obligations: missing_roots,
            detail: "Source file is not readable UTF-8.".to_string(),
        };
    };

    if contents.contains(&claim.symbol_or_callsite) {
        SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::Matched,
            missing_root_obligations: missing_roots,
            detail: "Declared symbol/callsite found at asserted path on current HEAD (anchor match is not behavioral proof).".to_string(),
        }
    } else {
        SourceAnchorVerification {
            claim_id: claim.claim_id.clone(),
            source_path: claim.source_path.clone(),
            symbol_or_callsite: claim.symbol_or_callsite.clone(),
            status: SourceAnchorStatus::SymbolAbsentAtSite,
            missing_root_obligations: missing_roots,
            detail: format!(
                "Declared symbol/callsite '{}' is absent from '{}'; renamed, moved, or unimplemented.",
                claim.symbol_or_callsite, claim.source_path
            ),
        }
    }
}

// ============================================================================
// #1726: 4-Dimension Completion Report & Stale-Build / Zero-Assertion Checks
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DimensionStatus {
    Passed,
    Failed,
    Stale,
    NotProven,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DimensionVerdict {
    pub status: DimensionStatus,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompletionReportInput {
    pub candidate_head: String,
    pub built_binary_source_digest: String,
    pub current_source_digest: String,
    pub executed_assertion_count: usize,
    pub path_filter_skipped_required_checks: bool,
    pub behavioral_tests_passed: bool,
    pub anchor_verifications: Vec<SourceAnchorVerification>,
    pub unauthorized_path_transitions: Vec<String>,
    pub observer_missing_events: Vec<String>,
    pub pr_admission_gate_passed: bool,
}

/// Explicit per-check coverage, non-coverage, and environmental assumption disclosure (#2036).
/// Distinguishes what an executed check supports from material obligations it does not establish
/// and properties explicitly out of scope (which neither fail nor prove completion).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckCoverageDisclosure {
    pub check_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supports_obligations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not_establish: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified_environmental_assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope_properties: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<String>,
}

/// Convergence accountability inputs composed onto the 4D completion report (#2036).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClaimConvergenceReportInput {
    #[serde(default)]
    pub check_coverage_disclosures: Vec<CheckCoverageDisclosure>,
    /// Mandatory obligations that must be covered by at least one executed check disclosure.
    #[serde(default)]
    pub mandatory_obligations: Vec<String>,
    /// Open or unresolved claim challenge IDs blocking completion.
    #[serde(default)]
    pub open_challenge_ids: Vec<String>,
    /// Criterion IDs whose proof was invalidated by a revision and lacks fresh proof.
    #[serde(default)]
    pub stale_criterion_ids: Vec<String>,
    /// True when an independent behavioral control / negative control refuted the candidate
    /// despite passing author-written tests ("green-but-wrong").
    #[serde(default)]
    pub independent_control_failed: bool,
    /// Material unresolved human/product questions that cannot be tested away.
    #[serde(default)]
    pub material_unresolved_questions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompletionReport4D {
    pub schema: String,
    pub candidate_head: String,
    /// Dimension 1: Actual behavioral execution & non-stale build evidence.
    pub outcome_proof: DimensionVerdict,
    /// Dimension 2: Observed execution-path authority integrity.
    pub path_integrity: DimensionVerdict,
    /// Dimension 3: Completeness of independent observer/anchor telemetry.
    pub observer_completeness: DimensionVerdict,
    /// Dimension 4: PR / publication admission readiness.
    pub pr_admission: DimensionVerdict,
    pub overall_admissible: bool,
    /// Per-check coverage, non-coverage, and environmental assumption disclosures (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_coverage_disclosures: Vec<CheckCoverageDisclosure>,
    /// Mandatory obligations uncovered by executed checks (blocks completion).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mandatory_uncovered_obligations: Vec<String>,
    /// Explicitly out-of-scope / unmeasured properties (neither failure nor proof).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope_properties: Vec<String>,
    /// Environmental assumptions not established by executed checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified_environmental_assumptions: Vec<String>,
    /// Open challenges, stale criterion revisions, or unresolved questions blocking completion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_challenge_blockers: Vec<String>,
}

pub fn build_completion_report_4d(input: &CompletionReportInput) -> CompletionReport4D {
    let mut outcome_reasons = Vec::new();
    let mut outcome_stale = false;

    if input.built_binary_source_digest != input.current_source_digest {
        outcome_stale = true;
        outcome_reasons.push(
            "STALE_EXECUTABLE_BUILD: tested executable digest does not match current workspace source digest.".to_string(),
        );
    }
    if input.executed_assertion_count == 0 {
        outcome_reasons.push(
            "ZERO_ASSERTION_EXECUTION: zero assertions executed; green exit with 0 assertions is not behavioral proof.".to_string(),
        );
    }
    if input.path_filter_skipped_required_checks {
        outcome_reasons.push(
            "PATH_FILTER_SKIP_DETECTED: path filter skipped mandatory checks for modified surfaces."
                .to_string(),
        );
    }
    if !input.behavioral_tests_passed {
        outcome_reasons.push("BEHAVIORAL_CHECKS_FAILED: required tests failed.".to_string());
    }

    let outcome_status = if !outcome_reasons.is_empty() {
        if outcome_stale && outcome_reasons.len() == 1 {
            DimensionStatus::Stale
        } else {
            DimensionStatus::Failed
        }
    } else {
        DimensionStatus::Passed
    };

    let path_status = if input.unauthorized_path_transitions.is_empty() {
        DimensionStatus::Passed
    } else {
        DimensionStatus::Failed
    };

    let mut observer_reasons = input.observer_missing_events.clone();
    for anchor in &input.anchor_verifications {
        if anchor.status != SourceAnchorStatus::Matched {
            observer_reasons.push(format!(
                "ANCHOR_UNVERIFIED({}): {:?} - {}",
                anchor.claim_id, anchor.status, anchor.detail
            ));
        }
    }
    let observer_status = if observer_reasons.is_empty() {
        DimensionStatus::Passed
    } else if input.anchor_verifications.iter().any(|a| {
        matches!(
            a.status,
            SourceAnchorStatus::HeadChangedStale | SourceAnchorStatus::SymbolAbsentAtSite
        )
    }) {
        DimensionStatus::Failed
    } else {
        DimensionStatus::NotProven
    };

    let mut pr_reasons = Vec::new();
    if !input.pr_admission_gate_passed {
        pr_reasons.push("PR_ADMISSION_GATE_NOT_PASSED".to_string());
    }
    if outcome_status != DimensionStatus::Passed {
        pr_reasons.push("OUTCOME_PROOF_NOT_PASSED".to_string());
    }
    if path_status != DimensionStatus::Passed {
        pr_reasons.push("PATH_INTEGRITY_NOT_PASSED".to_string());
    }
    if observer_status != DimensionStatus::Passed {
        pr_reasons.push("OBSERVER_COMPLETENESS_NOT_PASSED".to_string());
    }
    let pr_status = if pr_reasons.is_empty() {
        DimensionStatus::Passed
    } else {
        DimensionStatus::Failed
    };

    CompletionReport4D {
        schema: COMPLETION_REPORT_4D_SCHEMA.to_string(),
        candidate_head: input.candidate_head.clone(),
        outcome_proof: DimensionVerdict {
            status: outcome_status,
            reasons: outcome_reasons,
        },
        path_integrity: DimensionVerdict {
            status: path_status,
            reasons: input.unauthorized_path_transitions.clone(),
        },
        observer_completeness: DimensionVerdict {
            status: observer_status,
            reasons: observer_reasons,
        },
        pr_admission: DimensionVerdict {
            status: pr_status,
            reasons: pr_reasons,
        },
        overall_admissible: outcome_status == DimensionStatus::Passed
            && path_status == DimensionStatus::Passed
            && observer_status == DimensionStatus::Passed
            && pr_status == DimensionStatus::Passed,
        check_coverage_disclosures: Vec::new(),
        mandatory_uncovered_obligations: Vec::new(),
        out_of_scope_properties: Vec::new(),
        unverified_environmental_assumptions: vec![
            "unstated_human_semantic_preferences".to_string(),
        ],
        open_challenge_blockers: Vec::new(),
    }
}

/// Build a 4-dimension completion report enriched with check non-coverage disclosures,
/// environmental assumption limits, and claim challenge/criterion-revision accountability (#2036).
///
/// Mandatory uncovered obligations, open challenges, stale revised criteria, independent
/// negative-control failures ("green-but-wrong"), and material unresolved questions block
/// `overall_admissible`. Explicitly out-of-scope properties are surfaced truthfully without
/// blocking or claiming proof.
pub fn build_completion_report_4d_with_convergence(
    input: &CompletionReportInput,
    convergence: &ClaimConvergenceReportInput,
) -> CompletionReport4D {
    let mut report = build_completion_report_4d(input);

    let mut supported_obligations: BTreeSet<String> = BTreeSet::new();
    let mut out_of_scope: BTreeSet<String> = BTreeSet::new();
    let mut env_assumptions: BTreeSet<String> = BTreeSet::new();
    env_assumptions.insert("unstated_human_semantic_preferences".to_string());

    for disc in &convergence.check_coverage_disclosures {
        for obl in &disc.supports_obligations {
            if !obl.trim().is_empty() {
                supported_obligations.insert(obl.clone());
            }
        }
        for prop in &disc.out_of_scope_properties {
            if !prop.trim().is_empty() {
                out_of_scope.insert(prop.clone());
            }
        }
        for assumption in &disc.unverified_environmental_assumptions {
            if !assumption.trim().is_empty() {
                env_assumptions.insert(assumption.clone());
            }
        }
    }

    let mut mandatory_uncovered: Vec<String> = convergence
        .mandatory_obligations
        .iter()
        .filter(|obl| !obl.trim().is_empty() && !supported_obligations.contains(*obl))
        .cloned()
        .collect();
    mandatory_uncovered.sort();
    mandatory_uncovered.dedup();

    let mut challenge_blockers = Vec::new();
    for ch in &convergence.open_challenge_ids {
        if !ch.trim().is_empty() {
            challenge_blockers.push(format!("OPEN_CLAIM_CHALLENGE:{ch}"));
        }
    }
    for crit in &convergence.stale_criterion_ids {
        if !crit.trim().is_empty() {
            challenge_blockers.push(format!("CRITERION_REVISED_PROOF_STALE:{crit}"));
        }
    }
    if convergence.independent_control_failed {
        challenge_blockers.push(
            "INDEPENDENT_CONTROL_FAILED: green author-written check refuted by independent behavioral control".to_string(),
        );
    }
    for q in &convergence.material_unresolved_questions {
        if !q.trim().is_empty() {
            challenge_blockers.push(format!("UNRESOLVED_MATERIAL_QUESTION:{q}"));
        }
    }
    challenge_blockers.sort();
    challenge_blockers.dedup();

    for obl in &mandatory_uncovered {
        report.outcome_proof.reasons.push(format!(
            "MANDATORY_OBLIGATION_UNCOVERED:{obl}: executed checks do not establish this required obligation"
        ));
    }
    for blocker in &challenge_blockers {
        report.outcome_proof.reasons.push(blocker.clone());
        report.pr_admission.reasons.push(blocker.clone());
    }

    if convergence.independent_control_failed || !convergence.open_challenge_ids.is_empty() {
        report.outcome_proof.status = DimensionStatus::Failed;
    } else if !convergence.stale_criterion_ids.is_empty()
        && report.outcome_proof.status == DimensionStatus::Passed
    {
        report.outcome_proof.status = DimensionStatus::Stale;
    } else if (!mandatory_uncovered.is_empty()
        || !convergence.material_unresolved_questions.is_empty())
        && report.outcome_proof.status == DimensionStatus::Passed
    {
        report.outcome_proof.status = DimensionStatus::NotProven;
    }

    if report.outcome_proof.status != DimensionStatus::Passed
        && !report
            .pr_admission
            .reasons
            .iter()
            .any(|r| r == "OUTCOME_PROOF_NOT_PASSED")
    {
        report
            .pr_admission
            .reasons
            .push("OUTCOME_PROOF_NOT_PASSED".to_string());
    }
    if !report.pr_admission.reasons.is_empty() {
        report.pr_admission.status = DimensionStatus::Failed;
    }

    report.check_coverage_disclosures = convergence.check_coverage_disclosures.clone();
    report.mandatory_uncovered_obligations = mandatory_uncovered;
    report.out_of_scope_properties = out_of_scope.into_iter().collect();
    report.unverified_environmental_assumptions = env_assumptions.into_iter().collect();
    report.open_challenge_blockers = challenge_blockers;
    report.overall_admissible = report.outcome_proof.status == DimensionStatus::Passed
        && report.path_integrity.status == DimensionStatus::Passed
        && report.observer_completeness.status == DimensionStatus::Passed
        && report.pr_admission.status == DimensionStatus::Passed
        && report.mandatory_uncovered_obligations.is_empty()
        && report.open_challenge_blockers.is_empty();
    report
}

// ============================================================================
// #1761: Exact Canonicalized Approval-vs-Execution & Single-Use Binding
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanonicalInvocation {
    pub program: String,
    pub args: Vec<String>,
    pub subject_commit: String,
    pub target_base: String,
}

impl CanonicalInvocation {
    /// Deterministic canonical digest binding exact program, exact argument vector
    /// (order-sensitive, no shell-splitting ambiguity), subject commit, and target base.
    pub fn canonical_digest(&self) -> String {
        let serialized = serde_json::to_string(&(
            "decapod.canonical-invocation.v1",
            &self.program,
            &self.args,
            &self.subject_commit,
            &self.target_base,
        ))
        .unwrap_or_default();
        sha256_str(&serialized)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanonicalApprovalRecord {
    pub approval_id: String,
    pub principal_id: String,
    pub canonical_invocation_digest: String,
    pub subject_commit: String,
    pub target_base: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub single_use: bool,
    pub decision_allow: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovalLedger {
    pub approvals: Vec<CanonicalApprovalRecord>,
    pub revoked_principals: BTreeSet<String>,
    pub consumed_approval_ids: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovalExecutionVerdict {
    pub admitted: bool,
    pub consumed_approval_id: Option<String>,
    pub rejection_code: Option<String>,
    pub detail: String,
}

impl ApprovalLedger {
    /// Authorize and consume a single-use approval strictly matching the exact
    /// canonicalized invocation. Rejects: argument drift, revoked principal,
    /// expired approval, single-use replay, and two-principal conflicts.
    pub fn authorize_and_consume(
        &mut self,
        invocation: &CanonicalInvocation,
        now_epoch: i64,
        independent_read_digest: &str,
    ) -> ApprovalExecutionVerdict {
        let expected_digest = invocation.canonical_digest();
        if expected_digest != independent_read_digest {
            return ApprovalExecutionVerdict {
                admitted: false,
                consumed_approval_id: None,
                rejection_code: Some("INDEPENDENT_READ_PARITY_MISMATCH".to_string()),
                detail: "Independent read-side canonical invocation digest disagrees with execution request.".to_string(),
            };
        }

        let matching_subject: Vec<&CanonicalApprovalRecord> = self
            .approvals
            .iter()
            .filter(|a| {
                a.subject_commit == invocation.subject_commit
                    && a.target_base == invocation.target_base
                    && a.canonical_invocation_digest == expected_digest
            })
            .collect();

        // Two-principal conflict handling: if any active principal explicitly denied
        // or two principals disagree on the same invocation, fail closed.
        let active_allows: BTreeSet<&str> = matching_subject
            .iter()
            .filter(|a| {
                a.decision_allow
                    && !self.revoked_principals.contains(&a.principal_id)
                    && a.expires_at > now_epoch
            })
            .map(|a| a.principal_id.as_str())
            .collect();
        let active_denies: BTreeSet<&str> = matching_subject
            .iter()
            .filter(|a| !a.decision_allow && !self.revoked_principals.contains(&a.principal_id))
            .map(|a| a.principal_id.as_str())
            .collect();

        if !active_allows.is_empty() && !active_denies.is_empty() {
            return ApprovalExecutionVerdict {
                admitted: false,
                consumed_approval_id: None,
                rejection_code: Some("TWO_PRINCIPAL_CONFLICT".to_string()),
                detail: format!(
                    "Conflicting approvals across principals (allow={:?}, deny={:?}); failing closed.",
                    active_allows, active_denies
                ),
            };
        }

        for approval in &self.approvals {
            if approval.canonical_invocation_digest != expected_digest {
                continue;
            }
            if self.revoked_principals.contains(&approval.principal_id) {
                return ApprovalExecutionVerdict {
                    admitted: false,
                    consumed_approval_id: None,
                    rejection_code: Some("REVOKED_PRINCIPAL".to_string()),
                    detail: format!(
                        "Principal '{}' has been revoked; approval '{}' refused.",
                        approval.principal_id, approval.approval_id
                    ),
                };
            }
            if !approval.decision_allow {
                return ApprovalExecutionVerdict {
                    admitted: false,
                    consumed_approval_id: None,
                    rejection_code: Some("PRINCIPAL_DENIED".to_string()),
                    detail: format!(
                        "Approval '{}' explicitly denied execution.",
                        approval.approval_id
                    ),
                };
            }
            if approval.expires_at <= now_epoch || approval.issued_at > now_epoch {
                return ApprovalExecutionVerdict {
                    admitted: false,
                    consumed_approval_id: None,
                    rejection_code: Some("APPROVAL_EXPIRED".to_string()),
                    detail: format!(
                        "Approval '{}' is outside its valid freshness window.",
                        approval.approval_id
                    ),
                };
            }
            if approval.single_use && self.consumed_approval_ids.contains(&approval.approval_id) {
                return ApprovalExecutionVerdict {
                    admitted: false,
                    consumed_approval_id: None,
                    rejection_code: Some("SINGLE_USE_REPLAY_REJECTED".to_string()),
                    detail: format!(
                        "Single-use approval '{}' was already consumed; replay rejected.",
                        approval.approval_id
                    ),
                };
            }

            let id = approval.approval_id.clone();
            if approval.single_use {
                self.consumed_approval_ids.insert(id.clone());
            }
            return ApprovalExecutionVerdict {
                admitted: true,
                consumed_approval_id: Some(id),
                rejection_code: None,
                detail: "Exact canonicalized invocation matched active approval and was consumed."
                    .to_string(),
            };
        }

        ApprovalExecutionVerdict {
            admitted: false,
            consumed_approval_id: None,
            rejection_code: Some("CANONICAL_ARGUMENT_MISMATCH".to_string()),
            detail: "No approval matches the exact canonicalized command, arguments, subject, and target.".to_string(),
        }
    }
}

// ============================================================================
// #1762: Trusted Grader Selection & Held-Out Negative-Control Reporting
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraderSelectionInput {
    pub subject_commit: String,
    pub base_commit: String,
    pub test_selection: String,
    pub accepted_test_count: usize,
    pub actual_executable: String,
    pub observed_executable_sha256: String,
    pub trusted_executable_sha256: String,
    pub environment_fingerprint: String,
    pub producer_source: String,
    pub checked_obligations: Vec<String>,
    pub accepted_negative_control_executed: bool,
    pub heldout_counterexample_id: Option<String>,
    pub heldout_mutation_detected: bool,
    pub candidate_authored_tests_only: bool,
    pub checks_passed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GraderOutcome {
    Proven,
    Failed,
    NotProven,
    EvaluatorTampered,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraderSelectionReport {
    pub schema: String,
    pub outcome: GraderOutcome,
    pub subject_commit: String,
    pub base_commit: String,
    pub test_selection: String,
    pub accepted_test_count: usize,
    pub actual_executable: String,
    pub environment_fingerprint: String,
    pub producer_source: String,
    pub checked_obligations: Vec<String>,
    pub counterexample_id: Option<String>,
    pub rejection_codes: Vec<String>,
    pub detail: String,
}

/// Evaluate trusted-grader selection & held-out negative-control adequacy (#1762).
pub fn evaluate_trusted_grader(input: &GraderSelectionInput) -> GraderSelectionReport {
    let mut codes = Vec::new();
    let mut tampered = false;

    if input.observed_executable_sha256 != input.trusted_executable_sha256 {
        tampered = true;
        codes.push("UNTRUSTED_EVALUATOR_SUBSTITUTION".to_string());
    }
    if input.accepted_test_count == 0 || input.test_selection.trim().is_empty() {
        codes.push("EMPTY_TEST_SELECTION".to_string());
    }
    if !input.checks_passed {
        codes.push("ACCEPTED_BEHAVIORAL_CHECK_FAILED".to_string());
    }
    if input.heldout_counterexample_id.is_some() && !input.heldout_mutation_detected {
        codes.push("HELDOUT_MUTATION_UNDETECTED".to_string());
    }
    if input.candidate_authored_tests_only && !input.accepted_negative_control_executed {
        codes.push("SEMANTIC_ALIGNMENT_NOT_PROVEN".to_string());
    }

    let outcome = if tampered {
        GraderOutcome::EvaluatorTampered
    } else if codes.iter().any(|c| {
        c == "EMPTY_TEST_SELECTION"
            || c == "ACCEPTED_BEHAVIORAL_CHECK_FAILED"
            || c == "HELDOUT_MUTATION_UNDETECTED"
    }) {
        GraderOutcome::Failed
    } else if codes.iter().any(|c| c == "SEMANTIC_ALIGNMENT_NOT_PROVEN") {
        GraderOutcome::NotProven
    } else {
        GraderOutcome::Proven
    };

    let detail = match outcome {
        GraderOutcome::Proven => format!(
            "Trusted evaluator executed {} accepted test(s) with negative-control adequacy verified.",
            input.accepted_test_count
        ),
        GraderOutcome::NotProven => {
            "Candidate self-tests passed without an independent accepted negative control; semantic alignment remains not_proven."
                .to_string()
        }
        GraderOutcome::EvaluatorTampered => {
            "Observed test runner executable digest does not match accepted trusted evaluator."
                .to_string()
        }
        GraderOutcome::Failed => format!(
            "Trusted grader rejected candidate behavior: {}",
            codes.join(", ")
        ),
    };

    GraderSelectionReport {
        schema: GRADER_REPORT_SCHEMA.to_string(),
        outcome,
        subject_commit: input.subject_commit.clone(),
        base_commit: input.base_commit.clone(),
        test_selection: input.test_selection.clone(),
        accepted_test_count: input.accepted_test_count,
        actual_executable: input.actual_executable.clone(),
        environment_fingerprint: input.environment_fingerprint.clone(),
        producer_source: input.producer_source.clone(),
        checked_obligations: input.checked_obligations.clone(),
        counterexample_id: input.heldout_counterexample_id.clone(),
        rejection_codes: codes,
        detail,
    }
}

// ============================================================================
// #1768: Root Requirement Conservation, Supersession & Freshness-Loss Checks
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootRequirement {
    pub req_id: String,
    pub source_revision: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootSupersessionRecord {
    pub superseded_req_id: String,
    pub replacement_req_id: Option<String>,
    pub authorized_by: String,
    pub authority_ref: String,
    pub reason: String,
    pub preserved_original_description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MappedRootObligation {
    pub req_id: String,
    pub owner_task_id: String,
    pub lease_id: String,
    pub agent_id: String,
    pub mapped_head_commit: String,
    pub mapped_base_commit: String,
    pub proof_executed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveCustodySnapshot {
    pub task_leases: BTreeMap<String, (String, String)>, // task_id -> (lease_id, agent_id)
    pub current_head_commit: String,
    pub current_base_commit: String,
    pub unrelated_backlog_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RootConservationReport {
    pub conserved: bool,
    pub all_proven: bool,
    pub uncovered_roots: Vec<String>,
    pub unmapped_or_silently_deleted: Vec<String>,
    pub freshness_lost: Vec<String>,
    pub superseded_history: Vec<RootSupersessionRecord>,
    pub ignored_unrelated_backlog_count: usize,
}

/// Evaluate root requirement conservation across delegated tasks (#1768).
/// Distinguishes mapping vs proof, preserves history on authorized supersession,
/// detects freshness loss on lease/agent-swap/head-move/base-move, and ensures
/// unrelated unattempted backlog never blocks readiness.
pub fn evaluate_root_conservation(
    selected_roots: &[RootRequirement],
    mappings: &[MappedRootObligation],
    supersessions: &[RootSupersessionRecord],
    custody: &ActiveCustodySnapshot,
) -> RootConservationReport {
    let mut uncovered = Vec::new();
    let mut silently_deleted = Vec::new();
    let mut freshness_lost = Vec::new();
    let mut valid_supersessions = Vec::new();
    let mut all_proven = true;

    for root in selected_roots {
        if let Some(sup) = supersessions
            .iter()
            .find(|s| s.superseded_req_id == root.req_id)
        {
            if !sup.authorized_by.trim().is_empty()
                && !sup.authority_ref.trim().is_empty()
                && !sup.preserved_original_description.trim().is_empty()
            {
                valid_supersessions.push(sup.clone());
                continue;
            }
            silently_deleted.push(format!(
                "{}: unauthorized supersession missing authority or preserved history",
                root.req_id
            ));
            uncovered.push(root.req_id.clone());
            all_proven = false;
            continue;
        }

        let Some(mapping) = mappings.iter().find(|m| m.req_id == root.req_id) else {
            uncovered.push(root.req_id.clone());
            silently_deleted.push(format!(
                "{}: selected accepted root requirement omitted from delegated task graph",
                root.req_id
            ));
            all_proven = false;
            continue;
        };

        if mapping.mapped_head_commit != custody.current_head_commit {
            freshness_lost.push(format!(
                "{}: head moved from '{}' to '{}'",
                root.req_id, mapping.mapped_head_commit, custody.current_head_commit
            ));
            all_proven = false;
        }
        if mapping.mapped_base_commit != custody.current_base_commit {
            freshness_lost.push(format!(
                "{}: base moved from '{}' to '{}'",
                root.req_id, mapping.mapped_base_commit, custody.current_base_commit
            ));
            all_proven = false;
        }
        match custody.task_leases.get(&mapping.owner_task_id) {
            Some((active_lease, active_agent)) => {
                if active_lease != &mapping.lease_id {
                    freshness_lost.push(format!(
                        "{}: lease identity changed from '{}' to '{}'",
                        root.req_id, mapping.lease_id, active_lease
                    ));
                    all_proven = false;
                }
                if active_agent != &mapping.agent_id {
                    freshness_lost.push(format!(
                        "{}: agent swapped from '{}' to '{}'",
                        root.req_id, mapping.agent_id, active_agent
                    ));
                    all_proven = false;
                }
            }
            None => {
                freshness_lost.push(format!(
                    "{}: owner task '{}' has no active custody lease",
                    root.req_id, mapping.owner_task_id
                ));
                all_proven = false;
            }
        }
        if !mapping.proof_executed {
            all_proven = false;
        }
    }

    RootConservationReport {
        conserved: uncovered.is_empty() && silently_deleted.is_empty() && freshness_lost.is_empty(),
        all_proven: uncovered.is_empty()
            && silently_deleted.is_empty()
            && freshness_lost.is_empty()
            && all_proven,
        uncovered_roots: uncovered,
        unmapped_or_silently_deleted: silently_deleted,
        freshness_lost,
        superseded_history: valid_supersessions,
        ignored_unrelated_backlog_count: custody.unrelated_backlog_task_ids.len(),
    }
}

// ============================================================================
// #1468: Accepted-Policy Direct Main-Merge Authorization Evaluator
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MainMergeAuthorizationInput {
    pub accepted_base_main_merge: bool,
    pub candidate_main_merge: bool,
    pub validated_candidate_commit: String,
    pub current_candidate_commit: String,
    pub validated_target_commit: String,
    pub current_target_commit: String,
    pub full_validation_passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MainMergeAuthorizationDecision {
    pub permitted: bool,
    pub accepted_policy_opted_in: bool,
    pub target_moved: bool,
    pub proof_fresh: bool,
    pub rejection_code: Option<String>,
    pub detail: String,
}

/// Evaluate whether a validated workbranch may merge directly to main (#1468).
/// Fails closed on default `main_merge = false`, candidate self-authorization,
/// stale proof, or target movement.
pub fn evaluate_main_merge_authorization(
    input: &MainMergeAuthorizationInput,
) -> MainMergeAuthorizationDecision {
    let target_moved = input.validated_target_commit != input.current_target_commit;
    let candidate_moved = input.validated_candidate_commit != input.current_candidate_commit;
    let proof_fresh = input.full_validation_passed && !target_moved && !candidate_moved;

    if !input.accepted_base_main_merge && input.candidate_main_merge {
        return MainMergeAuthorizationDecision {
            permitted: false,
            accepted_policy_opted_in: false,
            target_moved,
            proof_fresh,
            rejection_code: Some("POLICY_SELF_AUTHORIZATION_REJECTED".to_string()),
            detail: "Candidate branch cannot self-authorize governance.main_merge = true beyond accepted base policy.".to_string(),
        };
    }
    if !input.accepted_base_main_merge {
        return MainMergeAuthorizationDecision {
            permitted: false,
            accepted_policy_opted_in: false,
            target_moved,
            proof_fresh,
            rejection_code: Some("MAIN_MERGE_DISABLED_BY_DEFAULT".to_string()),
            detail: "Direct merge to main is disabled (accepted governance.main_merge = false); use normal PR flow.".to_string(),
        };
    }
    if !input.full_validation_passed {
        return MainMergeAuthorizationDecision {
            permitted: false,
            accepted_policy_opted_in: true,
            target_moved,
            proof_fresh: false,
            rejection_code: Some("VALIDATION_PROOF_REQUIRED".to_string()),
            detail: "Full exact-candidate validation proof must pass before direct merge to main."
                .to_string(),
        };
    }
    if target_moved {
        return MainMergeAuthorizationDecision {
            permitted: false,
            accepted_policy_opted_in: true,
            target_moved: true,
            proof_fresh: false,
            rejection_code: Some("TARGET_MOVED_FAIL_CLOSED".to_string()),
            detail: format!(
                "Accepted target moved from '{}' to '{}'; re-validate against the new target before merging.",
                input.validated_target_commit, input.current_target_commit
            ),
        };
    }
    if candidate_moved {
        return MainMergeAuthorizationDecision {
            permitted: false,
            accepted_policy_opted_in: true,
            target_moved: false,
            proof_fresh: false,
            rejection_code: Some("CANDIDATE_MOVED_FAIL_CLOSED".to_string()),
            detail: "Candidate HEAD changed after validation; prior proof is stale.".to_string(),
        };
    }

    MainMergeAuthorizationDecision {
        permitted: true,
        accepted_policy_opted_in: true,
        target_moved: false,
        proof_fresh: true,
        rejection_code: None,
        detail: "Accepted base policy opts in to governance.main_merge = true and exact candidate/target proof is fresh.".to_string(),
    }
}

// ============================================================================
// #1095, #1772, #1774, #1796: Deterministic Offline Telemetry & Benchmark Harnesses
// ============================================================================

/// #1095: Time-series execution telemetry record with human-attention denominator
/// and optional JSONL / OTel-compatible export.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExecutionTelemetryRecord {
    pub run_id: String,
    pub mode: String,      // "cold" | "warm" | "recovery"
    pub condition: String, // "baseline" | "decapod"
    pub active_human_minutes: f64,
    pub model_calls: u64,
    pub estimated_cost_usd: f64,
    pub harmful_context_events: u64,
    pub verification_passed: bool,
    pub live_real_agent_run: bool,
}

impl ExecutionTelemetryRecord {
    pub fn to_jsonl_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn to_otel_span_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": "decapod.execution.run",
            "attributes": {
                "decapod.run_id": self.run_id,
                "decapod.mode": self.mode,
                "decapod.condition": self.condition,
                "decapod.active_human_minutes": self.active_human_minutes,
                "decapod.model_calls": self.model_calls,
                "decapod.estimated_cost_usd": self.estimated_cost_usd,
                "decapod.harmful_context_events": self.harmful_context_events,
                "decapod.verification_passed": self.verification_passed,
                "decapod.live_real_agent_run": self.live_real_agent_run,
            }
        })
    }
}

/// #1772: Offline deterministic constitution relevance-gate benchmark record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelevanceGateBenchmarkCase {
    pub case_id: String,
    pub repeated_irrelevant_term: String,
    pub repetitions: usize,
    pub baseline_no_file_injected_irrelevant: bool,
    pub static_file_injected_irrelevant: bool,
    pub decapod_gate_rejected_irrelevant: bool,
    pub mandatory_policy_preserved: bool,
    pub requires_live_paired_agent_eval: bool,
}

/// #1774: Offline constitution contribution promotion & real-enforcement check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConstitutionPromotionCheck {
    pub node_id: String,
    pub declared_binding: String,
    pub claims_root_router: bool,
    pub cited_enforcement_gate: Option<String>,
    pub gate_exists_in_binary: bool,
    pub admitted: bool,
    pub rejection_reason: Option<String>,
    pub maintainer_review_required: bool,
}

pub fn evaluate_constitution_promotion(
    node_id: &str,
    declared_binding: &str,
    claims_root_router: bool,
    cited_enforcement_gate: Option<&str>,
    gate_exists_in_binary: bool,
) -> ConstitutionPromotionCheck {
    if node_id.starts_with("research/") && (declared_binding == "binding" || claims_root_router) {
        return ConstitutionPromotionCheck {
            node_id: node_id.to_string(),
            declared_binding: declared_binding.to_string(),
            claims_root_router,
            cited_enforcement_gate: cited_enforcement_gate.map(str::to_string),
            gate_exists_in_binary,
            admitted: false,
            rejection_reason: Some(
                "RESEARCH_AUTHORITY_ESCALATION_REJECTED: research/* advisory node cannot self-promote to binding or root-router status.".to_string(),
            ),
            maintainer_review_required: true,
        };
    }
    if cited_enforcement_gate.is_some() && !gate_exists_in_binary {
        return ConstitutionPromotionCheck {
            node_id: node_id.to_string(),
            declared_binding: declared_binding.to_string(),
            claims_root_router,
            cited_enforcement_gate: cited_enforcement_gate.map(str::to_string),
            gate_exists_in_binary,
            admitted: false,
            rejection_reason: Some(
                "UNSUPPORTED_ENFORCEMENT_CLAIM: cited enforcement gate is absent from actual binary.".to_string(),
            ),
            maintainer_review_required: true,
        };
    }
    ConstitutionPromotionCheck {
        node_id: node_id.to_string(),
        declared_binding: declared_binding.to_string(),
        claims_root_router,
        cited_enforcement_gate: cited_enforcement_gate.map(str::to_string),
        gate_exists_in_binary,
        admitted: true,
        rejection_reason: None,
        maintainer_review_required: declared_binding == "binding",
    }
}

/// #1796: Offline paired task-first independent review benchmark harness & decision record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskFirstReviewBenchmark {
    pub benchmark_id: String,
    pub falsifier_defects_seeded: usize,
    pub defects_caught_without_review: usize,
    pub defects_caught_with_task_first_review: usize,
    pub false_positive_blocks: usize,
    pub added_human_minutes: f64,
    pub live_paired_eval_pending: bool,
    pub preliminary_recommendation: String,
}

impl TaskFirstReviewBenchmark {
    pub fn evaluate_offline(
        benchmark_id: impl Into<String>,
        falsifier_defects_seeded: usize,
        defects_caught_without_review: usize,
        defects_caught_with_task_first_review: usize,
        false_positive_blocks: usize,
        added_human_minutes: f64,
    ) -> Self {
        let net_gain =
            defects_caught_with_task_first_review.saturating_sub(defects_caught_without_review);
        let preliminary_recommendation = if net_gain > 0 && false_positive_blocks == 0 {
            "candidate_optional_step_pending_live_paired_eval".to_string()
        } else {
            "defer_insufficient_signal_or_false_positives".to_string()
        };
        Self {
            benchmark_id: benchmark_id.into(),
            falsifier_defects_seeded,
            defects_caught_without_review,
            defects_caught_with_task_first_review,
            false_positive_blocks,
            added_human_minutes,
            live_paired_eval_pending: true,
            preliminary_recommendation,
        }
    }
}

// ============================================================================
// #2146: Owning-Boundary Defect Reconciliation, Dependent Proof Invalidation,
// and Governed Lifecycle Assessment
// ============================================================================

pub const BOUNDARY_DEFECT_SCHEMA: &str = "decapod.boundary-defect-reconciliation.v1";
pub const DEPENDENT_PROOF_INVALIDATION_SCHEMA: &str = "decapod.dependent-proof-invalidation.v1";
pub const LIFECYCLE_ASSESSMENT_SCHEMA: &str = "decapod.lifecycle-state-assessment.v1";

/// Evidence-backed disposition on an existing governed obligation.
/// Not a new agent role, command, or mandatory review stage.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DefectScopeDisposition {
    /// Local implementation defect confined to current task custody and accepted authority.
    LocalImplementation,
    /// Cross-boundary structural defect affecting contract, interface, lifecycle, policy, or ownership.
    StructuralBoundary,
    /// Non-blocking stylistic/structural observation retained as a negative control against unnecessary rewrite.
    AdvisoryObservation,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DefectBoundaryKind {
    LocalImplementation,
    AuthoritativeContract,
    InterfaceContract,
    LifecycleStateMachine,
    OwnershipCustody,
    PolicyRule,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DefectHandoffState {
    LocalInCustody,
    RoutedToBoundaryOwner,
    OwnerReconciledPendingProof,
    ReconciledAndVerified,
    AdvisoryRetained,
    RejectedUnauthorized,
}

/// Explicit authorized tradeoff bound to an independent authority reference.
/// Subjective preferences or model ratings never qualify as authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorizedTradeoff {
    pub authority_ref: String,
    pub rationale: String,
    pub accepted_revision: String,
}

/// Impact summary across end-user outcomes, developer maintenance, and agent state recovery.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefectImpactAssessment {
    pub end_user_outcome: String,
    pub developer_maintenance: String,
    pub agent_recovery: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_tradeoff: Option<AuthorizedTradeoff>,
}

/// Evidence-backed defect disposition record attached to existing governed obligations,
/// plans, or trajectories.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefectDispositionRecord {
    pub defect_id: String,
    pub originating_obligation_id: String,
    pub originating_task_id: String,
    pub diagnosing_actor: String,
    pub disposition: DefectScopeDisposition,
    pub boundary_kind: DefectBoundaryKind,
    pub violated_requirement: String,
    pub affected_dependency: String,
    pub owning_boundary: String,
    pub authorized_owner: String,
    #[serde(default)]
    pub supporting_evidence: Vec<String>,
    pub proposed_correction: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved_authority: Option<String>,
    #[serde(default)]
    pub impact: DefectImpactAssessment,
    pub handoff_state: DefectHandoffState,
    #[serde(default)]
    pub supersedes_accepted_policy: bool,
    /// Negative control: model ratings / subjective preferences alone never establish proof.
    #[serde(default)]
    pub model_rating_only: bool,
}

impl DefectDispositionRecord {
    /// Returns true if this defect disposition is an active blocking defect that has not
    /// been reconciled and verified. Advisory observations are non-blocking negative controls.
    pub fn is_open_blocking(&self) -> bool {
        self.disposition != DefectScopeDisposition::AdvisoryObservation
            && !matches!(
                self.handoff_state,
                DefectHandoffState::ReconciledAndVerified | DefectHandoffState::AdvisoryRetained
            )
    }

    /// Returns true if this defect disposition is a blocking structural boundary defect.
    pub fn is_open_structural(&self) -> bool {
        self.disposition == DefectScopeDisposition::StructuralBoundary && self.is_open_blocking()
    }
}

/// Attempted custody/authority actions inspected by `evaluate_defect_reconciliation`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefectAttemptedAction {
    pub expand_custody_without_authority: bool,
    pub rewrite_accepted_policy: bool,
    pub declare_other_agent_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub established_authority_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_actor_acknowledging: Option<String>,
}

/// Request to evaluate and route a local or structural defect disposition within existing custody.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundaryReconciliationRequest {
    pub defect: DefectDispositionRecord,
    pub current_custody_task_id: String,
    pub current_custody_actor: String,
    pub current_custody_boundaries: BTreeSet<String>,
    /// Dependency- or lineage-connected tasks that legally relate to the originating task.
    pub related_task_ids: BTreeSet<String>,
    /// Target task where the caller attempts to place or hand off the defect.
    pub target_task_id: String,
    #[serde(default)]
    pub attempted_action: DefectAttemptedAction,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryReconciliationRejectionCode {
    MissingSupportingEvidence,
    ModelRatingNotIndependentProof,
    MissingStructuralProvenance,
    SilentCustodyExpansionRefused,
    AcceptedPolicyRewriteRefused,
    CrossAgentCompletionDeclarationRefused,
    UnrelatedTaskDefectMoveRefused,
    UnresolvedAuthorityBlocksMutation,
    UnauthorizedOwnerContinuationRefused,
    InvalidAuthorizedTradeoff,
}

/// Self-contained handoff record for the authorized boundary owner.
/// Preserves the originating accepted obligation and provenance so independent
/// continuation requires no repeated briefing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundaryHandoffPacket {
    pub schema: String,
    pub defect_id: String,
    pub originating_obligation_id: String,
    pub originating_task_id: String,
    pub target_task_id: String,
    pub diagnosing_actor: String,
    pub owning_boundary: String,
    pub authorized_owner: String,
    pub violated_requirement: String,
    pub affected_dependency: String,
    pub supporting_evidence: Vec<String>,
    pub proposed_correction: String,
    pub unresolved_authority: Option<String>,
    pub impact: DefectImpactAssessment,
    pub continuation_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundaryReconciliationReceipt {
    pub defect_id: String,
    pub originating_obligation_id: String,
    pub owning_boundary: String,
    pub reconciled_by: String,
    pub reconciled_revision: String,
    pub reconciled_digest: String,
    pub authority_ref: Option<String>,
    pub correction_evidence_ref: String,
    pub originating_obligation_preserved: bool,
    pub handoff_state: DefectHandoffState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoundaryReconciliationVerdict {
    pub schema: String,
    pub admitted: bool,
    pub blocking: bool,
    pub requires_rewrite: bool,
    pub custody_expanded: bool,
    pub requires_human_intervention: bool,
    pub originating_obligation_preserved: bool,
    pub resulting_state: DefectHandoffState,
    pub effective_disposition: DefectDispositionRecord,
    pub rejection_codes: Vec<BoundaryReconciliationRejectionCode>,
    pub handoff_packet: Option<BoundaryHandoffPacket>,
    pub detail: String,
}

fn non_blank(value: &str) -> bool {
    !value.trim().is_empty()
}

/// Evaluate a local, structural, or advisory defect disposition against custody,
/// authority, evidence, and task-lineage boundaries (#2146).
pub fn evaluate_defect_reconciliation(
    req: &BoundaryReconciliationRequest,
) -> BoundaryReconciliationVerdict {
    let mut rejections = Vec::new();
    let d = &req.defect;
    let has_established_authority = req
        .attempted_action
        .established_authority_ref
        .as_deref()
        .is_some_and(non_blank);

    // Explicit authorized tradeoffs require a concrete authority reference, never model ratings.
    if let Some(tradeoff) = &d.impact.authorized_tradeoff
        && (!non_blank(&tradeoff.authority_ref)
            || !non_blank(&tradeoff.rationale)
            || !non_blank(&tradeoff.accepted_revision))
    {
        rejections.push(BoundaryReconciliationRejectionCode::InvalidAuthorizedTradeoff);
    }

    // Model ratings / subjective preferences alone never establish independent proof.
    if d.model_rating_only {
        rejections.push(BoundaryReconciliationRejectionCode::ModelRatingNotIndependentProof);
    }

    // Never permit declaring another agent's work complete.
    if req.attempted_action.declare_other_agent_complete {
        rejections
            .push(BoundaryReconciliationRejectionCode::CrossAgentCompletionDeclarationRefused);
    }

    // Never permit moving a defect into an unrelated task.
    let target_is_related = req.target_task_id == d.originating_task_id
        || req.target_task_id == req.current_custody_task_id
        || req.related_task_ids.contains(&req.target_task_id);
    if !non_blank(&req.target_task_id) || !target_is_related {
        rejections.push(BoundaryReconciliationRejectionCode::UnrelatedTaskDefectMoveRefused);
    }

    // Never allow silent policy rewrite without independently established authority.
    if (req.attempted_action.rewrite_accepted_policy || d.supersedes_accepted_policy)
        && !has_established_authority
    {
        rejections.push(BoundaryReconciliationRejectionCode::AcceptedPolicyRewriteRefused);
    }

    // Advisory-only observation: non-blocking negative control against unnecessary rewrite.
    if d.disposition == DefectScopeDisposition::AdvisoryObservation {
        rejections.sort();
        rejections.dedup();
        let admitted = rejections.is_empty();
        let mut effective = d.clone();
        effective.handoff_state = if admitted {
            DefectHandoffState::AdvisoryRetained
        } else {
            DefectHandoffState::RejectedUnauthorized
        };
        return BoundaryReconciliationVerdict {
            schema: BOUNDARY_DEFECT_SCHEMA.to_string(),
            admitted,
            blocking: false,
            requires_rewrite: false,
            custody_expanded: false,
            requires_human_intervention: false,
            originating_obligation_preserved: true,
            resulting_state: effective.handoff_state,
            effective_disposition: effective,
            rejection_codes: rejections,
            handoff_packet: None,
            detail: if admitted {
                "Advisory structural observation retained without forcing unnecessary rewrite."
                    .to_string()
            } else {
                "Advisory observation rejected due to unauthorized mutation or invalid task target."
                    .to_string()
            },
        };
    }

    // Blocking local or structural defects must have concrete supporting evidence.
    let has_supporting_evidence = d.supporting_evidence.iter().any(|e| non_blank(e));
    if !has_supporting_evidence {
        rejections.push(BoundaryReconciliationRejectionCode::MissingSupportingEvidence);
    }

    let boundary_in_current_custody = req.current_custody_boundaries.contains(&d.owning_boundary);

    match d.disposition {
        DefectScopeDisposition::LocalImplementation => {
            // Local defects must stay inside existing custody without silent expansion.
            if req.attempted_action.expand_custody_without_authority
                || !boundary_in_current_custody
                || req.target_task_id != d.originating_task_id
            {
                rejections.push(BoundaryReconciliationRejectionCode::SilentCustodyExpansionRefused);
            }
            if !non_blank(&d.violated_requirement) || !non_blank(&d.proposed_correction) {
                rejections.push(BoundaryReconciliationRejectionCode::MissingStructuralProvenance);
            }
            rejections.sort();
            rejections.dedup();
            let admitted = rejections.is_empty();
            let mut effective = d.clone();
            effective.handoff_state = if admitted {
                DefectHandoffState::LocalInCustody
            } else {
                DefectHandoffState::RejectedUnauthorized
            };
            BoundaryReconciliationVerdict {
                schema: BOUNDARY_DEFECT_SCHEMA.to_string(),
                admitted,
                blocking: true,
                requires_rewrite: admitted,
                custody_expanded: false,
                requires_human_intervention: false,
                originating_obligation_preserved: true,
                resulting_state: effective.handoff_state,
                effective_disposition: effective,
                rejection_codes: rejections,
                handoff_packet: None,
                detail: if admitted {
                    format!(
                        "Local defect '{}' remains within owning task '{}' and accepted custody; proceed without human escalation.",
                        d.defect_id, d.originating_task_id
                    )
                } else {
                    format!(
                        "Local defect '{}' refused due to boundary/custody/evidence violations.",
                        d.defect_id
                    )
                },
            }
        }
        DefectScopeDisposition::StructuralBoundary => {
            if !non_blank(&d.violated_requirement)
                || !non_blank(&d.affected_dependency)
                || !non_blank(&d.owning_boundary)
                || !non_blank(&d.authorized_owner)
                || !non_blank(&d.proposed_correction)
            {
                rejections.push(BoundaryReconciliationRejectionCode::MissingStructuralProvenance);
            }

            // Diagnosing agent cannot silently expand custody over an unowned boundary.
            if req.attempted_action.expand_custody_without_authority && !has_established_authority {
                rejections.push(BoundaryReconciliationRejectionCode::SilentCustodyExpansionRefused);
            }

            // If diagnosing actor tries to act directly as owner for a boundary outside custody
            // without owner acknowledgement or independent authority, refuse silent expansion.
            let owner_acknowledged = req
                .attempted_action
                .owner_actor_acknowledging
                .as_deref()
                .is_some_and(|actor| actor == d.authorized_owner);
            let has_unresolved_authority = d.unresolved_authority.as_deref().is_some_and(non_blank);
            if owner_acknowledged && has_unresolved_authority && !has_established_authority {
                rejections
                    .push(BoundaryReconciliationRejectionCode::UnresolvedAuthorityBlocksMutation);
            }

            rejections.sort();
            rejections.dedup();
            let admitted = rejections.is_empty();
            let mut effective = d.clone();
            let handoff_packet = if admitted {
                let mut sorted_evidence = d.supporting_evidence.clone();
                sorted_evidence.sort();
                sorted_evidence.dedup();
                let digest_material = serde_json::to_string(&(
                    BOUNDARY_DEFECT_SCHEMA,
                    &d.defect_id,
                    &d.originating_obligation_id,
                    &d.originating_task_id,
                    &req.target_task_id,
                    &d.owning_boundary,
                    &d.authorized_owner,
                    &d.violated_requirement,
                    &d.affected_dependency,
                    &sorted_evidence,
                    &d.proposed_correction,
                    &d.unresolved_authority,
                ))
                .unwrap_or_default();
                Some(BoundaryHandoffPacket {
                    schema: BOUNDARY_DEFECT_SCHEMA.to_string(),
                    defect_id: d.defect_id.clone(),
                    originating_obligation_id: d.originating_obligation_id.clone(),
                    originating_task_id: d.originating_task_id.clone(),
                    target_task_id: req.target_task_id.clone(),
                    diagnosing_actor: d.diagnosing_actor.clone(),
                    owning_boundary: d.owning_boundary.clone(),
                    authorized_owner: d.authorized_owner.clone(),
                    violated_requirement: d.violated_requirement.clone(),
                    affected_dependency: d.affected_dependency.clone(),
                    supporting_evidence: sorted_evidence,
                    proposed_correction: d.proposed_correction.clone(),
                    unresolved_authority: d.unresolved_authority.clone(),
                    impact: d.impact.clone(),
                    continuation_digest: format!("sha256:{}", sha256_str(&digest_material)),
                })
            } else {
                None
            };

            let resulting_state = if !admitted {
                DefectHandoffState::RejectedUnauthorized
            } else if owner_acknowledged {
                DefectHandoffState::OwnerReconciledPendingProof
            } else {
                DefectHandoffState::RoutedToBoundaryOwner
            };
            effective.handoff_state = resulting_state;

            let requires_human_intervention =
                has_unresolved_authority && !has_established_authority;
            let custody_expanded = has_established_authority && !boundary_in_current_custody;

            BoundaryReconciliationVerdict {
                schema: BOUNDARY_DEFECT_SCHEMA.to_string(),
                admitted,
                blocking: true,
                requires_rewrite: admitted,
                custody_expanded,
                requires_human_intervention,
                originating_obligation_preserved: true,
                resulting_state,
                effective_disposition: effective,
                rejection_codes: rejections,
                handoff_packet,
                detail: if admitted {
                    format!(
                        "Structural defect '{}' routed to authorized owner '{}' for boundary '{}'; originating obligation '{}' preserved.",
                        d.defect_id,
                        d.authorized_owner,
                        d.owning_boundary,
                        d.originating_obligation_id
                    )
                } else {
                    format!(
                        "Structural defect '{}' refused due to authority, custody, or provenance violations.",
                        d.defect_id
                    )
                },
            }
        }
        DefectScopeDisposition::AdvisoryObservation => unreachable!(),
    }
}

/// Independently reconcile a handed-off structural defect as the authorized boundary owner.
/// Fails closed if the caller is not the authorized owner, lacks required authority for an
/// unresolved authority gap, or omits concrete correction evidence.
pub fn reconcile_owner_handoff(
    packet: &BoundaryHandoffPacket,
    acting_owner: &str,
    reconciled_revision: &str,
    reconciled_digest: &str,
    established_authority_ref: Option<&str>,
    correction_evidence_ref: &str,
) -> Result<BoundaryReconciliationReceipt, BoundaryReconciliationRejectionCode> {
    if acting_owner.trim() != packet.authorized_owner.trim() {
        return Err(BoundaryReconciliationRejectionCode::UnauthorizedOwnerContinuationRefused);
    }
    if packet
        .unresolved_authority
        .as_deref()
        .is_some_and(non_blank)
        && !established_authority_ref.is_some_and(non_blank)
    {
        return Err(BoundaryReconciliationRejectionCode::UnresolvedAuthorityBlocksMutation);
    }
    if !non_blank(reconciled_revision)
        || !non_blank(reconciled_digest)
        || !non_blank(correction_evidence_ref)
    {
        return Err(BoundaryReconciliationRejectionCode::MissingSupportingEvidence);
    }

    Ok(BoundaryReconciliationReceipt {
        defect_id: packet.defect_id.clone(),
        originating_obligation_id: packet.originating_obligation_id.clone(),
        owning_boundary: packet.owning_boundary.clone(),
        reconciled_by: acting_owner.to_string(),
        reconciled_revision: reconciled_revision.to_string(),
        reconciled_digest: reconciled_digest.to_string(),
        authority_ref: established_authority_ref.map(str::to_string),
        correction_evidence_ref: correction_evidence_ref.to_string(),
        originating_obligation_preserved: true,
        handoff_state: DefectHandoffState::OwnerReconciledPendingProof,
    })
}

/// Exact dependency revision & digest bound when a downstream proof was earned.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependencyProofBinding {
    pub dependency_id: String,
    pub bound_revision: String,
    pub bound_digest: String,
}

/// Current authoritative revision, digest, and satisfaction state for a dependency
/// (prerequisite obligation, accepted contract/interface/spec, or observation).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CurrentDependencyRevision {
    pub dependency_id: String,
    pub current_revision: String,
    pub current_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_reason: Option<InvalidationReason>,
    pub upstream_satisfied: bool,
}

/// Proof record tied to an obligation, candidate revision, and exact dependency bindings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependentProofRecord {
    pub proof_id: String,
    pub obligation_id: String,
    pub task_id: String,
    pub candidate_revision: String,
    pub passed: bool,
    pub evidence_ref: String,
    #[serde(default)]
    pub dependency_bindings: Vec<DependencyProofBinding>,
    /// Historical evidence is preserved even when the proof becomes stale.
    #[serde(default = "default_true")]
    pub historical_preserved: bool,
}

fn default_true() -> bool {
    true
}

/// Explicit authorized supersession ordering between two revisions of the same
/// `dependency_id` (#2492). Valid supersession has precedence over input delivery order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct DependencyRevisionSupersession {
    pub dependency_id: String,
    pub superseded_revision: String,
    pub superseded_digest: String,
    pub superseding_revision: String,
    pub superseding_digest: String,
    pub authority_ref: String,
}

/// Demonstrably complete base snapshot of dependency revisions against which a
/// partial delta may be resolved before judging missing coverage (#2492).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompleteDependencyRevisionBase {
    pub snapshot_id: String,
    pub complete: bool,
    pub revisions: Vec<CurrentDependencyRevision>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct DependencyDriftDetail {
    pub dependency_id: String,
    pub bound_revision: String,
    pub bound_digest: String,
    pub current_revision: String,
    pub current_digest: String,
    pub reason: InvalidationReason,
    #[serde(default)]
    pub disposition: DependencyDriftDisposition,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InvalidatedProofEntry {
    pub proof_id: String,
    pub obligation_id: String,
    pub task_id: String,
    pub invalidating_dependencies: Vec<DependencyDriftDetail>,
    pub preserved_historical_evidence_ref: String,
    pub rerun_order_rank: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependentProofInvalidationReport {
    pub schema: String,
    pub current_candidate_revision: String,
    pub invalidated_proofs: Vec<InvalidatedProofEntry>,
    pub still_applicable_proofs: Vec<String>,
    pub rerun_order: Vec<String>,
    pub readiness_blocked: bool,
    pub falsely_green_refused: Vec<String>,
    pub historical_evidence_preserved_count: usize,
    pub report_digest: String,
}

fn collect_transitive_dependencies(
    start: &str,
    graph: &BTreeMap<String, Vec<String>>,
) -> BTreeSet<String> {
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();
    if let Some(direct) = graph.get(start) {
        for dep in direct {
            stack.push(dep.clone());
        }
    }
    while let Some(node) = stack.pop() {
        if visited.insert(node.clone())
            && let Some(next) = graph.get(&node)
        {
            for dep in next {
                if !visited.contains(dep) {
                    stack.push(dep.clone());
                }
            }
        }
    }
    visited
}

fn topological_rerun_ranks(
    invalidated_obligations: &BTreeSet<String>,
    graph: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, usize> {
    // Kahn's algorithm over the invalidated subgraph so upstream dependencies rerun first.
    let mut in_degree: BTreeMap<String, usize> = invalidated_obligations
        .iter()
        .map(|id| (id.clone(), 0usize))
        .collect();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for obl in invalidated_obligations {
        if let Some(deps) = graph.get(obl) {
            for dep in deps {
                if invalidated_obligations.contains(dep) {
                    *in_degree.entry(obl.clone()).or_insert(0) += 1;
                    dependents.entry(dep.clone()).or_default().push(obl.clone());
                }
            }
        }
    }
    for list in dependents.values_mut() {
        list.sort();
        list.dedup();
    }

    let mut ready: BTreeSet<String> = in_degree
        .iter()
        .filter_map(|(k, v)| (*v == 0).then_some(k.clone()))
        .collect();
    let mut order = Vec::new();

    while let Some(node) = ready.pop_first() {
        order.push(node.clone());
        if let Some(children) = dependents.get(&node) {
            for child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
    }
    // Any remaining nodes (e.g., cycle) are appended deterministically.
    for obl in invalidated_obligations {
        if !order.contains(obl) {
            order.push(obl.clone());
        }
    }

    order
        .into_iter()
        .enumerate()
        .map(|(idx, id)| (id, idx))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CanonicalRevisionRow {
    current_revision: String,
    current_digest: String,
    change_reason: Option<InvalidationReason>,
    upstream_satisfied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedDependencyObservation {
    Unique(CanonicalRevisionRow),
    Conflicting(Vec<CanonicalRevisionRow>),
}

fn resolve_grouped_dependency_rows(
    dependency_id: &str,
    rows: &BTreeSet<CanonicalRevisionRow>,
    supersessions: &[DependencyRevisionSupersession],
) -> Option<ResolvedDependencyObservation> {
    if rows.is_empty() {
        return None;
    }
    let ordered: Vec<CanonicalRevisionRow> = rows.iter().cloned().collect();
    if ordered.len() == 1 {
        return Some(ResolvedDependencyObservation::Unique(ordered[0].clone()));
    }

    // Build authorized supersession adjacency over observed rows for this dependency_id.
    // An edge `u -> v` means row `u` is explicitly superseded by row `v` with non-blank authority.
    let n = ordered.len();
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for sup in supersessions {
        if sup.dependency_id != dependency_id || !non_blank(&sup.authority_ref) {
            continue;
        }
        let from_indices: Vec<usize> = ordered
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (r.current_revision == sup.superseded_revision
                    && r.current_digest == sup.superseded_digest)
                    .then_some(i)
            })
            .collect();
        let to_indices: Vec<usize> = ordered
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (r.current_revision == sup.superseding_revision
                    && r.current_digest == sup.superseding_digest)
                    .then_some(i)
            })
            .collect();
        for &u in &from_indices {
            for &v in &to_indices {
                if u != v {
                    adj[u].insert(v);
                }
            }
        }
    }

    // Detect cycles in the supersession graph; cyclic supersession is a contradiction.
    // Also verify there is a UNIQUE maximal (non-superseded) element reachable from every other row.
    let maximal: Vec<usize> = (0..n).filter(|&i| adj[i].is_empty()).collect();
    if maximal.len() == 1 {
        let winner = maximal[0];
        let mut all_reach_winner = true;
        for start in 0..n {
            if start == winner {
                continue;
            }
            let mut visited = BTreeSet::new();
            let mut stack = vec![start];
            let mut reaches = false;
            let mut cycle = false;
            while let Some(curr) = stack.pop() {
                if curr == winner {
                    reaches = true;
                    continue;
                }
                if !visited.insert(curr) {
                    continue;
                }
                for &nxt in &adj[curr] {
                    if nxt == start {
                        cycle = true;
                    }
                    if !visited.contains(&nxt) {
                        stack.push(nxt);
                    }
                }
            }
            if !reaches || cycle {
                all_reach_winner = false;
                break;
            }
        }
        if all_reach_winner {
            return Some(ResolvedDependencyObservation::Unique(
                ordered[winner].clone(),
            ));
        }
    }

    Some(ResolvedDependencyObservation::Conflicting(ordered))
}

fn format_conflict_summary(rows: &[CanonicalRevisionRow]) -> (String, String) {
    let mut revs: Vec<String> = rows.iter().map(|r| r.current_revision.clone()).collect();
    revs.sort();
    revs.dedup();
    let mut digs: Vec<String> = rows.iter().map(|r| r.current_digest.clone()).collect();
    digs.sort();
    digs.dedup();
    (
        format!("conflict:[{}]", revs.join("|")),
        format!("conflict:[{}]", digs.join("|")),
    )
}

fn normalized_proof_record(proof: &DependentProofRecord) -> DependentProofRecord {
    let mut out = proof.clone();
    out.dependency_bindings.sort_by(|a, b| {
        a.dependency_id
            .cmp(&b.dependency_id)
            .then_with(|| a.bound_revision.cmp(&b.bound_revision))
            .then_with(|| a.bound_digest.cmp(&b.bound_digest))
    });
    out.dependency_bindings.dedup();
    out
}

/// Deterministically evaluate dependent proof invalidation across direct bindings and
/// transitive obligation dependencies (#2146, hardened by #2492).
///
/// - Distinguishes unknown coverage (`MissingDependencyCoverage`), contradiction
///   (`ConflictingDependencyRevision`), material drift (`MaterialDependencyDrift`), and
///   open blocking defect (`OpenBlockingDefect`).
/// - Order-invariant across all permutations of `current_revisions`, `open_defects`, and `proofs`.
/// - Exact repeats remain idempotent; valid explicit supersession takes precedence over delivery order.
/// - Withholds current credit (`still_applicable_proofs`) whenever any bound dependency is missing,
///   conflicting, drifted, unsatisfied, or targeted by an open blocking defect (even from another
///   `originating_obligation_id`), invalidating both direct and transitive obligations while
///   preserving historical evidence and unrelated proofs.
pub fn evaluate_dependent_proof_invalidation(
    current_candidate_revision: &str,
    obligation_dependencies: &BTreeMap<String, Vec<String>>,
    current_revisions: &[CurrentDependencyRevision],
    open_defects: &[DefectDispositionRecord],
    proofs: &[DependentProofRecord],
) -> DependentProofInvalidationReport {
    evaluate_dependent_proof_invalidation_with_options(
        current_candidate_revision,
        obligation_dependencies,
        current_revisions,
        open_defects,
        proofs,
        None,
        &[],
    )
}

/// Extended evaluator supporting delta resolution against a demonstrably complete base snapshot
/// and explicit authorized revision supersession precedence (#2492).
pub fn evaluate_dependent_proof_invalidation_with_options(
    current_candidate_revision: &str,
    obligation_dependencies: &BTreeMap<String, Vec<String>>,
    current_revisions: &[CurrentDependencyRevision],
    open_defects: &[DefectDispositionRecord],
    proofs: &[DependentProofRecord],
    complete_base: Option<&CompleteDependencyRevisionBase>,
    supersessions: &[DependencyRevisionSupersession],
) -> DependentProofInvalidationReport {
    // 1. Group current observations by dependency_id in a BTreeSet so exact repeats are
    //    idempotent and delivery order never alters resolution.
    let mut delta_grouped: BTreeMap<&str, BTreeSet<CanonicalRevisionRow>> = BTreeMap::new();
    for r in current_revisions {
        delta_grouped
            .entry(r.dependency_id.as_str())
            .or_default()
            .insert(CanonicalRevisionRow {
                current_revision: r.current_revision.clone(),
                current_digest: r.current_digest.clone(),
                change_reason: r.change_reason,
                upstream_satisfied: r.upstream_satisfied,
            });
    }

    let mut base_grouped: BTreeMap<&str, BTreeSet<CanonicalRevisionRow>> = BTreeMap::new();
    if let Some(base) = complete_base
        && base.complete
    {
        for r in &base.revisions {
            base_grouped
                .entry(r.dependency_id.as_str())
                .or_default()
                .insert(CanonicalRevisionRow {
                    current_revision: r.current_revision.clone(),
                    current_digest: r.current_digest.clone(),
                    change_reason: r.change_reason,
                    upstream_satisfied: r.upstream_satisfied,
                });
        }
    }

    // Merge demonstrably complete base with delta: keys present in delta override base
    // (still checked for internal contradiction or supersession); untouched keys inherit base.
    let mut all_dep_ids: BTreeSet<&str> = BTreeSet::new();
    all_dep_ids.extend(base_grouped.keys().copied());
    all_dep_ids.extend(delta_grouped.keys().copied());

    let mut resolved_revs: BTreeMap<String, ResolvedDependencyObservation> = BTreeMap::new();
    for dep_id in all_dep_ids {
        let rows = if let Some(d_rows) = delta_grouped.get(dep_id) {
            d_rows
        } else if let Some(b_rows) = base_grouped.get(dep_id) {
            b_rows
        } else {
            continue;
        };
        if let Some(obs) = resolve_grouped_dependency_rows(dep_id, rows, supersessions) {
            resolved_revs.insert(dep_id.to_string(), obs);
        }
    }

    // 2. Dependencies and obligations directly impacted by open blocking defects (order-invariant).
    let mut defect_impacted_deps: BTreeSet<String> = BTreeSet::new();
    let mut defect_impacted_obligations: BTreeSet<String> = BTreeSet::new();
    for defect in open_defects {
        if defect.is_open_blocking() {
            if non_blank(&defect.affected_dependency) {
                defect_impacted_deps.insert(defect.affected_dependency.clone());
            }
            if non_blank(&defect.owning_boundary) {
                defect_impacted_deps.insert(defect.owning_boundary.clone());
            }
            if non_blank(&defect.originating_obligation_id) {
                defect_impacted_obligations.insert(defect.originating_obligation_id.clone());
            }
        }
    }

    // 3. Normalize proofs deterministically and detect same-ID conflicting proof records (#2492).
    let mut normalized_proofs: Vec<DependentProofRecord> =
        proofs.iter().map(normalized_proof_record).collect();
    normalized_proofs.sort_by(|a, b| {
        a.proof_id.cmp(&b.proof_id).then_with(|| {
            let aj = serde_json::to_string(a).unwrap_or_default();
            let bj = serde_json::to_string(b).unwrap_or_default();
            aj.cmp(&bj)
        })
    });
    normalized_proofs.dedup();

    let mut proof_id_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for p in &normalized_proofs {
        *proof_id_counts.entry(p.proof_id.as_str()).or_insert(0) += 1;
    }
    let conflicting_proof_ids: BTreeSet<String> = proof_id_counts
        .into_iter()
        .filter_map(|(pid, count)| (count > 1).then_some(pid.to_string()))
        .collect();

    // 4. Identify directly invalidated obligations so transitive dependents cannot remain green.
    let mut directly_drifted_obligations: BTreeSet<String> = defect_impacted_obligations.clone();
    for (dep_id, obs) in &resolved_revs {
        match obs {
            ResolvedDependencyObservation::Unique(r) if !r.upstream_satisfied => {
                directly_drifted_obligations.insert(dep_id.clone());
            }
            ResolvedDependencyObservation::Conflicting(_) => {
                directly_drifted_obligations.insert(dep_id.clone());
            }
            ResolvedDependencyObservation::Unique(_) => {}
        }
    }
    for proof in &normalized_proofs {
        if !proof.passed
            || proof.candidate_revision != current_candidate_revision
            || conflicting_proof_ids.contains(&proof.proof_id)
        {
            directly_drifted_obligations.insert(proof.obligation_id.clone());
        }
        for binding in &proof.dependency_bindings {
            if defect_impacted_deps.contains(&binding.dependency_id) {
                directly_drifted_obligations.insert(proof.obligation_id.clone());
            }
            match resolved_revs.get(&binding.dependency_id) {
                None | Some(ResolvedDependencyObservation::Conflicting(_)) => {
                    directly_drifted_obligations.insert(proof.obligation_id.clone());
                }
                Some(ResolvedDependencyObservation::Unique(current))
                    if !current.upstream_satisfied
                        || current.current_revision != binding.bound_revision
                        || current.current_digest != binding.bound_digest =>
                {
                    directly_drifted_obligations.insert(proof.obligation_id.clone());
                }
                Some(ResolvedDependencyObservation::Unique(_)) => {}
            }
        }
    }

    let mut raw_invalidated: Vec<(DependentProofRecord, Vec<DependencyDriftDetail>)> = Vec::new();
    let mut still_applicable_proofs = Vec::new();
    let mut falsely_green_refused = Vec::new();

    for proof in &normalized_proofs {
        let mut drifts: Vec<DependencyDriftDetail> = Vec::new();

        // 0. Conflicting distinct proof records sharing the same proof_id cannot earn current credit.
        if conflicting_proof_ids.contains(&proof.proof_id) {
            drifts.push(DependencyDriftDetail {
                dependency_id: format!("proof:{}", proof.proof_id),
                bound_revision: proof.candidate_revision.clone(),
                bound_digest: proof.evidence_ref.clone(),
                current_revision: "conflicting_proof_records".to_string(),
                current_digest: "conflicting_proof_records".to_string(),
                reason: InvalidationReason::ConflictingDependencyRevision,
                disposition: DependencyDriftDisposition::ConflictingDependencyRevision,
            });
        }

        // 1. Candidate revision movement invalidates proof earned on a prior candidate.
        if proof.candidate_revision != current_candidate_revision {
            drifts.push(DependencyDriftDetail {
                dependency_id: format!("candidate:{}", proof.obligation_id),
                bound_revision: proof.candidate_revision.clone(),
                bound_digest: proof.evidence_ref.clone(),
                current_revision: current_candidate_revision.to_string(),
                current_digest: current_candidate_revision.to_string(),
                reason: InvalidationReason::SourceChanged,
                disposition: DependencyDriftDisposition::MaterialDependencyDrift,
            });
        }

        // 2. Direct dependency bindings: missing coverage, contradiction, material drift,
        //    AND open blocking defect (even when v1 matches and originating obligation differs!).
        for binding in &proof.dependency_bindings {
            let has_open_defect = defect_impacted_deps.contains(&binding.dependency_id);
            match resolved_revs.get(&binding.dependency_id) {
                None => {
                    drifts.push(DependencyDriftDetail {
                        dependency_id: binding.dependency_id.clone(),
                        bound_revision: binding.bound_revision.clone(),
                        bound_digest: binding.bound_digest.clone(),
                        current_revision: "missing_coverage".to_string(),
                        current_digest: "missing_coverage".to_string(),
                        reason: InvalidationReason::MissingDependencyCoverage,
                        disposition: DependencyDriftDisposition::MissingDependencyCoverage,
                    });
                    if has_open_defect {
                        drifts.push(DependencyDriftDetail {
                            dependency_id: binding.dependency_id.clone(),
                            bound_revision: binding.bound_revision.clone(),
                            bound_digest: binding.bound_digest.clone(),
                            current_revision: "defect_open".to_string(),
                            current_digest: "defect_open".to_string(),
                            reason: InvalidationReason::OpenBlockingDefect,
                            disposition: DependencyDriftDisposition::OpenBlockingDefect,
                        });
                    }
                }
                Some(ResolvedDependencyObservation::Conflicting(rows)) => {
                    let (conflict_rev, conflict_dig) = format_conflict_summary(rows);
                    drifts.push(DependencyDriftDetail {
                        dependency_id: binding.dependency_id.clone(),
                        bound_revision: binding.bound_revision.clone(),
                        bound_digest: binding.bound_digest.clone(),
                        current_revision: conflict_rev.clone(),
                        current_digest: conflict_dig.clone(),
                        reason: InvalidationReason::ConflictingDependencyRevision,
                        disposition: DependencyDriftDisposition::ConflictingDependencyRevision,
                    });
                    if has_open_defect {
                        drifts.push(DependencyDriftDetail {
                            dependency_id: binding.dependency_id.clone(),
                            bound_revision: binding.bound_revision.clone(),
                            bound_digest: binding.bound_digest.clone(),
                            current_revision: conflict_rev,
                            current_digest: conflict_dig,
                            reason: InvalidationReason::OpenBlockingDefect,
                            disposition: DependencyDriftDisposition::OpenBlockingDefect,
                        });
                    }
                }
                Some(ResolvedDependencyObservation::Unique(current)) => {
                    let drifted = current.current_revision != binding.bound_revision
                        || current.current_digest != binding.bound_digest
                        || !current.upstream_satisfied;
                    if drifted {
                        let reason = current
                            .change_reason
                            .unwrap_or(InvalidationReason::MaterialDependencyDrift);
                        drifts.push(DependencyDriftDetail {
                            dependency_id: binding.dependency_id.clone(),
                            bound_revision: binding.bound_revision.clone(),
                            bound_digest: binding.bound_digest.clone(),
                            current_revision: current.current_revision.clone(),
                            current_digest: current.current_digest.clone(),
                            reason,
                            disposition: DependencyDriftDisposition::MaterialDependencyDrift,
                        });
                    }
                    if has_open_defect {
                        drifts.push(DependencyDriftDetail {
                            dependency_id: binding.dependency_id.clone(),
                            bound_revision: binding.bound_revision.clone(),
                            bound_digest: binding.bound_digest.clone(),
                            current_revision: current.current_revision.clone(),
                            current_digest: current.current_digest.clone(),
                            reason: InvalidationReason::OpenBlockingDefect,
                            disposition: DependencyDriftDisposition::OpenBlockingDefect,
                        });
                    }
                }
            }
        }

        // 3. Direct open blocking defect on this obligation itself.
        if defect_impacted_obligations.contains(&proof.obligation_id) {
            drifts.push(DependencyDriftDetail {
                dependency_id: proof.obligation_id.clone(),
                bound_revision: proof.candidate_revision.clone(),
                bound_digest: proof.evidence_ref.clone(),
                current_revision: "defect_open".to_string(),
                current_digest: "defect_open".to_string(),
                reason: InvalidationReason::OpenBlockingDefect,
                disposition: DependencyDriftDisposition::OpenBlockingDefect,
            });
        }

        // 4. Transitive upstream obligations in the dependency DAG.
        let transitive =
            collect_transitive_dependencies(&proof.obligation_id, obligation_dependencies);
        for upstream in transitive {
            if directly_drifted_obligations.contains(&upstream)
                || defect_impacted_deps.contains(&upstream)
            {
                let has_upstream_defect = defect_impacted_deps.contains(&upstream)
                    || defect_impacted_obligations.contains(&upstream);
                let (cur_rev, cur_dig, reason, disposition) = match resolved_revs.get(&upstream) {
                    Some(ResolvedDependencyObservation::Unique(r)) => {
                        let (rsn, disp) = if has_upstream_defect {
                            (
                                r.change_reason
                                    .unwrap_or(InvalidationReason::OpenBlockingDefect),
                                DependencyDriftDisposition::OpenBlockingDefect,
                            )
                        } else {
                            (
                                r.change_reason
                                    .unwrap_or(InvalidationReason::MaterialDependencyDrift),
                                DependencyDriftDisposition::MaterialDependencyDrift,
                            )
                        };
                        (
                            r.current_revision.clone(),
                            r.current_digest.clone(),
                            rsn,
                            disp,
                        )
                    }
                    Some(ResolvedDependencyObservation::Conflicting(rows)) => {
                        let (c_rev, c_dig) = format_conflict_summary(rows);
                        (
                            c_rev,
                            c_dig,
                            InvalidationReason::ConflictingDependencyRevision,
                            DependencyDriftDisposition::ConflictingDependencyRevision,
                        )
                    }
                    None => {
                        if has_upstream_defect {
                            (
                                "defect_open".to_string(),
                                "defect_open".to_string(),
                                InvalidationReason::OpenBlockingDefect,
                                DependencyDriftDisposition::OpenBlockingDefect,
                            )
                        } else {
                            (
                                "upstream_unsatisfied".to_string(),
                                "upstream_unsatisfied".to_string(),
                                InvalidationReason::MaterialDependencyDrift,
                                DependencyDriftDisposition::MaterialDependencyDrift,
                            )
                        }
                    }
                };
                if !drifts.iter().any(|d| d.dependency_id == upstream) {
                    drifts.push(DependencyDriftDetail {
                        dependency_id: upstream,
                        bound_revision: proof.candidate_revision.clone(),
                        bound_digest: proof.evidence_ref.clone(),
                        current_revision: cur_rev,
                        current_digest: cur_dig,
                        reason,
                        disposition,
                    });
                }
            }
        }

        drifts.sort();
        drifts.dedup();

        if !drifts.is_empty() {
            if proof.passed {
                falsely_green_refused.push(proof.proof_id.clone());
            }
            raw_invalidated.push((proof.clone(), drifts));
        } else if proof.passed {
            still_applicable_proofs.push(proof.proof_id.clone());
        }
    }

    let invalidated_obligations: BTreeSet<String> = raw_invalidated
        .iter()
        .map(|(p, _)| p.obligation_id.clone())
        .collect();
    let ranks = topological_rerun_ranks(&invalidated_obligations, obligation_dependencies);

    let mut invalidated_proofs: Vec<InvalidatedProofEntry> = raw_invalidated
        .into_iter()
        .map(|(proof, drifts)| {
            let rank = ranks
                .get(&proof.obligation_id)
                .copied()
                .unwrap_or(usize::MAX);
            InvalidatedProofEntry {
                proof_id: proof.proof_id,
                obligation_id: proof.obligation_id,
                task_id: proof.task_id,
                invalidating_dependencies: drifts,
                preserved_historical_evidence_ref: proof.evidence_ref,
                rerun_order_rank: rank,
            }
        })
        .collect();
    invalidated_proofs.sort_by(|a, b| {
        a.rerun_order_rank
            .cmp(&b.rerun_order_rank)
            .then(a.obligation_id.cmp(&b.obligation_id))
            .then(a.proof_id.cmp(&b.proof_id))
            .then(
                a.preserved_historical_evidence_ref
                    .cmp(&b.preserved_historical_evidence_ref),
            )
    });

    still_applicable_proofs.sort();
    still_applicable_proofs.dedup();
    falsely_green_refused.sort();
    falsely_green_refused.dedup();

    let mut rerun_order: Vec<String> = Vec::new();
    for entry in &invalidated_proofs {
        if !rerun_order.contains(&entry.obligation_id) {
            rerun_order.push(entry.obligation_id.clone());
        }
    }

    let historical_evidence_preserved_count = invalidated_proofs
        .iter()
        .filter(|e| non_blank(&e.preserved_historical_evidence_ref))
        .count();

    let readiness_blocked = !invalidated_proofs.is_empty()
        || !conflicting_proof_ids.is_empty()
        || normalized_proofs.iter().any(|p| !p.passed)
        || open_defects
            .iter()
            .any(DefectDispositionRecord::is_open_blocking);

    let digest_material = serde_json::to_string(&(
        DEPENDENT_PROOF_INVALIDATION_SCHEMA,
        current_candidate_revision,
        &invalidated_proofs,
        &still_applicable_proofs,
        &rerun_order,
        readiness_blocked,
    ))
    .unwrap_or_default();

    DependentProofInvalidationReport {
        schema: DEPENDENT_PROOF_INVALIDATION_SCHEMA.to_string(),
        current_candidate_revision: current_candidate_revision.to_string(),
        invalidated_proofs,
        still_applicable_proofs,
        rerun_order,
        readiness_blocked,
        falsely_green_refused,
        historical_evidence_preserved_count,
        report_digest: format!("sha256:{}", sha256_str(&digest_material)),
    }
}

/// Project dependent proof invalidations and open blocking defect dispositions onto an
/// existing [`DerivedObligationLedger`] without discarding unaffected obligations.
pub fn apply_dependent_invalidation_to_ledger(
    ledger: &DerivedObligationLedger,
    report: &DependentProofInvalidationReport,
    open_defects: &[DefectDispositionRecord],
) -> DerivedObligationLedger {
    let mut updated = ledger.clone();

    let mut reasons_by_obligation: BTreeMap<String, Vec<InvalidationReason>> = BTreeMap::new();
    for entry in &report.invalidated_proofs {
        let bucket = reasons_by_obligation
            .entry(entry.obligation_id.clone())
            .or_default();
        for drift in &entry.invalidating_dependencies {
            bucket.push(drift.reason);
        }
    }

    let mut open_defect_by_obligation: BTreeMap<String, &DefectDispositionRecord> = BTreeMap::new();
    for defect in open_defects {
        if defect.is_open_blocking() {
            open_defect_by_obligation
                .entry(defect.originating_obligation_id.clone())
                .or_insert(defect);
        }
    }

    for item in &mut updated.items {
        if let Some(new_reasons) = reasons_by_obligation.get(&item.obligation_id) {
            item.invalidations.extend(new_reasons.iter().copied());
            item.invalidations.sort();
            item.invalidations.dedup();
            if item.status == DerivedObligationStatus::Satisfied {
                item.status = DerivedObligationStatus::Stale;
                item.next_admissible_action = format!(
                    "Re-earn proof for '{}' against reconciled candidate '{}' in dependency order.",
                    item.obligation_id, report.current_candidate_revision
                );
            }
        }
        if let Some(defect) = open_defect_by_obligation.get(&item.obligation_id) {
            if !item
                .invalidations
                .contains(&InvalidationReason::OwningBoundaryDefectOpen)
            {
                item.invalidations
                    .push(InvalidationReason::OwningBoundaryDefectOpen);
                item.invalidations.sort();
                item.invalidations.dedup();
            }
            if defect
                .unresolved_authority
                .as_deref()
                .is_some_and(non_blank)
            {
                item.status = DerivedObligationStatus::HumanRequired;
                item.next_admissible_action = format!(
                    "Resolve authority '{}' and reconcile defect '{}' at owning boundary '{}'.",
                    defect.unresolved_authority.as_deref().unwrap_or_default(),
                    defect.defect_id,
                    defect.owning_boundary
                );
            } else if item.status == DerivedObligationStatus::Satisfied {
                item.status = DerivedObligationStatus::Stale;
                item.next_admissible_action = format!(
                    "Reconcile defect '{}' at owning boundary '{}' (owner '{}') and re-verify '{}'.",
                    defect.defect_id,
                    defect.owning_boundary,
                    defect.authorized_owner,
                    item.obligation_id
                );
            }
        }
    }

    updated.conservation_unsatisfied = updated
        .items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Conservation
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    updated.consistency_unsatisfied = updated
        .items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Consistency
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    updated.proof_unsatisfied = updated
        .items
        .iter()
        .filter(|i| {
            i.category == ObligationCategory::Proof
                && i.status != DerivedObligationStatus::Satisfied
        })
        .count();
    updated.ready = !updated.items.is_empty()
        && updated
            .items
            .iter()
            .all(|i| i.status == DerivedObligationStatus::Satisfied);
    let fp_material = serde_json::to_string(&updated.items).unwrap_or_default();
    updated.state_fingerprint = sha256_str(&fp_material);
    updated
}

/// Classification of an inspected distributed-flag / lifecycle state combination.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleFindingKind {
    /// Reproducible invalid, contradictory, or stuck state that cannot legally progress.
    ContradictoryOrStuckState,
    /// Legitimate delayed, reordered, or interrupted transition awaiting resolution/readback.
    LegitimateDelayedOrInterruptedTransition,
    /// Non-blocking stylistic/structural observation with no behavioral failure (negative control).
    AdvisoryStylisticObservation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LifecycleFinding {
    pub finding_id: String,
    pub surface: String,
    pub kind: LifecycleFindingKind,
    pub blocking: bool,
    pub requires_rewrite: bool,
    pub observed_failure: String,
    pub recommended_scope: DefectScopeDisposition,
    pub owning_boundary: String,
    pub legal_recovery_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LifecycleAssessmentReport {
    pub schema: String,
    pub surface: String,
    pub healthy: bool,
    pub blocking_findings: usize,
    pub delayed_transitions: usize,
    pub advisory_observations: usize,
    pub findings: Vec<LifecycleFinding>,
}

/// Evaluate and persist an evidence-backed local, structural, or advisory defect disposition
/// onto the active `.decapod/governance.json` plan section (#2146).
pub fn record_governed_plan_defect_disposition(
    project_root: &Path,
    req: &BoundaryReconciliationRequest,
) -> Result<BoundaryReconciliationVerdict, crate::core::error::DecapodError> {
    crate::plan_governance::record_plan_defect_disposition(project_root, req)
        .map(|(_, verdict)| verdict)
}

pub use crate::plan_governance::{
    AcceptanceCriterion, CriterionAuthority, CriterionProofRecordInput, CriterionRevision,
    DeclareAcceptanceCriterionInput, EvidenceProducerClass, ReviseAcceptanceCriterionInput,
};

/// Predeclare a versioned acceptance criterion on the persisted governed plan (#2036).
pub fn declare_governed_plan_criterion(
    project_root: &Path,
    input: DeclareAcceptanceCriterionInput,
) -> Result<Vec<AcceptanceCriterion>, crate::core::error::DecapodError> {
    crate::plan_governance::declare_acceptance_criterion(project_root, input)
        .map(|plan| plan.acceptance_criteria)
}

/// Record executed proof for an exact version of a governed plan acceptance criterion (#2036).
pub fn record_governed_plan_criterion_proof(
    project_root: &Path,
    input: CriterionProofRecordInput,
) -> Result<Vec<AcceptanceCriterion>, crate::core::error::DecapodError> {
    crate::plan_governance::record_criterion_proof(project_root, input)
        .map(|plan| plan.acceptance_criteria)
}

/// Apply a versioned discovery-driven revision to a governed plan acceptance criterion (#2036).
pub fn revise_governed_plan_criterion(
    project_root: &Path,
    input: ReviseAcceptanceCriterionInput,
) -> Result<Vec<AcceptanceCriterion>, crate::core::error::DecapodError> {
    crate::plan_governance::revise_acceptance_criterion(project_root, input)
        .map(|plan| plan.acceptance_criteria)
}

/// Assess independent lifecycle flags on the persisted `.decapod/governance.json` plan section (#2146).
pub fn assess_governed_plan_lifecycle_at(
    project_root: &Path,
) -> Result<LifecycleAssessmentReport, crate::core::error::DecapodError> {
    let plan = crate::plan_governance::load_plan(project_root)?.ok_or_else(|| {
        crate::core::error::DecapodError::ValidationError(
            "Plan artifact is missing; cannot assess governed plan lifecycle.".into(),
        )
    })?;
    Ok(assess_governed_plan_lifecycle(&plan))
}

/// Assess independent lifecycle flags on an existing [`crate::plan_governance::GovernedPlan`]
/// (`state`, `phases[*].entered`, `phases[*].completed`, gate satisfaction, timestamps).
///
/// Distinguishes reproducible contradictory/stuck combinations from legitimate in-flight
/// transitions and non-blocking stylistic redundancy (negative control against unnecessary rewrite).
pub(crate) fn assess_governed_plan_lifecycle(
    plan: &crate::plan_governance::GovernedPlan,
) -> LifecycleAssessmentReport {
    let mut findings = Vec::new();

    let active_phases: Vec<&str> = plan
        .phases
        .iter()
        .filter(|p| p.entered && !p.completed)
        .map(|p| p.id.as_str())
        .collect();
    if active_phases.len() > 1 {
        findings.push(LifecycleFinding {
            finding_id: "plan:simultaneous_active_phases".to_string(),
            surface: "plan_governance::GovernedPlan".to_string(),
            kind: LifecycleFindingKind::ContradictoryOrStuckState,
            blocking: true,
            requires_rewrite: true,
            observed_failure: format!(
                "Multiple phases simultaneously active ({:?}); exclusive phase lock prevents legal transition.",
                active_phases
            ),
            recommended_scope: DefectScopeDisposition::StructuralBoundary,
            owning_boundary: "plan_governance::validate_phase_contract".to_string(),
            legal_recovery_action:
                "Reconcile plan contract via `patch_plan` to invalidate stale phase flags, then re-approve and replay phases in declaration order."
                    .to_string(),
        });
    }

    for (idx, phase) in plan.phases.iter().enumerate() {
        if phase.completed && !phase.entered {
            findings.push(LifecycleFinding {
                finding_id: format!("plan:phase_completed_without_entry:{}", phase.id),
                surface: "plan_governance::Phase".to_string(),
                kind: LifecycleFindingKind::ContradictoryOrStuckState,
                blocking: true,
                requires_rewrite: true,
                observed_failure: format!(
                    "Phase '{}' has completed=true while entered=false.",
                    phase.id
                ),
                recommended_scope: DefectScopeDisposition::StructuralBoundary,
                owning_boundary: "plan_governance::validate_phase_contract".to_string(),
                legal_recovery_action:
                    "Invalidate plan acceptance and replay phase entry before completion."
                        .to_string(),
            });
        }

        if phase.entered && plan.phases[..idx].iter().any(|prev| !prev.completed) {
            let incomplete_prev: Vec<&str> = plan.phases[..idx]
                .iter()
                .filter(|prev| !prev.completed)
                .map(|prev| prev.id.as_str())
                .collect();
            findings.push(LifecycleFinding {
                finding_id: format!("plan:out_of_order_phase_activation:{}", phase.id),
                surface: "plan_governance::Phase".to_string(),
                kind: LifecycleFindingKind::ContradictoryOrStuckState,
                blocking: true,
                requires_rewrite: true,
                observed_failure: format!(
                    "Phase '{}' is entered while earlier phase(s) {:?} are incomplete; entering earlier phases fails with PHASE_LOCKED.",
                    phase.id, incomplete_prev
                ),
                recommended_scope: DefectScopeDisposition::StructuralBoundary,
                owning_boundary: "plan_governance::validate_phase_contract".to_string(),
                legal_recovery_action:
                    "Revise plan via `patch_plan` (resetting phase flags to Draft), re-approve, and enter/complete phases in order."
                        .to_string(),
            });
        }

        if phase.entered && phase.entry_gates.iter().any(|g| !g.satisfied) {
            findings.push(LifecycleFinding {
                finding_id: format!("plan:entered_phase_unsatisfied_entry_gate:{}", phase.id),
                surface: "plan_governance::Phase".to_string(),
                kind: LifecycleFindingKind::ContradictoryOrStuckState,
                blocking: true,
                requires_rewrite: true,
                observed_failure: format!(
                    "Phase '{}' has entered=true while one or more entry_gates remain unsatisfied.",
                    phase.id
                ),
                recommended_scope: DefectScopeDisposition::StructuralBoundary,
                owning_boundary: "plan_governance::validate_phase_contract".to_string(),
                legal_recovery_action:
                    "Satisfy missing entry gates after revising/re-approving the plan contract before phase completion."
                        .to_string(),
            });
        }

        // Legitimate interrupted/in-progress transition: single active phase awaiting exit gates.
        if phase.entered
            && !phase.completed
            && active_phases.len() == 1
            && phase.entry_gates.iter().all(|g| g.satisfied)
            && plan.phases[..idx].iter().all(|prev| prev.completed)
        {
            findings.push(LifecycleFinding {
                finding_id: format!("plan:in_progress_phase:{}", phase.id),
                surface: "plan_governance::Phase".to_string(),
                kind: LifecycleFindingKind::LegitimateDelayedOrInterruptedTransition,
                blocking: false,
                requires_rewrite: false,
                observed_failure: format!(
                    "Phase '{}' is legitimately active and interrupted/in-flight awaiting exit gate satisfaction and completion.",
                    phase.id
                ),
                recommended_scope: DefectScopeDisposition::LocalImplementation,
                owning_boundary: format!("plan_phase:{}", phase.id),
                legal_recovery_action: format!(
                    "Read back active phase '{}', satisfy remaining exit gates, and call `complete_phase`.",
                    phase.id
                ),
            });
        }

        // Negative control: redundant timestamp/flag symmetry (e.g. `entered=true` with `entered_at=None`
        // when no behavioral gate is broken) is an advisory stylistic observation, NOT a blocking defect.
        if phase.entered && phase.entered_at.is_none() {
            findings.push(LifecycleFinding {
                finding_id: format!("plan:advisory_missing_entered_at:{}", phase.id),
                surface: "plan_governance::Phase".to_string(),
                kind: LifecycleFindingKind::AdvisoryStylisticObservation,
                blocking: false,
                requires_rewrite: false,
                observed_failure: format!(
                    "Phase '{}' has entered=true with entered_at=None; informational timestamp redundancy causes no transition lock.",
                    phase.id
                ),
                recommended_scope: DefectScopeDisposition::AdvisoryObservation,
                owning_boundary: "plan_governance::Phase".to_string(),
                legal_recovery_action:
                    "No rewrite required; retain existing authoritative representation."
                        .to_string(),
            });
        }
    }

    let blocking_findings = findings.iter().filter(|f| f.blocking).count();
    let delayed_transitions = findings
        .iter()
        .filter(|f| f.kind == LifecycleFindingKind::LegitimateDelayedOrInterruptedTransition)
        .count();
    let advisory_observations = findings
        .iter()
        .filter(|f| f.kind == LifecycleFindingKind::AdvisoryStylisticObservation)
        .count();

    LifecycleAssessmentReport {
        schema: LIFECYCLE_ASSESSMENT_SCHEMA.to_string(),
        surface: "plan_governance::GovernedPlan".to_string(),
        healthy: blocking_findings == 0,
        blocking_findings,
        delayed_transitions,
        advisory_observations,
        findings,
    }
}

/// Assess governed obligation lifecycle flag combinations (`async_effect`,
/// `requires_human_authority`, `evidence_passed`, `cached_status_only`, `model_declared_done`).
pub fn assess_obligation_lifecycle(inputs: &[ObligationInput]) -> LifecycleAssessmentReport {
    let mut findings = Vec::new();

    for input in inputs {
        if let Some(effect) = &input.async_effect {
            match effect.state {
                AsyncEffectState::Pending | AsyncEffectState::Indeterminate => {
                    findings.push(LifecycleFinding {
                        finding_id: format!("obligation:async_delayed:{}", input.obligation_id),
                        surface: "obligation_ledger::ObligationInput".to_string(),
                        kind: LifecycleFindingKind::LegitimateDelayedOrInterruptedTransition,
                        blocking: false,
                        requires_rewrite: false,
                        observed_failure: format!(
                            "Obligation '{}' has delayed/interrupted async effect '{}' in state {:?}; completion remains withheld until authoritative observation.",
                            input.obligation_id, effect.effect_id, effect.state
                        ),
                        recommended_scope: DefectScopeDisposition::LocalImplementation,
                        owning_boundary: input.owner.clone(),
                        legal_recovery_action: input.next_admissible_action.clone(),
                    });
                }
                AsyncEffectState::ObservedSucceeded
                    if input.requires_human_authority && !input.evidence_passed =>
                {
                    findings.push(LifecycleFinding {
                        finding_id: format!(
                            "obligation:async_succeeded_authority_pending:{}",
                            input.obligation_id
                        ),
                        surface: "obligation_ledger::ObligationInput".to_string(),
                        kind: LifecycleFindingKind::LegitimateDelayedOrInterruptedTransition,
                        blocking: false,
                        requires_rewrite: false,
                        observed_failure: format!(
                            "Async effect '{}' observed succeeded before human authority evidence was recorded; obligation '{}' remains HumanRequired.",
                            effect.effect_id, input.obligation_id
                        ),
                        recommended_scope: DefectScopeDisposition::StructuralBoundary,
                        owning_boundary: input.owner.clone(),
                        legal_recovery_action: input.next_admissible_action.clone(),
                    });
                }
                _ => {}
            }
        }

        if input.evidence_passed && input.evidence_ref.is_none() {
            findings.push(LifecycleFinding {
                finding_id: format!("obligation:passed_without_ref:{}", input.obligation_id),
                surface: "obligation_ledger::ObligationInput".to_string(),
                kind: LifecycleFindingKind::ContradictoryOrStuckState,
                blocking: true,
                requires_rewrite: true,
                observed_failure: format!(
                    "Obligation '{}' asserts evidence_passed=true with evidence_ref=None.",
                    input.obligation_id
                ),
                recommended_scope: DefectScopeDisposition::LocalImplementation,
                owning_boundary: input.owner.clone(),
                legal_recovery_action:
                    "Attach verifiable evidence_ref from actual execution output or keep status Unsatisfied."
                        .to_string(),
            });
        }

        // Advisory negative control: redundant `model_declared_done=true` alongside real passing proof
        // has no behavioral consequence because `derive_obligation_ledger` ignores declarations.
        if input.model_declared_done
            && input.evidence_passed
            && input.evidence_ref.is_some()
            && !input.cached_status_only
            && input.invalidations.is_empty()
        {
            findings.push(LifecycleFinding {
                finding_id: format!(
                    "obligation:advisory_redundant_declaration:{}",
                    input.obligation_id
                ),
                surface: "obligation_ledger::ObligationInput".to_string(),
                kind: LifecycleFindingKind::AdvisoryStylisticObservation,
                blocking: false,
                requires_rewrite: false,
                observed_failure: format!(
                    "Obligation '{}' carries redundant model_declared_done=true alongside verified evidence_ref; ignored by ledger derivation.",
                    input.obligation_id
                ),
                recommended_scope: DefectScopeDisposition::AdvisoryObservation,
                owning_boundary: "obligation_ledger::derive_obligation_ledger".to_string(),
                legal_recovery_action:
                    "No rewrite required; authoritative proof evidence governs status."
                        .to_string(),
            });
        }
    }

    let blocking_findings = findings.iter().filter(|f| f.blocking).count();
    let delayed_transitions = findings
        .iter()
        .filter(|f| f.kind == LifecycleFindingKind::LegitimateDelayedOrInterruptedTransition)
        .count();
    let advisory_observations = findings
        .iter()
        .filter(|f| f.kind == LifecycleFindingKind::AdvisoryStylisticObservation)
        .count();

    LifecycleAssessmentReport {
        schema: LIFECYCLE_ASSESSMENT_SCHEMA.to_string(),
        surface: "obligation_ledger::ObligationInput".to_string(),
        healthy: blocking_findings == 0,
        blocking_findings,
        delayed_transitions,
        advisory_observations,
        findings,
    }
}

// ============================================================================
// #2631: Compaction- & Replacement-Resistant Bounded Obligation Recovery
// ============================================================================

pub const OBLIGATION_RECOVERY_SCHEMA: &str = "decapod.obligation-recovery.v1";

/// Untrusted transcript or log hint strictly separated from verified governed state (#2631).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptHint {
    pub source_ref: String,
    pub claimed_text: String,
    /// Unconditionally ignored for authority or obligation discharge.
    pub claims_completion: bool,
}

/// Authoritative governed snapshot reconstructed without host hooks or external memory (#2631).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGovernedState {
    pub observed_revision: String,
    pub policy_digest: String,
    pub custody_actor: String,
    pub custody_generation: u64,
    pub scope: String,
    pub scoped_intent: String,
    pub applicable_constraints: Vec<String>,
    /// If `false`, mandatory constraints could not be established; dependent actions MUST fail closed.
    pub mandatory_constraints_established: bool,
    pub open_questions: Vec<String>,
    pub rejected_approaches: Vec<String>,
    pub obligations: Vec<ObligationInput>,
    pub invalidated_proofs: Vec<String>,
    pub outstanding_checks: Vec<String>,
}

/// Bounded, revision-anchored pagination request for obligation recovery (#2631, #2579).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationRecoveryQuery {
    /// Strict byte budget for the serialized response page (forces deterministic pagination when small).
    pub max_bytes: usize,
    /// Optional deterministic cursor returned by a previous page (`rev:<observed_revision>:offset:<n>`).
    pub cursor: Option<String>,
    /// Optional untrusted transcript hints (recorded as non-authoritative, never discharging obligations).
    pub transcript_hints: Vec<TranscriptHint>,
}

/// Single recovered obligation with stable record/revision citation and next admissible action (#2631).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveredObligationItem {
    pub obligation_id: String,
    pub category: ObligationCategory,
    pub status: DerivedObligationStatus,
    pub blocking: bool,
    pub blocking_reason: String,
    pub invalidated_reasons: Vec<InvalidationReason>,
    pub source_ref: String,
    pub next_admissible_action: String,
}

/// Bounded, read-only, deterministic obligation recovery page (#2631, #2579).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationRecoveryPage {
    pub schema: String,
    pub observed_revision: String,
    pub policy_digest: String,
    pub custody_actor: String,
    pub custody_generation: u64,
    pub scope: String,
    pub scoped_intent: String,
    pub applicable_constraints: Vec<String>,
    pub open_questions: Vec<String>,
    pub rejected_approaches: Vec<String>,
    pub obligations: Vec<RecoveredObligationItem>,
    pub invalidated_proofs: Vec<String>,
    pub outstanding_checks: Vec<String>,
    pub next_admissible_action: String,
    pub verified_state_separated_from_hints: bool,
    pub transcript_hints_ignored_for_authority: Vec<String>,
    pub incomplete_recovery: bool,
    pub incomplete_reasons: Vec<String>,
    /// Fail-closed: NEVER true when mandatory constraints are missing, truncated, or blockers remain.
    pub dependent_action_permitted: bool,
    pub truncated: bool,
    pub next_cursor: Option<String>,
    pub page_bytes: usize,
    pub total_open_obligations: usize,
}

fn parse_recovery_cursor(cursor: &str, expected_rev: &str) -> Result<usize, String> {
    let rest = cursor
        .strip_prefix("rev:")
        .ok_or_else(|| "invalid_cursor_format".to_string())?;
    let (rev, off_str) = rest
        .split_once(":offset:")
        .ok_or_else(|| "invalid_cursor_format".to_string())?;
    if rev != expected_rev {
        return Err(format!(
            "stale_cursor_revision: cursor bound to '{rev}', current revision is '{expected_rev}'"
        ));
    }
    off_str
        .parse::<usize>()
        .map_err(|_| "invalid_cursor_offset".to_string())
}

fn format_recovery_cursor(rev: &str, offset: usize) -> String {
    format!("rev:{rev}:offset:{offset}")
}

/// Pure, read-only, idempotent obligation reconstruction across repeated compactions and
/// cold agent replacement (#2631, #2579).
///
/// Guarantees:
/// - Age, compaction, assistant prose, forged completions in logs, attempted commands, and
///   issue closure alone NEVER discharge obligations (`derive_obligation_ledger` requires
///   verified current-revision evidence and zero active invalidations).
/// - Blockers are ordered deterministically before non-blocking items.
/// - Serialized output obeys `max_bytes` with a revision-anchored `next_cursor`.
/// - No truncation or missing constraint may ever imply readiness (`dependent_action_permitted = false`).
pub fn recover_obligations_paginated(
    state: &LiveGovernedState,
    query: &ObligationRecoveryQuery,
) -> Result<ObligationRecoveryPage, String> {
    let start_offset = match query.cursor.as_deref() {
        Some(c) => parse_recovery_cursor(c, &state.observed_revision)?,
        None => 0,
    };

    // Derive authoritative ledger strictly from governed inputs (ignores `model_declared_done` & `cached_status_only`).
    let ledger = derive_obligation_ledger(None, None, &state.obligations);

    // Collect all unresolved/open obligations, prioritized blocker-first with deterministic tie-breaking.
    let mut all_open: Vec<RecoveredObligationItem> = ledger
        .items
        .iter()
        .filter(|o| o.status != DerivedObligationStatus::Satisfied)
        .map(|o| {
            let blocking = matches!(
                o.status,
                DerivedObligationStatus::Unsatisfied
                    | DerivedObligationStatus::Stale
                    | DerivedObligationStatus::Unavailable
                    | DerivedObligationStatus::HumanRequired
                    | DerivedObligationStatus::IndeterminateAsync
            );
            let next_act = match o.status {
                DerivedObligationStatus::Stale => format!("revalidate:{}", o.obligation_id),
                DerivedObligationStatus::HumanRequired => {
                    format!("escalate_human:{}", o.obligation_id)
                }
                DerivedObligationStatus::PendingAsync => format!("await_async:{}", o.obligation_id),
                _ => format!("satisfy_with_proof:{}", o.obligation_id),
            };
            RecoveredObligationItem {
                obligation_id: o.obligation_id.clone(),
                category: o.category,
                status: o.status,
                blocking,
                blocking_reason: format!("{:?}", o.status),
                invalidated_reasons: o.invalidations.clone(),
                source_ref: format!("{}@{}", o.obligation_id, state.observed_revision),
                next_admissible_action: next_act,
            }
        })
        .collect();

    // Blocker-first deterministic ordering (#2631).
    all_open.sort_by(|a, b| {
        b.blocking
            .cmp(&a.blocking)
            .then_with(|| a.status.cmp(&b.status))
            .then_with(|| a.obligation_id.cmp(&b.obligation_id))
    });

    let total_open = all_open.len();
    let hints_ignored: Vec<String> = query
        .transcript_hints
        .iter()
        .map(|h| {
            format!(
                "{} (untrusted_hint; claims_completion={})",
                h.source_ref, h.claims_completion
            )
        })
        .collect();

    let mut incomplete_reasons = Vec::new();
    if !state.mandatory_constraints_established {
        incomplete_reasons.push(
            "mandatory_constraints_unestablished: reconcile policy/config before dependent action"
                .to_string(),
        );
    }

    if start_offset > total_open {
        return Err("invalid_cursor_offset".to_string());
    }

    let build_envelope = |items: Vec<RecoveredObligationItem>,
                          truncated: bool,
                          next_cursor: Option<String>,
                          inc_reasons: Vec<String>| {
        let incomplete = !state.mandatory_constraints_established || truncated;
        let has_blockers = total_open > 0;
        let next_action = if !state.mandatory_constraints_established {
            "reconcile_mandatory_constraints".to_string()
        } else if truncated {
            format!(
                "fetch_next_page:{}",
                next_cursor.as_deref().unwrap_or("cursor")
            )
        } else if let Some(first) = all_open.first() {
            first.next_admissible_action.clone()
        } else {
            "proceed_verified".to_string()
        };
        ObligationRecoveryPage {
            schema: OBLIGATION_RECOVERY_SCHEMA.to_string(),
            observed_revision: state.observed_revision.clone(),
            policy_digest: state.policy_digest.clone(),
            custody_actor: state.custody_actor.clone(),
            custody_generation: state.custody_generation,
            scope: state.scope.clone(),
            scoped_intent: state.scoped_intent.clone(),
            applicable_constraints: state.applicable_constraints.clone(),
            open_questions: state.open_questions.clone(),
            rejected_approaches: state.rejected_approaches.clone(),
            obligations: items,
            invalidated_proofs: state.invalidated_proofs.clone(),
            outstanding_checks: state.outstanding_checks.clone(),
            next_admissible_action: next_action,
            verified_state_separated_from_hints: true,
            transcript_hints_ignored_for_authority: hints_ignored.clone(),
            incomplete_recovery: incomplete,
            incomplete_reasons: inc_reasons,
            dependent_action_permitted: !incomplete && !has_blockers,
            truncated,
            next_cursor,
            page_bytes: 0,
            total_open_obligations: total_open,
        }
    };

    // Charge the complete wire envelope, including truncation metadata and the
    // decimal width of page_bytes itself. Never silently raise the caller's cap.
    let mut best = None;
    for end in (start_offset + usize::from(start_offset < total_open))..=total_open {
        let more = end < total_open;
        let cursor = more.then(|| format_recovery_cursor(&state.observed_revision, end));
        let mut reasons = incomplete_reasons.clone();
        if more {
            reasons.push("page_truncated_by_budget".to_string());
        }
        let mut page = build_envelope(all_open[start_offset..end].to_vec(), more, cursor, reasons);
        loop {
            let size = serde_json::to_vec(&page).map_err(|e| e.to_string())?.len();
            if size == page.page_bytes {
                break;
            }
            page.page_bytes = size;
        }
        if page.page_bytes > query.max_bytes {
            break;
        }
        best = Some(page);
    }
    best.ok_or_else(|| "recovery_page_budget_too_small".to_string())
}

/// Action-time authority check re-verifying custody, policy, scope, and proof freshness (#2631).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAuthorityRequest {
    pub actor: String,
    pub expected_custody_generation: u64,
    pub expected_policy_digest: String,
    pub expected_revision: String,
    pub requested_scope: String,
    pub action_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAdmissionVerdict {
    pub admitted: bool,
    pub denial_reasons: Vec<String>,
}

/// Recheck custody, policy, scope, mandatory constraints, and obligation proof freshness at
/// action time. Refuses stale authority on custody transfer, policy change, or branch movement (#2631).
pub fn admit_obligation_action(
    state: &LiveGovernedState,
    req: &ActionAuthorityRequest,
) -> ActionAdmissionVerdict {
    let mut denials = Vec::new();
    if !state.mandatory_constraints_established {
        denials.push("incomplete_recovery: mandatory constraints not established".to_string());
    }
    if req.actor != state.custody_actor
        || req.expected_custody_generation != state.custody_generation
    {
        denials.push(format!(
            "stale_custody: caller '{}:gen{}' does not match live custody '{}:gen{}'",
            req.actor,
            req.expected_custody_generation,
            state.custody_actor,
            state.custody_generation
        ));
    }
    if req.expected_policy_digest != state.policy_digest {
        denials.push(format!(
            "policy_changed: expected '{}' != live '{}'",
            req.expected_policy_digest, state.policy_digest
        ));
    }
    if req.expected_revision != state.observed_revision {
        denials.push(format!(
            "branch_moved: expected revision '{}' != live '{}'",
            req.expected_revision, state.observed_revision
        ));
    }
    if req.requested_scope != state.scope {
        denials.push(format!(
            "scope_mismatch: requested '{}' != live '{}'",
            req.requested_scope, state.scope
        ));
    }
    let ledger = derive_obligation_ledger(None, None, &state.obligations);
    let open_count = ledger
        .items
        .iter()
        .filter(|o| o.status != DerivedObligationStatus::Satisfied)
        .count();
    if open_count > 0 {
        denials.push(format!(
            "open_obligations_remain: {open_count} unresolved obligation(s) block '{}'",
            req.action_name
        ));
    }

    ActionAdmissionVerdict {
        admitted: denials.is_empty(),
        denial_reasons: denials,
    }
}
