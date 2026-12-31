//! The Decapod Inquisition Engine (`DecapodLabs/decapod#2447`).
//!
//! Strictly zero-write, deterministic causal, epistemic, and delivery
//! interrogation layer operating over `decapod.causal-graph.v1` and consistent
//! `PRAGMA query_only = ON` WAL snapshots (`observability_projections/snapshot.rs`).
//!
//! Five native inquisitions:
//! 1. `inquisition.impact` — bounded multi-hop blast-radius rings + blind spots
//! 2. `inquisition.coverage` — 6-bucket epistemic coverage matrix + exact integer denominators (zero synthetic %)
//! 3. `inquisition.root_cause` — domain-agnostic SDLC causal attribution with ranked competing hypotheses & `CauseUnknown` abstention
//! 4. `inquisition.delivery_chain` — 8-link custody chain with deterministic `first_broken_link` pinning
//! 5. `inquisition.handoff` — zero-transcript `PortableContextBundleV2` carrying intent, anchor, claims, rejected alternatives, assumptions, delivery state, and LCM summary handles

pub mod coverage;
pub mod delivery_chain;
pub mod handoff;
pub mod impact;
pub mod root_cause;

use crate::core::causal_graph::{RevisionAnchor, compute_snapshot_revision};
use crate::core::cloud_observation::canonical_json_sha256;
use crate::core::error::DecapodError;
use crate::core::observability_projections::qualification::{BoundedCoverage, TotalsSemantics};
use crate::core::observability_projections::snapshot::ObservationSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::path::Path;
use std::time::Instant;

pub use coverage::{
    CoverageBuckets, CoverageDenominators, CoverageInquisitionQuery, CoverageInquisitionResult,
    CoverageTargetItem, run_coverage_inquisition,
};
pub use delivery_chain::{
    BrokenLinkPin, DeliveryChainInquisitionQuery, DeliveryChainInquisitionResult,
    DeliveryLinkGrade, DeliveryLinkKind, DeliveryLinkStatus, run_delivery_chain_inquisition,
};
pub use handoff::{
    DEFAULT_HANDOFF_OBLIGATIONS_PER_PAGE, HandoffCoverageStatus, HandoffInquisitionQuery,
    HandoffInquisitionResult, HandoffPaginationSummary, HandoffSourceCoverage, LcmSummaryHandle,
    MAX_HANDOFF_OBLIGATIONS_PER_PAGE, PortableContextBundleV2, run_handoff_inquisition,
    run_handoff_inquisition_with_remote_adapter,
};
pub use impact::{
    BlastRadiusRing, ImpactInquisitionQuery, ImpactInquisitionResult, ImpactedEntity,
    run_impact_inquisition,
};
pub use root_cause::{
    CandidateHypothesisInput, CounterevidenceInputSpec, HypothesisCategory, RootCauseHypothesis,
    RootCauseInquisitionQuery, RootCauseInquisitionResult, run_root_cause_inquisition,
};

pub const INQUISITION_SCHEMA_VERSION: &str = "decapod.inquisition.v1";
pub const DEFAULT_INQUISITION_MAX_WALL_CLOCK_MS: u64 = 5_000;
pub const DEFAULT_INQUISITION_MAX_NODES: usize = 512;
pub const DEFAULT_INQUISITION_MAX_EDGES: usize = 1_024;
pub const DEFAULT_INQUISITION_MAX_ROWS: usize = 2_048;
pub const DEFAULT_INQUISITION_MAX_BYTES: usize = 512 * 1024;
pub const MAX_CAPSULE_INQUISITION_QUERIES: usize = 5;

/// Allowlisted read-only RPC operation names for the Inquisition Engine.
pub const ALLOWLISTED_INQUISITION_RPC_OPS: &[&str] = &[
    "inquisition.impact",
    "inquisition.coverage",
    "inquisition.root_cause",
    "inquisition.delivery_chain",
    "inquisition.handoff",
];

