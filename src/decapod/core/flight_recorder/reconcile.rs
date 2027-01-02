//! Strictly read-only, offline participant reconciliation for one approved
//! operation, one attempt, and one destination (#2956).
//!
//! Boundary invariant:
//! - Read-only and offline: executes zero commands, contacts zero external
//!   providers, mutates zero source records, and never modifies publication,
//!   task status, retries, grants, or original verdicts.
//! - Non-authoritative: `read_only = true`, `authoritative = false`,
//!   `grants_readiness = false`, `publication_ready = false`,
//!   `merge_authorized = false`. Only current repository policy and the
//!   existing validator govern transitions.
//! - Inventory before reduction: accounts for missing, extra, repeated,
//!   contradictory, stale, and unavailable records before collapsing per ID,
//!   deduplicates identical observation digests across readers as one source,
//!   and never discloses restricted evidence through IDs or totals.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const PARTICIPANT_RECONCILIATION_SCHEMA: &str = "decapod.participant-reconciliation.v1";
pub const CONFORMANCE_INVENTORY_SCHEMA: &str = "decapod.conformance-inventory.v1";
pub const DEFAULT_MAX_RECORDS_PER_SECTION: usize = 128;

/// Applicable lifecycle stages for an operation attempt. Comparisons run ONLY
/// across stages applicable to the expected record.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ObservationStage {
    Planned,
    Dispatched,
    Received,
    ActuallyUsed,
    IndependentlyObserved,
}

impl ObservationStage {
    pub fn rank(self) -> u8 {
        match self {
            Self::Planned => 1,
            Self::Dispatched => 2,
            Self::Received => 3,
            Self::ActuallyUsed => 4,
            Self::IndependentlyObserved => 5,
        }
    }
}

/// Source inspection status kept strictly distinct so absent-from-complete never
/// conflates with unreadable or access-restricted sources.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SourceAvailability {
    Complete,
    Partial,
    Unavailable,
    Restricted,
}

/// Explicit disclosure of custody independence for a source. Two copies sharing
/// the same `observation_digest` count as ONE source; a separate reader alone
/// cannot establish independent custody.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum IndependenceClass {
    Established,
    Asserted,
    Shared,
    Unknown,
}

/// Status asserted by a participant observation record.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RecordOutcomeStatus {
    Observed,
    Passed,
    Failed,
    Denied,
    Excluded,
    UnexpectedEffect,
}

/// One expected record derived from the accepted revision and applicable policy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpectedParticipantRecord {
    pub record_id: String,
    pub required: bool,
    pub applicable_stages: Vec<ObservationStage>,
    pub description: String,
}

/// Explicit policy-backed exclusion for an expected record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovedExclusion {
    pub reason: String,
    pub authority_ref: String,
    pub scope_provenance: String,
}

/// Independently established expected basis from the accepted repository
/// revision and applicable policy. When absent (`None`), reconciliation reports
/// `UnknownBasis` while keeping independently established facts visible.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptedOperationBasis {
    pub repository: String,
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub requirement_revision: String,
    pub policy_digest: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub destination_ref: String,
    pub scope_provenance: String,
    pub expected_records: Vec<ExpectedParticipantRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub approved_exclusions: BTreeMap<String, ApprovedExclusion>,
}

/// One retained record observed by a participant source.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParticipantRecordObservation {
    pub record_id: String,
    pub repository: String,
    pub candidate_head_sha: String,
    pub base_sha: String,
    pub requirement_revision: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub destination_ref: String,
    pub participant_identity: String,
    pub stage: ObservationStage,
    pub status: RecordOutcomeStatus,
    pub evidence_ref: String,
    /// Content digest of the underlying observation payload. Two readers carrying
    /// the same digest represent ONE underlying source, not two independent sources.
    pub observation_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_order: Option<u64>,
    /// True when the observed destination state can/does predate this attempt.
    #[serde(default)]
    pub predates_attempt: bool,
    /// Historical decision validity recorded at the time of observation, distinct
    /// from current applicability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub historical_decision_valid: Option<bool>,
}

/// One participant observation source (e.g. planner, dispatcher, recipient,
/// executor, or independent destination readback).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParticipantObservationSource {
    pub source_id: String,
    pub participant_identity: String,
    pub stage: ObservationStage,
    pub availability: SourceAvailability,
    pub independence: IndependenceClass,
    pub scope_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_permitted_lookup: Option<String>,
    /// Retained records from this source. Ignored completely when
    /// `availability` is `Unavailable` or `Restricted` so restricted records
    /// never leak into IDs or totals.
    #[serde(default)]
    pub records: Vec<ParticipantRecordObservation>,
}

/// Target scope requested by the read-only reconciliation caller.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OperationReconciliationQuery {
    pub repository: String,
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub requirement_revision: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub destination_ref: String,
    #[serde(default = "default_max_records_per_section")]
    pub max_records_per_section: usize,
}