pub fn is_inquisition_rpc_op(op: &str) -> bool {
    ALLOWLISTED_INQUISITION_RPC_OPS.contains(&op)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum InquisitionKind {
    Impact,
    Coverage,
    RootCause,
    DeliveryChain,
    Handoff,
}

impl InquisitionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Impact => "impact",
            Self::Coverage => "coverage",
            Self::RootCause => "root_cause",
            Self::DeliveryChain => "delivery_chain",
            Self::Handoff => "handoff",
        }
    }

    pub const fn rpc_op(self) -> &'static str {
        match self {
            Self::Impact => "inquisition.impact",
            Self::Coverage => "inquisition.coverage",
            Self::RootCause => "inquisition.root_cause",
            Self::DeliveryChain => "inquisition.delivery_chain",
            Self::Handoff => "inquisition.handoff",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "impact" | "inquisition.impact" => Some(Self::Impact),
            "coverage" | "inquisition.coverage" => Some(Self::Coverage),
            "root_cause" | "rootcause" | "inquisition.root_cause" => Some(Self::RootCause),
            "delivery_chain" | "deliverychain" | "inquisition.delivery_chain" => {
                Some(Self::DeliveryChain)
            }
            "handoff" | "inquisition.handoff" => Some(Self::Handoff),
            _ => None,
        }
    }
}

/// Explicit per-snapshot wall-clock, node, edge, row, and byte budget telemetry
/// returned alongside every inquisition receipt (aligned with `DecapodLabs/dactyl#202`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotBudgetTelemetry {
    pub wall_clock_ms: u64,
    pub max_wall_clock_ms: u64,
    pub nodes_visited: usize,
    pub max_nodes: usize,
    pub edges_traversed: usize,
    pub max_edges: usize,
    pub rows_scanned: usize,
    pub max_rows: usize,
    pub bytes_read: usize,
    pub max_bytes: usize,
    pub budget_exhausted: bool,
    pub query_only_enforced: bool,
}

impl SnapshotBudgetTelemetry {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        started: Instant,
        nodes_visited: usize,
        edges_traversed: usize,
        rows_scanned: usize,
        bytes_read: usize,
        max_nodes: usize,
        max_edges: usize,
        query_only_enforced: bool,
    ) -> Self {
        let wall_clock_ms = started.elapsed().as_millis() as u64;
        let budget_exhausted = wall_clock_ms >= DEFAULT_INQUISITION_MAX_WALL_CLOCK_MS
            || nodes_visited >= max_nodes
            || edges_traversed >= max_edges
            || rows_scanned >= DEFAULT_INQUISITION_MAX_ROWS
            || bytes_read >= DEFAULT_INQUISITION_MAX_BYTES;
        Self {
            wall_clock_ms,
            max_wall_clock_ms: DEFAULT_INQUISITION_MAX_WALL_CLOCK_MS,
            nodes_visited,
            max_nodes,
            edges_traversed,
            max_edges,
            rows_scanned,
            max_rows: DEFAULT_INQUISITION_MAX_ROWS,
            bytes_read,
            max_bytes: DEFAULT_INQUISITION_MAX_BYTES,
            budget_exhausted,
            query_only_enforced,
        }
    }
}

/// Typed blind-spot marker emitted whenever observation inputs are absent or unmapped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct InquisitionBlindSpot {
    pub code: String,
    pub scope: String,
    pub detail: String,
}

/// Typed epistemic abstention marker emitted whenever an inquisition refuses to fabricate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct InquisitionAbstention {
    pub code: String,
    pub subject: String,
    pub reason: String,
    pub recommended_verification_step: String,
}

/// Deterministic cryptographic receipt returned by every native inquisition (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InquisitionReceipt {
    pub schema_version: String,
    pub inquisition_kind: InquisitionKind,
    pub read_only: bool,
    pub authoritative: bool,
    /// Unconditionally `false`: inquisition queries NEVER grant current readiness.
    pub grants_current_readiness: bool,
    pub query_digest: String,
    pub snapshot_id: String,
    pub snapshot_revision: String,
    pub revision_anchor: RevisionAnchor,
    pub coverage: BoundedCoverage,
    pub budget_telemetry: SnapshotBudgetTelemetry,
    pub result_digest: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blind_spots: Vec<InquisitionBlindSpot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abstentions: Vec<InquisitionAbstention>,
}

/// Uniform envelope pairing a deterministic `InquisitionReceipt` with its typed JSON payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InquisitionEnvelope {
    pub schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub grants_current_readiness: bool,
    pub receipt: InquisitionReceipt,
    pub result: JsonValue,
}

/// Bounded inquisition query specification embeddable inside `context.resolve`
/// and `DeterministicContextCapsule` (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InquisitionQuerySpec {
    pub kind: InquisitionKind,
    #[serde(default)]
    pub params: JsonValue,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finalize_inquisition_receipt<Q: Serialize, R: Serialize>(
    kind: InquisitionKind,
    query: &Q,
    result: &R,
    snapshot: &ObservationSnapshot,
    revision_anchor: RevisionAnchor,
    returned: usize,
    total: Option<usize>,
    partial_response: bool,
    budget_telemetry: SnapshotBudgetTelemetry,
    blind_spots: Vec<InquisitionBlindSpot>,
    abstentions: Vec<InquisitionAbstention>,
) -> Result<InquisitionReceipt, DecapodError> {
    let coverage = BoundedCoverage {
        scope: format!("inquisition.{}", kind.as_str()),
        cursor_or_snapshot_id: snapshot.snapshot_id.clone(),
        returned,
        total,
        totals_semantics: if total.is_some()
            && !partial_response
            && !budget_telemetry.budget_exhausted
        {
            TotalsSemantics::Exact
        } else if total.is_some() {
            TotalsSemantics::Capped
        } else {
            TotalsSemantics::Unknown
        },
        has_more: partial_response || budget_telemetry.budget_exhausted,
        partial_response: partial_response
            || budget_telemetry.budget_exhausted
            || !snapshot.consistency.consistent,
        missing_fields: Vec::new(),
        denial_reasons: Vec::new(),
        staleness_reasons: Vec::new(),
    };
    finalize_inquisition_receipt_with_coverage(
        kind,
        query,
        result,
        snapshot,
        revision_anchor,
        coverage,
        budget_telemetry,
        blind_spots,
        abstentions,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finalize_inquisition_receipt_with_coverage<Q: Serialize, R: Serialize>(
    kind: InquisitionKind,
    query: &Q,
    result: &R,
    snapshot: &ObservationSnapshot,
    revision_anchor: RevisionAnchor,
    coverage: BoundedCoverage,
    budget_telemetry: SnapshotBudgetTelemetry,
    mut blind_spots: Vec<InquisitionBlindSpot>,
    mut abstentions: Vec<InquisitionAbstention>,
) -> Result<InquisitionReceipt, DecapodError> {
    blind_spots.sort();
    blind_spots.dedup();
    abstentions.sort();
    abstentions.dedup();

    let query_val = serde_json::to_value(query)
        .map_err(|e| DecapodError::ValidationError(format!("inquisition query encode: {e}")))?;
    let result_val = serde_json::to_value(result)
        .map_err(|e| DecapodError::ValidationError(format!("inquisition result encode: {e}")))?;

    let query_digest = canonical_json_sha256(&json!({
        "kind": kind.as_str(),
        "query": query_val,
    }))?;
    let result_digest = canonical_json_sha256(&json!({
        "schema_version": INQUISITION_SCHEMA_VERSION,
        "kind": kind.as_str(),
        "result": result_val,
    }))?;

    let snapshot_revision = compute_snapshot_revision(snapshot);

    Ok(InquisitionReceipt {
        schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
        inquisition_kind: kind,
        read_only: true,
        authoritative: false,
        grants_current_readiness: false,
        query_digest,
        snapshot_id: snapshot.snapshot_id.clone(),
        snapshot_revision,
        revision_anchor,
        coverage,
        budget_telemetry,
        result_digest,
        blind_spots,
        abstentions,
    })
}

/// Strictly zero-write dispatcher shared by CLI (`decapod inquisition ...` and
/// `decapod observe inquisition ...`), RPC (`inquisition.*`), HTTP read-only
/// observe server, MCP read-only tools, and `context.resolve` capsules.
pub fn dispatch_inquisition_rpc_op(
    repo_root: &Path,
    op: &str,
    params: &JsonValue,
) -> Result<InquisitionEnvelope, DecapodError> {
    match op {
        "inquisition.impact" => {
            let q: ImpactInquisitionQuery = if params.is_null() {
                ImpactInquisitionQuery::default()
            } else {
                serde_json::from_value(params.clone()).map_err(|e| {
                    DecapodError::ValidationError(format!("INQUISITION_PARAMS_INVALID: {e}"))
                })?
            };
            let (receipt, res) = run_impact_inquisition(repo_root, &q)?;
            Ok(InquisitionEnvelope {
                schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                receipt,
                result: serde_json::to_value(res)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            })
        }
        "inquisition.coverage" => {
            let q: CoverageInquisitionQuery = if params.is_null() {
                CoverageInquisitionQuery::default()
            } else {
                serde_json::from_value(params.clone()).map_err(|e| {
                    DecapodError::ValidationError(format!("INQUISITION_PARAMS_INVALID: {e}"))
                })?
            };
            let (receipt, res) = run_coverage_inquisition(repo_root, &q)?;
            Ok(InquisitionEnvelope {
                schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                receipt,
                result: serde_json::to_value(res)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            })
        }
        "inquisition.root_cause" => {
            let q: RootCauseInquisitionQuery = if params.is_null() {
                RootCauseInquisitionQuery::default()
            } else {
                serde_json::from_value(params.clone()).map_err(|e| {
                    DecapodError::ValidationError(format!("INQUISITION_PARAMS_INVALID: {e}"))
                })?
            };
            let (receipt, res) = run_root_cause_inquisition(repo_root, &q)?;
            Ok(InquisitionEnvelope {
                schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                receipt,
                result: serde_json::to_value(res)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            })
        }
        "inquisition.delivery_chain" => {
            let q: DeliveryChainInquisitionQuery = if params.is_null() {
                DeliveryChainInquisitionQuery::default()
            } else {
                serde_json::from_value(params.clone()).map_err(|e| {
                    DecapodError::ValidationError(format!("INQUISITION_PARAMS_INVALID: {e}"))
                })?
            };
            let (receipt, res) = run_delivery_chain_inquisition(repo_root, &q)?;
            Ok(InquisitionEnvelope {
                schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                receipt,
                result: serde_json::to_value(res)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            })
        }
        "inquisition.handoff" => {
            let q: HandoffInquisitionQuery = if params.is_null() {
                HandoffInquisitionQuery::default()
            } else {
                serde_json::from_value(params.clone()).map_err(|e| {
                    DecapodError::ValidationError(format!("INQUISITION_PARAMS_INVALID: {e}"))
                })?
            };
            let (receipt, res) = run_handoff_inquisition(repo_root, &q)?;
            Ok(InquisitionEnvelope {
                schema_version: INQUISITION_SCHEMA_VERSION.to_string(),
                read_only: true,
                authoritative: false,
                grants_current_readiness: false,
                receipt,
                result: serde_json::to_value(res)
                    .map_err(|e| DecapodError::ValidationError(e.to_string()))?,
            })
        }
        other => Err(DecapodError::ValidationError(format!(
            "READ_ONLY_ENFORCED: operation '{other}' is not an allowlisted inquisition.* operation"
        ))),
    }
}

/// Evaluate a bounded batch of `InquisitionQuerySpec` items for embedding inside
/// `context.resolve` or `DeterministicContextCapsule` (#2447).
pub fn execute_bounded_inquisition_batch(
    repo_root: &Path,
    queries: &[InquisitionQuerySpec],
) -> Result<Vec<InquisitionEnvelope>, DecapodError> {
    if queries.len() > MAX_CAPSULE_INQUISITION_QUERIES {
        return Err(DecapodError::ValidationError(format!(
            "INQUISITION_BATCH_EXCEEDED: at most {MAX_CAPSULE_INQUISITION_QUERIES} inquisition queries may be embedded per context resolution"
        )));
    }
    let mut out = Vec::with_capacity(queries.len());
    for spec in queries {
        out.push(dispatch_inquisition_rpc_op(
            repo_root,
            spec.kind.rpc_op(),
            &spec.params,
        )?);
    }
    Ok(out)
}

pub fn render_inquisition_human(env: &InquisitionEnvelope) -> String {
    let r = &env.receipt;
    format!(
        "Decapod Inquisition: {} ({})\n  snapshot_id: {} | revision: {}\n  anchor: repo={} sha={} status={}\n  read_only: {} | grants_current_readiness: {}\n  blind_spots: {} | abstentions: {} | budget_exhausted: {}\n  query_digest: {}\n  result_digest: {}\n",
        r.inquisition_kind.rpc_op(),
        r.schema_version,
        r.snapshot_id,
        r.snapshot_revision,
        r.revision_anchor.repo_id,
        r.revision_anchor
            .commit_sha
            .as_deref()
            .unwrap_or("<unanchored_sha>"),
        r.revision_anchor.anchor_status.as_str(),
        r.read_only,
        r.grants_current_readiness,
        r.blind_spots.len(),
        r.abstentions.len(),
        r.budget_telemetry.budget_exhausted,
        r.query_digest,
        r.result_digest,
    )
}