fn default_max_records_per_section() -> usize {
    DEFAULT_MAX_RECORDS_PER_SECTION
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedCoverageStatus {
    Established,
    UnknownBasis,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CurrentApplicabilityVerdict {
    Applicable,
    Failed,
    Stale,
    Incomplete,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceScopeSummary {
    pub source_id: String,
    pub participant_identity: String,
    pub stage: ObservationStage,
    pub availability: SourceAvailability,
    pub independence: IndependenceClass,
    pub scope_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_permitted_lookup: Option<String>,
    /// Exact inspected record count ONLY for accessible (`Complete`/`Partial`)
    /// sources; explicitly `None` for `Unavailable` and `Restricted` sources so
    /// restricted evidence is never leaked through totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessible_record_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingExpectedRecord {
    pub record_id: String,
    pub stage: ObservationStage,
    pub required: bool,
    pub absent_from_complete_sources: Vec<String>,
    pub uninspected_unavailable_sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExtraObservedRecord {
    pub record_id: String,
    pub stage: ObservationStage,
    pub status: RecordOutcomeStatus,
    pub evidence_ref: String,
    pub observation_digest: String,
    pub destination_without_decision_in_scope: bool,
    pub predates_attempt: bool,
    pub unique_source_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct RepeatedObservationSummary {
    pub record_id: String,
    pub stage: ObservationStage,
    pub total_copies_observed: usize,
    pub unique_underlying_sources: usize,
    pub deduplicated_digests: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContradictoryObservationRecord {
    pub record_id: String,
    pub stage: ObservationStage,
    pub observed_statuses: Vec<RecordOutcomeStatus>,
    pub evidence_refs: Vec<String>,
    pub unique_underlying_sources: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct StaleHistoricalRecord {
    pub record_id: String,
    pub stage: ObservationStage,
    pub status: RecordOutcomeStatus,
    pub observed_head_sha: String,
    pub observed_base_sha: String,
    pub observed_requirement_revision: String,
    pub observed_destination_ref: String,
    pub evidence_ref: String,
    pub historical_decision_valid: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConfirmedFailureRecord {
    pub record_id: String,
    pub stage: ObservationStage,
    pub status: RecordOutcomeStatus,
    pub evidence_ref: String,
    pub observation_digest: String,
    pub unique_underlying_sources: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EarliestDivergence {
    pub stage: ObservationStage,
    pub observed_order: u64,
    pub category: String,
    pub record_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SectionOmissions {
    pub missing_omitted: usize,
    pub extra_omitted: usize,
    pub repeated_omitted: usize,
    pub contradictory_omitted: usize,
    pub stale_omitted: usize,
    pub confirmed_failures_omitted: usize,
}

/// Strictly read-only, deterministic participant reconciliation report (#2956).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParticipantReconciliationReport {
    pub schema: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub grants_readiness: bool,
    pub publication_ready: bool,
    pub merge_authorized: bool,
    pub attribution_inferred: bool,
    pub repository: String,
    pub candidate_head_sha: String,
    pub accepted_base_sha: String,
    pub requirement_revision: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub destination_ref: String,
    pub expected_coverage_status: ExpectedCoverageStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_provenance: Option<String>,
    pub current_applicability: CurrentApplicabilityVerdict,
    pub current_destination_state: String,
    pub destination_state_may_predate_attempt: bool,
    pub historical_agreement_preserved: bool,
    pub matched_expected_records: Vec<String>,
    pub approved_exclusions_applied: Vec<String>,
    pub missing_records: Vec<MissingExpectedRecord>,
    pub extra_records: Vec<ExtraObservedRecord>,
    pub repeated_records: Vec<RepeatedObservationSummary>,
    pub contradictory_records: Vec<ContradictoryObservationRecord>,
    pub stale_records: Vec<StaleHistoricalRecord>,
    pub confirmed_failures: Vec<ConfirmedFailureRecord>,
    pub unavailable_sources: Vec<String>,
    pub restricted_source_count: usize,
    pub sources: Vec<SourceScopeSummary>,
    pub approved_evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_observable_divergence: Option<EarliestDivergence>,
    pub omissions: SectionOmissions,
    pub next_permitted_lookups: Vec<String>,
    pub boundary_notes: Vec<String>,
    pub report_digest: String,
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn cap_vec<T>(items: &mut Vec<T>, cap: usize) -> usize {
    if items.len() > cap {
        let omitted = items.len() - cap;
        items.truncate(cap);
        omitted
    } else {
        0
    }
}

/// Reconcile ONE approved operation attempt against separately retained records
/// kept by each participant without executing commands, contacting external
/// providers, or mutating any source state (#2956).
pub fn reconcile_operation_participants(
    query: &OperationReconciliationQuery,
    basis: Option<&AcceptedOperationBasis>,
    sources: &[ParticipantObservationSource],
) -> ParticipantReconciliationReport {
    let cap = query.max_records_per_section.max(1);

    let mut source_summaries: Vec<SourceScopeSummary> = Vec::new();
    let mut unavailable_sources: BTreeSet<String> = BTreeSet::new();
    let mut restricted_source_count: usize = 0;
    let mut complete_sources_by_stage: BTreeMap<ObservationStage, BTreeSet<String>> =
        BTreeMap::new();
    let mut unavailable_sources_by_stage: BTreeMap<ObservationStage, BTreeSet<String>> =
        BTreeMap::new();
    let mut next_lookups: BTreeSet<String> = BTreeSet::new();

    // Inventory ALL accessible records BEFORE reduction so duplicates, extras,
    // conflicts, stale revisions, and restricted boundaries are never concealed.
    let mut accessible_records: Vec<(
        &ParticipantObservationSource,
        &ParticipantRecordObservation,
    )> = Vec::new();

    let mut sorted_sources: Vec<&ParticipantObservationSource> = sources.iter().collect();
    sorted_sources.sort_by(|a, b| {
        (a.stage, &a.source_id, &a.participant_identity).cmp(&(
            b.stage,
            &b.source_id,
            &b.participant_identity,
        ))
    });

    for src in sorted_sources {
        if let Some(ref lookup) = src.next_permitted_lookup
            && !lookup.trim().is_empty()
        {
            next_lookups.insert(lookup.trim().to_string());
        }
        match src.availability {
            SourceAvailability::Restricted => {
                // Restricted evidence MUST NOT leak through IDs, record counts, or totals.
                restricted_source_count += 1;
                unavailable_sources_by_stage
                    .entry(src.stage)
                    .or_default()
                    .insert("restricted_source_redacted".to_string());
                source_summaries.push(SourceScopeSummary {
                    source_id: "restricted_source_redacted".to_string(),
                    participant_identity: "restricted".to_string(),
                    stage: src.stage,
                    availability: SourceAvailability::Restricted,
                    independence: IndependenceClass::Unknown,
                    scope_note: "Access-restricted source omitted to prevent ID/total disclosure."
                        .to_string(),
                    next_permitted_lookup: src.next_permitted_lookup.clone(),
                    accessible_record_count: None,
                });
            }
            SourceAvailability::Unavailable => {
                unavailable_sources.insert(src.source_id.clone());
                unavailable_sources_by_stage
                    .entry(src.stage)
                    .or_default()
                    .insert(src.source_id.clone());
                source_summaries.push(SourceScopeSummary {
                    source_id: src.source_id.clone(),
                    participant_identity: src.participant_identity.clone(),
                    stage: src.stage,
                    availability: SourceAvailability::Unavailable,
                    independence: src.independence,
                    scope_note: src.scope_note.clone(),
                    next_permitted_lookup: src.next_permitted_lookup.clone(),
                    accessible_record_count: None,
                });
            }
            SourceAvailability::Complete | SourceAvailability::Partial => {
                if src.availability == SourceAvailability::Complete {
                    complete_sources_by_stage
                        .entry(src.stage)
                        .or_default()
                        .insert(src.source_id.clone());
                } else {
                    unavailable_sources_by_stage
                        .entry(src.stage)
                        .or_default()
                        .insert(src.source_id.clone());
                }
                for rec in &src.records {
                    accessible_records.push((src, rec));
                }
                source_summaries.push(SourceScopeSummary {
                    source_id: src.source_id.clone(),
                    participant_identity: src.participant_identity.clone(),
                    stage: src.stage,
                    availability: src.availability,
                    independence: src.independence,
                    scope_note: src.scope_note.clone(),
                    next_permitted_lookup: src.next_permitted_lookup.clone(),
                    accessible_record_count: Some(src.records.len()),
                });
            }
        }
    }
    source_summaries.sort();

    // Check accepted basis binding.
    let (expected_coverage_status, scope_provenance, expected_map, exclusions_map) =
        if let Some(b) = basis {
            let mut exp: BTreeMap<String, &ExpectedParticipantRecord> = BTreeMap::new();
            for rec in &b.expected_records {
                exp.insert(rec.record_id.clone(), rec);
            }
            (
                ExpectedCoverageStatus::Established,
                Some(b.scope_provenance.clone()),
                exp,
                b.approved_exclusions.clone(),
            )
        } else {
            (
                ExpectedCoverageStatus::UnknownBasis,
                None,
                BTreeMap::new(),
                BTreeMap::new(),
            )
        };

    // Group accessible records by `(record_id, stage)` after splitting current-scope vs stale.
    type Key = (String, ObservationStage);
    let mut current_by_key: BTreeMap<Key, Vec<&ParticipantRecordObservation>> = BTreeMap::new();
    let mut stale_records: Vec<StaleHistoricalRecord> = Vec::new();
    let mut approved_refs: BTreeSet<String> = BTreeSet::new();
    let mut earliest_candidates: Vec<(u64, ObservationStage, String, String)> = Vec::new();
    let mut historical_agreement_preserved = false;
    let mut any_predates_attempt = false;
    let mut destination_current_observed = false;
    let mut destination_current_failed = false;

    for (_src, rec) in &accessible_records {
        if !rec.evidence_ref.trim().is_empty() {
            approved_refs.insert(rec.evidence_ref.clone());
        }
        if rec.predates_attempt {
            any_predates_attempt = true;
        }
        let matches_scope = rec.repository == query.repository
            && rec.candidate_head_sha == query.candidate_head_sha
            && rec.base_sha == query.accepted_base_sha
            && rec.requirement_revision == query.requirement_revision
            && rec.operation_id == query.operation_id
            && rec.attempt_id == query.attempt_id
            && rec.destination_ref == query.destination_ref;

        if !matches_scope {
            if rec.historical_decision_valid == Some(true) {
                historical_agreement_preserved = true;
            }
            stale_records.push(StaleHistoricalRecord {
                record_id: rec.record_id.clone(),
                stage: rec.stage,
                status: rec.status,
                observed_head_sha: rec.candidate_head_sha.clone(),
                observed_base_sha: rec.base_sha.clone(),
                observed_requirement_revision: rec.requirement_revision.clone(),
                observed_destination_ref: rec.destination_ref.clone(),
                evidence_ref: rec.evidence_ref.clone(),
                historical_decision_valid: rec.historical_decision_valid,
            });
            if let Some(ord) = rec.observed_order {
                earliest_candidates.push((
                    ord,
                    rec.stage,
                    "stale".to_string(),
                    rec.record_id.clone(),
                ));
            }
            continue;
        }

        if rec.stage == ObservationStage::IndependentlyObserved {
            destination_current_observed = true;
            if matches!(
                rec.status,
                RecordOutcomeStatus::Failed
                    | RecordOutcomeStatus::Denied
                    | RecordOutcomeStatus::UnexpectedEffect
            ) {
                destination_current_failed = true;
            }
        }
        current_by_key
            .entry((rec.record_id.clone(), rec.stage))
            .or_default()
            .push(*rec);
    }

    let mut matched_expected: BTreeSet<String> = BTreeSet::new();
    let mut exclusions_applied: BTreeSet<String> = BTreeSet::new();
    let mut missing_records: Vec<MissingExpectedRecord> = Vec::new();
    let mut extra_records: Vec<ExtraObservedRecord> = Vec::new();
    let mut repeated_records: Vec<RepeatedObservationSummary> = Vec::new();
    let mut contradictory_records: Vec<ContradictoryObservationRecord> = Vec::new();
    let mut confirmed_failures: Vec<ConfirmedFailureRecord> = Vec::new();

    // 1. Inspect every observed `(record_id, stage)` group for repeats, conflicts,
    //    confirmed failures, and extras (including unexpected destination effects!).
    for ((record_id, stage), recs) in &current_by_key {
        let unique_digests: BTreeSet<String> =
            recs.iter().map(|r| r.observation_digest.clone()).collect();
        let statuses: BTreeSet<RecordOutcomeStatus> = recs.iter().map(|r| r.status).collect();
        let ev_refs: BTreeSet<String> = recs.iter().map(|r| r.evidence_ref.clone()).collect();
        let min_order = recs.iter().filter_map(|r| r.observed_order).min();

        if recs.len() > 1 {
            repeated_records.push(RepeatedObservationSummary {
                record_id: record_id.clone(),
                stage: *stage,
                total_copies_observed: recs.len(),
                unique_underlying_sources: unique_digests.len(),
                deduplicated_digests: unique_digests.iter().cloned().collect(),
            });
        }

        if statuses.len() > 1 {
            contradictory_records.push(ContradictoryObservationRecord {
                record_id: record_id.clone(),
                stage: *stage,
                observed_statuses: statuses.iter().copied().collect(),
                evidence_refs: ev_refs.iter().cloned().collect(),
                unique_underlying_sources: unique_digests.len(),
            });
            if let Some(ord) = min_order {
                earliest_candidates.push((
                    ord,
                    *stage,
                    "contradictory".to_string(),
                    record_id.clone(),
                ));
            }
        }

        for r in recs {
            if matches!(
                r.status,
                RecordOutcomeStatus::Failed | RecordOutcomeStatus::Denied
            ) {
                confirmed_failures.push(ConfirmedFailureRecord {
                    record_id: record_id.clone(),
                    stage: *stage,
                    status: r.status,
                    evidence_ref: r.evidence_ref.clone(),
                    observation_digest: r.observation_digest.clone(),
                    unique_underlying_sources: unique_digests.len(),
                });
                if let Some(ord) = r.observed_order {
                    earliest_candidates.push((
                        ord,
                        *stage,
                        "confirmed_failure".to_string(),
                        record_id.clone(),
                    ));
                }
            }
        }

        let expected_present = expected_map.get(record_id);
        let stage_expected =
            expected_present.is_some_and(|exp| exp.applicable_stages.contains(stage));
        let unexpected_effect = statuses.contains(&RecordOutcomeStatus::UnexpectedEffect);
        if expected_coverage_status == ExpectedCoverageStatus::Established
            && (!stage_expected || unexpected_effect)
        {
            let first = recs[0];
            extra_records.push(ExtraObservedRecord {
                record_id: record_id.clone(),
                stage: *stage,
                status: if unexpected_effect {
                    RecordOutcomeStatus::UnexpectedEffect
                } else {
                    first.status
                },
                evidence_ref: first.evidence_ref.clone(),
                observation_digest: first.observation_digest.clone(),
                destination_without_decision_in_scope: *stage
                    == ObservationStage::IndependentlyObserved
                    && (expected_present.is_none() || unexpected_effect),
                predates_attempt: recs.iter().any(|r| r.predates_attempt),
                unique_source_count: unique_digests.len(),
            });
            if let Some(ord) = min_order {
                earliest_candidates.push((
                    ord,
                    *stage,
                    "extra_or_unexpected_effect".to_string(),
                    record_id.clone(),
                ));
            }
        } else if expected_coverage_status == ExpectedCoverageStatus::UnknownBasis
            && unexpected_effect
        {
            let first = recs[0];
            extra_records.push(ExtraObservedRecord {
                record_id: record_id.clone(),
                stage: *stage,
                status: RecordOutcomeStatus::UnexpectedEffect,
                evidence_ref: first.evidence_ref.clone(),
                observation_digest: first.observation_digest.clone(),
                destination_without_decision_in_scope: *stage
                    == ObservationStage::IndependentlyObserved,
                predates_attempt: recs.iter().any(|r| r.predates_attempt),
                unique_source_count: unique_digests.len(),
            });
        }
    }

    // 2. Compare accepted expected records across their applicable stages ONLY.
    for (record_id, exp) in &expected_map {
        if exclusions_map.contains_key(record_id) {
            exclusions_applied.insert(record_id.clone());
            continue;
        }
        let mut all_stages_satisfied = true;
        let mut stages_sorted: Vec<ObservationStage> = exp.applicable_stages.clone();
        stages_sorted.sort();
        stages_sorted.dedup();

        for stage in stages_sorted {
            let observed = current_by_key.get(&(record_id.clone(), stage));
            if let Some(recs) = observed {
                let statuses: BTreeSet<RecordOutcomeStatus> =
                    recs.iter().map(|r| r.status).collect();
                if statuses.len() > 1
                    || statuses.contains(&RecordOutcomeStatus::Failed)
                    || statuses.contains(&RecordOutcomeStatus::Denied)
                    || statuses.contains(&RecordOutcomeStatus::UnexpectedEffect)
                {
                    all_stages_satisfied = false;
                }
            } else {
                all_stages_satisfied = false;
                let absent_complete: Vec<String> = complete_sources_by_stage
                    .get(&stage)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                let uninspected: Vec<String> = unavailable_sources_by_stage
                    .get(&stage)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                missing_records.push(MissingExpectedRecord {
                    record_id: record_id.clone(),
                    stage,
                    required: exp.required,
                    absent_from_complete_sources: absent_complete,
                    uninspected_unavailable_sources: uninspected,
                });
            }
        }
        if all_stages_satisfied && !exp.applicable_stages.is_empty() {
            matched_expected.insert(record_id.clone());
        }
    }

    // Canonical deterministic ordering across all sections (order-invariant!).
    missing_records.sort();
    missing_records.dedup();
    extra_records.sort();
    extra_records.dedup();
    repeated_records.sort();
    repeated_records.dedup();
    contradictory_records.sort();
    contradictory_records.dedup();
    stale_records.sort();
    stale_records.dedup();
    confirmed_failures.sort();
    confirmed_failures.dedup();

    // Name earliest observable divergence ONLY when observed_order is established.
    earliest_candidates
        .sort_by(|a, b| (a.0, a.1.rank(), &a.2, &a.3).cmp(&(b.0, b.1.rank(), &b.2, &b.3)));
    let earliest_observable_divergence = earliest_candidates.into_iter().next().map(
        |(observed_order, stage, category, record_id)| EarliestDivergence {
            stage,
            observed_order,
            category,
            record_id,
        },
    );

    let has_required_missing = missing_records.iter().any(|m| m.required);
    let has_unexpected_dest = extra_records
        .iter()
        .any(|e| e.destination_without_decision_in_scope);
    let current_applicability = if !confirmed_failures.is_empty()
        || !contradictory_records.is_empty()
        || has_unexpected_dest
    {
        CurrentApplicabilityVerdict::Failed
    } else if expected_coverage_status == ExpectedCoverageStatus::UnknownBasis {
        CurrentApplicabilityVerdict::Unknown
    } else if has_required_missing {
        if !stale_records.is_empty()
            && missing_records
                .iter()
                .all(|m| m.absent_from_complete_sources.is_empty())
        {
            CurrentApplicabilityVerdict::Stale
        } else {
            CurrentApplicabilityVerdict::Incomplete
        }
    } else if !stale_records.is_empty()
        && matched_expected.is_empty()
        && exclusions_applied.is_empty()
    {
        CurrentApplicabilityVerdict::Stale
    } else {
        CurrentApplicabilityVerdict::Applicable
    };

    let current_destination_state = if destination_current_failed || has_unexpected_dest {
        "divergent_or_failed".to_string()
    } else if destination_current_observed {
        if any_predates_attempt {
            "observed_may_predate_attempt".to_string()
        } else {
            "observed_matching_scope".to_string()
        }
    } else {
        "unobserved".to_string()
    };

    // Apply bounded response caps cleanly with explicit omission counts.
    let omissions = SectionOmissions {
        missing_omitted: cap_vec(&mut missing_records, cap),
        extra_omitted: cap_vec(&mut extra_records, cap),
        repeated_omitted: cap_vec(&mut repeated_records, cap),
        contradictory_omitted: cap_vec(&mut contradictory_records, cap),
        stale_omitted: cap_vec(&mut stale_records, cap),
        confirmed_failures_omitted: cap_vec(&mut confirmed_failures, cap),
    };

    let mut report = ParticipantReconciliationReport {
        schema: PARTICIPANT_RECONCILIATION_SCHEMA.to_string(),
        read_only: true,
        authoritative: false,
        grants_readiness: false,
        publication_ready: false,
        merge_authorized: false,
        attribution_inferred: false,
        repository: query.repository.clone(),
        candidate_head_sha: query.candidate_head_sha.clone(),
        accepted_base_sha: query.accepted_base_sha.clone(),
        requirement_revision: query.requirement_revision.clone(),
        operation_id: query.operation_id.clone(),
        attempt_id: query.attempt_id.clone(),
        destination_ref: query.destination_ref.clone(),
        expected_coverage_status,
        scope_provenance,
        current_applicability,
        current_destination_state,
        destination_state_may_predate_attempt: any_predates_attempt,
        historical_agreement_preserved,
        matched_expected_records: matched_expected.into_iter().collect(),
        approved_exclusions_applied: exclusions_applied.into_iter().collect(),
        missing_records,
        extra_records,
        repeated_records,
        contradictory_records,
        stale_records,
        confirmed_failures,
        unavailable_sources: unavailable_sources.into_iter().collect(),
        restricted_source_count,
        sources: source_summaries,
        approved_evidence_refs: approved_refs.into_iter().collect(),
        earliest_observable_divergence,
        omissions,
        next_permitted_lookups: next_lookups.into_iter().collect(),
        boundary_notes: vec![
            "Read-only offline reconciliation over retained records; never grants readiness, custody, publication, or merge authority.".to_string(),
            "Receipt on one participant does not prove receipt, inspection, human consent, or use on another; differences never infer cause or responsibility.".to_string(),
            "Two copies carrying the same observation_digest count as one underlying source; a separate reader alone does not establish independent custody.".to_string(),
            "Identical destination state may predate an attempt; current applicability remains distinct from historical validity.".to_string(),
        ],
        report_digest: String::new(),
    };
    let canonical_bytes = serde_json::to_vec(&report).unwrap_or_default();
    report.report_digest = sha256_prefixed(&canonical_bytes);
    report
}

/// Optional pure human-readable summary view over `ParticipantReconciliationReport`.
/// Never alters findings, verdicts, or `report_digest`.
pub fn render_reconciliation_human(report: &ParticipantReconciliationReport) -> String {
    format!(
        "Participant Reconciliation ({}) op={} attempt={} dest={}\n  basis={:?} applicability={:?} dest_state={}\n  matched={} excluded={} missing={} extra={} repeated={} contradictory={} stale={} failures={} unavailable_sources={} restricted={}\n  digest={}\n",
        report.schema,
        report.operation_id,
        report.attempt_id,
        report.destination_ref,
        report.expected_coverage_status,
        report.current_applicability,
        report.current_destination_state,
        report.matched_expected_records.len(),
        report.approved_exclusions_applied.len(),
        report.missing_records.len(),
        report.extra_records.len(),
        report.repeated_records.len(),
        report.contradictory_records.len(),
        report.stale_records.len(),
        report.confirmed_failures.len(),
        report.unavailable_sources.len(),
        report.restricted_source_count,
        report.report_digest,
    )
}

/// One raw case outcome reported by an offline conformance reader before reduction (#2956).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConformanceCaseResult {
    pub case_id: String,
    pub verdict: String,
    pub reason_class: String,
    pub imported_authority_granted: bool,
}

/// Reader output before map reduction: either raw list of case results or explicit unreadable status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ReaderConformanceOutput {
    Available(Vec<ConformanceCaseResult>),
    Unreadable { reason: String },
}

/// Per-reader pre-reduction inventory summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReaderInventorySummary {
    pub reader_id: String,
    pub readable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable_reason: Option<String>,
    pub raw_result_count: usize,
    pub repeated_case_ids: Vec<String>,
    pub conflicting_case_ids: Vec<String>,
    pub missing_case_ids: Vec<String>,
    pub extra_case_ids: Vec<String>,
    pub reduced_unique_results: BTreeMap<String, ConformanceCaseResult>,
}

/// Inventory-before-reduction conformance reconciliation report (#2956).
/// Independently pinned required case IDs and readers prevent duplicates or extra
/// outputs from being hidden by map collection, while allowing an unreadable optional
/// reader to leave a clearly labeled usable subset without claiming full conformance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConformanceInventoryReport {
    pub schema: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub pinned_required_case_ids: Vec<String>,
    pub pinned_expected_readers: Vec<String>,
    pub readable_readers: Vec<String>,
    pub unreadable_readers: Vec<String>,
    pub usable_subset_only: bool,
    pub full_conformance_established: bool,
    pub cross_reader_conflicts: Vec<String>,
    pub readers: Vec<ReaderInventorySummary>,
}

/// Inventory raw reader outputs BEFORE reducing to one row per case identity (#2956).
pub fn reconcile_conformance_inventory(
    pinned_required_case_ids: &[String],
    pinned_expected_readers: &[String],
    reader_outputs: &BTreeMap<String, ReaderConformanceOutput>,
) -> ConformanceInventoryReport {
    let required_set: BTreeSet<String> = pinned_required_case_ids.iter().cloned().collect();
    let expected_reader_set: BTreeSet<String> = pinned_expected_readers.iter().cloned().collect();
    let all_reader_ids: BTreeSet<String> = expected_reader_set
        .iter()
        .chain(reader_outputs.keys())
        .cloned()
        .collect();

    let mut readable_readers = Vec::new();
    let mut unreadable_readers = Vec::new();
    let mut summaries = Vec::new();
    let mut any_anomaly = false;

    for reader_id in all_reader_ids {
        match reader_outputs.get(&reader_id) {
            None => {
                unreadable_readers.push(reader_id.clone());
                summaries.push(ReaderInventorySummary {
                    reader_id,
                    readable: false,
                    unreadable_reason: Some("reader_output_absent".to_string()),
                    raw_result_count: 0,
                    repeated_case_ids: Vec::new(),
                    conflicting_case_ids: Vec::new(),
                    missing_case_ids: required_set.iter().cloned().collect(),
                    extra_case_ids: Vec::new(),
                    reduced_unique_results: BTreeMap::new(),
                });
            }
            Some(ReaderConformanceOutput::Unreadable { reason }) => {
                unreadable_readers.push(reader_id.clone());
                summaries.push(ReaderInventorySummary {
                    reader_id,
                    readable: false,
                    unreadable_reason: Some(reason.clone()),
                    raw_result_count: 0,
                    repeated_case_ids: Vec::new(),
                    conflicting_case_ids: Vec::new(),
                    missing_case_ids: required_set.iter().cloned().collect(),
                    extra_case_ids: Vec::new(),
                    reduced_unique_results: BTreeMap::new(),
                });
            }
            Some(ReaderConformanceOutput::Available(raw_results)) => {
                readable_readers.push(reader_id.clone());
                let mut by_id: BTreeMap<String, Vec<&ConformanceCaseResult>> = BTreeMap::new();
                for r in raw_results {
                    by_id.entry(r.case_id.clone()).or_default().push(r);
                }
                let mut repeated = BTreeSet::new();
                let mut conflicting = BTreeSet::new();
                let mut extra = BTreeSet::new();
                let mut reduced = BTreeMap::new();

                for (cid, entries) in &by_id {
                    if !required_set.contains(cid) {
                        extra.insert(cid.clone());
                    }
                    if entries.len() > 1 {
                        repeated.insert(cid.clone());
                        let unique_outcomes: BTreeSet<(&str, &str, bool)> = entries
                            .iter()
                            .map(|e| {
                                (
                                    e.verdict.as_str(),
                                    e.reason_class.as_str(),
                                    e.imported_authority_granted,
                                )
                            })
                            .collect();
                        if unique_outcomes.len() > 1 {
                            conflicting.insert(cid.clone());
                        }
                    }
                    if !conflicting.contains(cid) {
                        reduced.insert(cid.clone(), entries[0].clone());
                    }
                }
                let missing: Vec<String> = required_set
                    .iter()
                    .filter(|cid| !by_id.contains_key(*cid))
                    .cloned()
                    .collect();
                if !repeated.is_empty()
                    || !conflicting.is_empty()
                    || !missing.is_empty()
                    || !extra.is_empty()
                {
                    any_anomaly = true;
                }
                summaries.push(ReaderInventorySummary {
                    reader_id,
                    readable: true,
                    unreadable_reason: None,
                    raw_result_count: raw_results.len(),
                    repeated_case_ids: repeated.into_iter().collect(),
                    conflicting_case_ids: conflicting.into_iter().collect(),
                    missing_case_ids: missing,
                    extra_case_ids: extra.into_iter().collect(),
                    reduced_unique_results: reduced,
                });
            }
        }
    }

    // Cross-reader agreement across all readable readers on pinned required cases.
    let mut cross_conflicts = BTreeSet::new();
    for cid in &required_set {
        let mut outcomes: BTreeSet<(&str, &str, bool)> = BTreeSet::new();
        for s in &summaries {
            if s.readable
                && let Some(res) = s.reduced_unique_results.get(cid)
            {
                outcomes.insert((
                    res.verdict.as_str(),
                    res.reason_class.as_str(),
                    res.imported_authority_granted,
                ));
            }
        }
        if outcomes.len() > 1 {
            cross_conflicts.insert(cid.clone());
        }
    }

    let all_expected_readable = expected_reader_set
        .iter()
        .all(|r| readable_readers.contains(r));
    let usable_subset_only = !readable_readers.is_empty() && !all_expected_readable;
    let full_conformance_established = all_expected_readable
        && !any_anomaly
        && cross_conflicts.is_empty()
        && !required_set.is_empty();

    ConformanceInventoryReport {
        schema: CONFORMANCE_INVENTORY_SCHEMA.to_string(),
        read_only: true,
        authoritative: false,
        pinned_required_case_ids: required_set.into_iter().collect(),
        pinned_expected_readers: expected_reader_set.into_iter().collect(),
        readable_readers,
        unreadable_readers,
        usable_subset_only,
        full_conformance_established,
        cross_reader_conflicts: cross_conflicts.into_iter().collect(),
        readers: summaries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_query() -> OperationReconciliationQuery {
        OperationReconciliationQuery {
            repository: "DecapodLabs/decapod".to_string(),
            candidate_head_sha: "a".repeat(40),
            accepted_base_sha: "b".repeat(40),
            requirement_revision: "rev-2".to_string(),
            operation_id: "op-publish-1".to_string(),
            attempt_id: "att-2".to_string(),
            destination_ref: "refs/pull/42".to_string(),
            max_records_per_section: 64,
        }
    }

    fn base_basis() -> AcceptedOperationBasis {
        let mut exclusions = BTreeMap::new();
        exclusions.insert(
            "chk-optional-mac".to_string(),
            ApprovedExclusion {
                reason: "linux_only_target".to_string(),
                authority_ref: "policy:platform-matrix-v1".to_string(),
                scope_provenance: "accepted_base_policy".to_string(),
            },
        );
        AcceptedOperationBasis {
            repository: "DecapodLabs/decapod".to_string(),
            candidate_head_sha: "a".repeat(40),
            accepted_base_sha: "b".repeat(40),
            requirement_revision: "rev-2".to_string(),
            policy_digest: "sha256:policy-v2".to_string(),
            operation_id: "op-publish-1".to_string(),
            attempt_id: "att-2".to_string(),
            destination_ref: "refs/pull/42".to_string(),
            scope_provenance: "accepted_base:rev-2".to_string(),
            expected_records: vec![
                ExpectedParticipantRecord {
                    record_id: "chk-unit".to_string(),
                    required: true,
                    applicable_stages: vec![
                        ObservationStage::Planned,
                        ObservationStage::IndependentlyObserved,
                    ],
                    description: "Core unit suite".to_string(),
                },
                ExpectedParticipantRecord {
                    record_id: "chk-optional-mac".to_string(),
                    required: true,
                    applicable_stages: vec![ObservationStage::IndependentlyObserved],
                    description: "Excluded on linux-only policy".to_string(),
                },
            ],
            approved_exclusions: exclusions,
        }
    }

    fn make_rec(
        record_id: &str,
        stage: ObservationStage,
        status: RecordOutcomeStatus,
        digest: &str,
        order: Option<u64>,
    ) -> ParticipantRecordObservation {
        ParticipantRecordObservation {
            record_id: record_id.to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            candidate_head_sha: "a".repeat(40),
            base_sha: "b".repeat(40),
            requirement_revision: "rev-2".to_string(),
            operation_id: "op-publish-1".to_string(),
            attempt_id: "att-2".to_string(),
            destination_ref: "refs/pull/42".to_string(),
            participant_identity: "participant-1".to_string(),
            stage,
            status,
            evidence_ref: format!("ref://{record_id}/{digest}"),
            observation_digest: digest.to_string(),
            observed_order: order,
            predates_attempt: false,
            historical_decision_valid: Some(true),
        }
    }

    #[test]
    fn issue_2956_complete_match_exclusion_duplicate_dedup_and_reordering_determinism() {
        let q = base_query();
        let basis = base_basis();
        let sources_a = vec![
            ParticipantObservationSource {
                source_id: "planner".to_string(),
                participant_identity: "kernel".to_string(),
                stage: ObservationStage::Planned,
                availability: SourceAvailability::Complete,
                independence: IndependenceClass::Established,
                scope_note: "accepted plan".to_string(),
                next_permitted_lookup: None,
                records: vec![make_rec(
                    "chk-unit",
                    ObservationStage::Planned,
                    RecordOutcomeStatus::Observed,
                    "sha256:plan1",
                    Some(1),
                )],
            },
            // Two separate readers carrying the SAME observation_digest count as ONE underlying source!
            ParticipantObservationSource {
                source_id: "dest-reader-1".to_string(),
                participant_identity: "ci-reader-a".to_string(),
                stage: ObservationStage::IndependentlyObserved,
                availability: SourceAvailability::Complete,
                independence: IndependenceClass::Shared,
                scope_note: "mirror A".to_string(),
                next_permitted_lookup: None,
                records: vec![make_rec(
                    "chk-unit",
                    ObservationStage::IndependentlyObserved,
                    RecordOutcomeStatus::Passed,
                    "sha256:obs-same",
                    Some(2),
                )],
            },
            ParticipantObservationSource {
                source_id: "dest-reader-2".to_string(),
                participant_identity: "ci-reader-b".to_string(),
                stage: ObservationStage::IndependentlyObserved,
                availability: SourceAvailability::Complete,
                independence: IndependenceClass::Shared,
                scope_note: "mirror B".to_string(),
                next_permitted_lookup: None,
                records: vec![make_rec(
                    "chk-unit",
                    ObservationStage::IndependentlyObserved,
                    RecordOutcomeStatus::Passed,
                    "sha256:obs-same",
                    Some(2),
                )],
            },
            ParticipantObservationSource {
                source_id: "optional-audit-log".to_string(),
                participant_identity: "optional-observer".to_string(),
                stage: ObservationStage::Received,
                availability: SourceAvailability::Unavailable,
                independence: IndependenceClass::Unknown,
                scope_note: "offline optional log".to_string(),
                next_permitted_lookup: Some("decapod observe timeline".to_string()),
                records: Vec::new(),
            },
        ];

        let r1 = reconcile_operation_participants(&q, Some(&basis), &sources_a);
        let mut sources_b = sources_a.clone();
        sources_b.reverse();
        let r2 = reconcile_operation_participants(&q, Some(&basis), &sources_b);

        assert!(r1.read_only && !r1.authoritative && !r1.grants_readiness);
        assert!(!r1.publication_ready && !r1.merge_authorized && !r1.attribution_inferred);
        assert_eq!(
            r1.current_applicability,
            CurrentApplicabilityVerdict::Applicable
        );
        assert_eq!(r1.matched_expected_records, vec!["chk-unit".to_string()]);
        assert_eq!(
            r1.approved_exclusions_applied,
            vec!["chk-optional-mac".to_string()]
        );
        assert_eq!(r1.repeated_records.len(), 1);
        assert_eq!(r1.repeated_records[0].total_copies_observed, 2);
        assert_eq!(r1.repeated_records[0].unique_underlying_sources, 1);
        assert_eq!(
            r1.unavailable_sources,
            vec!["optional-audit-log".to_string()]
        );
        // Reordering and optional formatting preserve exact report & digest!
        assert_eq!(r1, r2);
        let formatted = render_reconciliation_human(&r1);
        assert!(formatted.contains(&r1.report_digest));
    }

    #[test]
    fn issue_2956_omitted_check_unexpected_dest_effect_failure_with_unavailable_and_restricted_redaction()
     {
        let q = base_query();
        let basis = base_basis();
        let mut stale_prior_attempt = make_rec(
            "chk-unit",
            ObservationStage::IndependentlyObserved,
            RecordOutcomeStatus::Passed,
            "sha256:old-att-1",
            Some(1),
        );
        stale_prior_attempt.attempt_id = "att-1".to_string();

        let mut unexpected_dest = make_rec(
            "dest-tag-mutated",
            ObservationStage::IndependentlyObserved,
            RecordOutcomeStatus::UnexpectedEffect,
            "sha256:unplanned-dest",
            Some(3),
        );
        unexpected_dest.predates_attempt = true;

        let sources = vec![
            ParticipantObservationSource {
                source_id: "planner".to_string(),
                participant_identity: "kernel".to_string(),
                stage: ObservationStage::Planned,
                availability: SourceAvailability::Complete,
                independence: IndependenceClass::Established,
                scope_note: "complete plan".to_string(),
                next_permitted_lookup: None,
                records: vec![make_rec(
                    "chk-unit",
                    ObservationStage::Planned,
                    RecordOutcomeStatus::Failed,
                    "sha256:prior-fail",
                    Some(2),
                )],
            },
            ParticipantObservationSource {
                source_id: "dest-complete".to_string(),
                participant_identity: "forge-readback".to_string(),
                stage: ObservationStage::IndependentlyObserved,
                availability: SourceAvailability::Complete,
                independence: IndependenceClass::Established,
                scope_note: "complete destination readback".to_string(),
                next_permitted_lookup: None,
                // Note: chk-unit is OMITTED from complete destination source; unexpected_dest & stale retry present!
                records: vec![stale_prior_attempt, unexpected_dest],
            },
            ParticipantObservationSource {
                source_id: "restricted-vault".to_string(),
                participant_identity: "sec-team".to_string(),
                stage: ObservationStage::ActuallyUsed,
                availability: SourceAvailability::Restricted,
                independence: IndependenceClass::Established,
                scope_note: "restricted".to_string(),
                next_permitted_lookup: Some("request_audit_grant".to_string()),
                // Restricted records MUST NEVER leak IDs or counts!
                records: vec![make_rec(
                    "SECRET_RESTRICTED_RECORD_ID_999",
                    ObservationStage::ActuallyUsed,
                    RecordOutcomeStatus::Passed,
                    "sha256:secret",
                    Some(4),
                )],
            },
        ];

        let report = reconcile_operation_participants(&q, Some(&basis), &sources);
        assert_eq!(
            report.current_applicability,
            CurrentApplicabilityVerdict::Failed
        );
        assert_eq!(report.confirmed_failures.len(), 1);
        assert_eq!(report.stale_records.len(), 1);
        assert!(report.historical_agreement_preserved);
        assert!(report.destination_state_may_predate_attempt);
        assert!(report.missing_records.iter().any(|m| {
            m.record_id == "chk-unit"
                && m.stage == ObservationStage::IndependentlyObserved
                && m.absent_from_complete_sources
                    .contains(&"dest-complete".to_string())
        }));
        assert!(
            report
                .extra_records
                .iter()
                .any(|e| e.record_id == "dest-tag-mutated"
                    && e.destination_without_decision_in_scope)
        );
        // Earliest divergence respects observed_order (stale at order=1 < failure at order=2 < unexpected at order=3).
        let earliest = report.earliest_observable_divergence.as_ref().unwrap();
        assert_eq!(earliest.observed_order, 1);
        assert_eq!(earliest.category, "stale");
        // Zero restricted ID or count leakage anywhere in serialized report!
        assert_eq!(report.restricted_source_count, 1);
        let json_str = serde_json::to_string(&report).unwrap();
        assert!(!json_str.contains("SECRET_RESTRICTED_RECORD_ID_999"));
        assert!(!json_str.contains("restricted-vault"));
        let restricted_summary = report
            .sources
            .iter()
            .find(|s| s.availability == SourceAvailability::Restricted)
            .unwrap();
        assert_eq!(restricted_summary.accessible_record_count, None);

        // Unavailable accepted basis still keeps independently established failures visible!
        let no_basis = reconcile_operation_participants(&q, None, &sources);
        assert_eq!(
            no_basis.expected_coverage_status,
            ExpectedCoverageStatus::UnknownBasis
        );
        assert_eq!(no_basis.confirmed_failures.len(), 1);
        assert_eq!(
            no_basis.current_applicability,
            CurrentApplicabilityVerdict::Failed
        );
    }
}
