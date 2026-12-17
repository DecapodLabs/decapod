//! Bounded, typed evidence-query selection plans with deterministic execution
//! and replay (`DecapodLabs/decapod#2050`, coordinated with `#2277`/`#2239`).
//!
//! Boundary invariant:
//! - An `EvidenceQueryPlan` is strictly a **read-only proposal for what to
//!   retrieve** over existing authorized knowledge, source, constitution, and
//!   relationship projections.
//! - A plan NEVER grants access, changes policy, mutates repository or SQLite
//!   state, executes generated SQL, performs unbounded graph expansion, or
//!   certifies completion.
//! - Reachability is NEVER authorization: every traversed node/record must
//!   independently pass repository, scope, grant/revocation, and secret
//!   redaction checks before inclusion.

use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::docs;
use crate::core::error::DecapodError;
use crate::core::events;
use crate::core::gatekeeper;
use crate::core::observability_projections::snapshot::{
    ObservationSnapshot, capture_observation_with, is_secret_sensitive_path, open_sqlite_readonly,
    read_source_anchor, validate_repo_bounded_path,
};
use crate::core::org_overlay;
use crate::core::project_specs::config_input_hash;
use crate::core::store::{Store, StoreKind};
use crate::core::time;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

pub const EVIDENCE_QUERY_PLAN_SCHEMA_VERSION: &str = "decapod.evidence-query-plan.v1";
pub const EVIDENCE_QUERY_RESULT_SCHEMA_VERSION: &str = "decapod.evidence-query-result.v1";
pub const EVIDENCE_TAXONOMY_REVISION: &str = "decapod.semantic-taxonomy.v1";

pub const DEFAULT_EVIDENCE_LIMIT: usize = 8;
pub const HARD_MAX_EVIDENCE_LIMIT: usize = 32;
pub const DEFAULT_EVIDENCE_MAX_BYTES: usize = 8_192;
pub const HARD_MAX_EVIDENCE_MAX_BYTES: usize = 65_536;
pub const DEFAULT_TRAVERSAL_DEPTH: usize = 1;
pub const HARD_MAX_TRAVERSAL_DEPTH: usize = 2;
pub const DEFAULT_MAX_NODES: usize = 32;
pub const HARD_MAX_NODES: usize = 64;
pub const DEFAULT_MAX_EDGES: usize = 64;
pub const HARD_MAX_EDGES: usize = 128;
pub const HARD_MAX_SEED_IDS: usize = 16;
pub const HARD_MAX_SYMBOL_CODES: usize = 16;
pub const HARD_MAX_TOUCHED_PATHS: usize = 32;
pub const HARD_MAX_STAGES: usize = 2;
pub const MAX_TOPIC_BYTES: usize = 512;
pub const MAX_EXCERPT_BYTES: usize = 512;
pub const MAX_SCAN_CANDIDATES: usize = 256;
pub const MAX_PLAN_JSON_DEPTH: usize = 16;

// ---------------------------------------------------------------------------
// Versioned Semantic Entity & Relation Descriptors (#2277 / #2239 / #2446)
// ---------------------------------------------------------------------------

/// The 6 closed-loop SDLC strata of `decapod.causal-graph.v1` (#2446).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CausalStratum {
    IntentAndGovernance,
    WorkAndCustody,
    CodeAndStructure,
    EpistemicAndProof,
    BuildProvenanceAndInfra,
    DeliveryRuntimeAndFeedback,
}

impl CausalStratum {
    pub const ALL: [Self; 6] = [
        Self::IntentAndGovernance,
        Self::WorkAndCustody,
        Self::CodeAndStructure,
        Self::EpistemicAndProof,
        Self::BuildProvenanceAndInfra,
        Self::DeliveryRuntimeAndFeedback,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IntentAndGovernance => "intent_and_governance",
            Self::WorkAndCustody => "work_and_custody",
            Self::CodeAndStructure => "code_and_structure",
            Self::EpistemicAndProof => "epistemic_and_proof",
            Self::BuildProvenanceAndInfra => "build_provenance_and_infra",
            Self::DeliveryRuntimeAndFeedback => "delivery_runtime_and_feedback",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "intent_and_governance" | "intent_governance" | "intent" | "governance" => {
                Some(Self::IntentAndGovernance)
            }
            "work_and_custody" | "work_custody" | "work" | "custody" => Some(Self::WorkAndCustody),
            "code_and_structure" | "code_structure" | "code" | "structure" => {
                Some(Self::CodeAndStructure)
            }
            "epistemic_and_proof" | "epistemic_proof" | "epistemic" | "proof" => {
                Some(Self::EpistemicAndProof)
            }
            "build_provenance_and_infra"
            | "build_provenance_infra"
            | "build"
            | "provenance"
            | "infra" => Some(Self::BuildProvenanceAndInfra),
            "delivery_runtime_and_feedback"
            | "delivery_runtime_feedback"
            | "delivery"
            | "runtime"
            | "feedback" => Some(Self::DeliveryRuntimeAndFeedback),
            _ => None,
        }
    }
}

/// Bi-temporal coordinates separating domain validity from observation/recording
/// time and explicit freshness/TTL bounds (#2446).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TemporalFacets {
    /// When the represented fact became valid in the domain (RFC3339 or `<epoch>Z`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<String>,
    /// When the represented fact ceased to be valid in the domain (if bounded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// When the fact or external signal was observed at its source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// When Decapod recorded or projected the item locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    /// Optional freshness horizon beyond which the observation must be treated as stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_until: Option<String>,
    /// Optional hard TTL expiry timestamp for external observations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl TemporalFacets {
    pub fn observed_now(observed_at: impl Into<String>, recorded_at: impl Into<String>) -> Self {
        let obs = observed_at.into();
        Self {
            valid_from: Some(obs.clone()),
            valid_until: None,
            observed_at: Some(obs),
            recorded_at: Some(recorded_at.into()),
            fresh_until: None,
            expires_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SemanticEntityKind {
    // --- Stratum 1: Intent & Governance ---
    Intent,
    Requirement,
    Decision,
    SpecDocument,
    Invariant,
    ConstitutionFragment,
    // --- Stratum 2: Work & Custody ---
    Task,
    WorkUnit,
    Obligation,
    Handoff,
    // --- Stratum 3: Code & Structure ---
    Commit,
    SourceFile,
    Component,
    // --- Stratum 4: Epistemic & Proof ---
    HealthClaim,
    ProofEvent,
    Counterexample,
    KnowledgeEntry,
    FederationNode,
    Event,
    // --- Stratum 5: Build, Provenance & Infra ---
    CiRun,
    BuildArtifact,
    IacUnit,
    // --- Stratum 6: Delivery, Runtime & Feedback ---
    Environment,
    Rollout,
    RuntimeSignal,
    Incident,
    InstitutionalLesson,
}

impl SemanticEntityKind {
    /// All canonical closed-loop SDLC causal entity kinds across the 6 strata (#2446).
    /// Covers all 22 core closed-loop causal entity families (24 distinct typed variants
    /// when `WorkUnit` and `InstitutionalLesson` are represented explicitly, plus
    /// legacy `FederationNode`, `Event`, and `ConstitutionFragment` retained for v1 parity).
    pub const CAUSAL_TAXONOMY: [Self; 24] = [
        Self::Intent,
        Self::Requirement,
        Self::Decision,
        Self::SpecDocument,
        Self::Invariant,
        Self::Task,
        Self::WorkUnit,
        Self::Obligation,
        Self::Handoff,
        Self::Commit,
        Self::SourceFile,
        Self::Component,
        Self::HealthClaim,
        Self::ProofEvent,
        Self::Counterexample,
        Self::KnowledgeEntry,
        Self::CiRun,
        Self::BuildArtifact,
        Self::IacUnit,
        Self::Environment,
        Self::Rollout,
        Self::RuntimeSignal,
        Self::Incident,
        Self::InstitutionalLesson,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::Requirement => "requirement",
            Self::Decision => "decision",
            Self::SpecDocument => "spec_document",
            Self::Invariant => "invariant",
            Self::ConstitutionFragment => "constitution_fragment",
            Self::Task => "task",
            Self::WorkUnit => "work_unit",
            Self::Obligation => "obligation",
            Self::Handoff => "handoff",
            Self::Commit => "commit",
            Self::SourceFile => "source_file",
            Self::Component => "component",
            Self::HealthClaim => "health_claim",
            Self::ProofEvent => "proof_event",
            Self::Counterexample => "counterexample",
            Self::KnowledgeEntry => "knowledge_entry",
            Self::FederationNode => "federation_node",
            Self::Event => "event",
            Self::CiRun => "ci_run",
            Self::BuildArtifact => "build_artifact",
            Self::IacUnit => "iac_unit",
            Self::Environment => "environment",
            Self::Rollout => "rollout",
            Self::RuntimeSignal => "runtime_signal",
            Self::Incident => "incident",
            Self::InstitutionalLesson => "institutional_lesson",
        }
    }

    pub const fn stratum(self) -> CausalStratum {
        match self {
            Self::Intent
            | Self::Requirement
            | Self::Decision
            | Self::SpecDocument
            | Self::Invariant
            | Self::ConstitutionFragment => CausalStratum::IntentAndGovernance,
            Self::Task | Self::WorkUnit | Self::Obligation | Self::Handoff => {
                CausalStratum::WorkAndCustody
            }
            Self::Commit | Self::SourceFile | Self::Component => CausalStratum::CodeAndStructure,
            Self::HealthClaim
            | Self::ProofEvent
            | Self::Counterexample
            | Self::KnowledgeEntry
            | Self::FederationNode
            | Self::Event => CausalStratum::EpistemicAndProof,
            Self::CiRun | Self::BuildArtifact | Self::IacUnit => {
                CausalStratum::BuildProvenanceAndInfra
            }
            Self::Environment
            | Self::Rollout
            | Self::RuntimeSignal
            | Self::Incident
            | Self::InstitutionalLesson => CausalStratum::DeliveryRuntimeAndFeedback,
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "intent" => Some(Self::Intent),
            "requirement" | "req" => Some(Self::Requirement),
            "decision" | "adr" => Some(Self::Decision),
            "spec_document" | "spec" | "living_spec" => Some(Self::SpecDocument),
            "invariant" => Some(Self::Invariant),
            "constitution_fragment" => Some(Self::ConstitutionFragment),
            "task" | "todo" => Some(Self::Task),
            "work_unit" | "workunit" => Some(Self::WorkUnit),
            "obligation" => Some(Self::Obligation),
            "handoff" => Some(Self::Handoff),
            "commit" => Some(Self::Commit),
            "source_file" | "file" => Some(Self::SourceFile),
            "component" | "symbol" => Some(Self::Component),
            "health_claim" | "claim" => Some(Self::HealthClaim),
            "proof_event" | "eval_run" | "proof" => Some(Self::ProofEvent),
            "counterexample" => Some(Self::Counterexample),
            "knowledge_entry" | "knowledge" => Some(Self::KnowledgeEntry),
            "federation_node" | "federation" => Some(Self::FederationNode),
            "event" => Some(Self::Event),
            "ci_run" | "ci" => Some(Self::CiRun),
            "build_artifact" | "artifact" | "sbom" | "slsa" => Some(Self::BuildArtifact),
            "iac_unit" | "iac" | "stack" => Some(Self::IacUnit),
            "environment" | "env" => Some(Self::Environment),
            "rollout" | "deployment" | "canary" | "feature_flag" => Some(Self::Rollout),
            "runtime_signal" | "alert" | "slo" | "telemetry" => Some(Self::RuntimeSignal),
            "incident" | "postmortem" => Some(Self::Incident),
            "institutional_lesson" | "lesson" => Some(Self::InstitutionalLesson),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipBasis {
    ExplicitFk,
    ValidatedRef,
    RecordedAssertion,
    AdvisoryLink,
    WitnessedEffect,
    CryptographicBinding,
    ExternalObservation,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TraversalDirection {
    None,
    Outbound,
    Inbound,
}

/// Traversal support classification advertised in the semantic inventory contract (#2277, #2394, #2494).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TraversalSupportClass {
    ReverseTraversable,
    DirectionalOnly,
    Unsupported,
}

/// Classify a [`SemanticRelationDescriptor`]'s traversal directionality support.
pub fn descriptor_traversal_support(desc: &SemanticRelationDescriptor) -> TraversalSupportClass {
    let has_out = desc
        .admissible_directions
        .contains(&TraversalDirection::Outbound);
    let has_in = desc
        .admissible_directions
        .contains(&TraversalDirection::Inbound);
    match (has_out, has_in) {
        (true, true) => TraversalSupportClass::ReverseTraversable,
        (true, false) | (false, true) => TraversalSupportClass::DirectionalOnly,
        (false, false) => TraversalSupportClass::Unsupported,
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct SemanticRelationDescriptor {
    pub id: &'static str,
    pub from_entity: SemanticEntityKind,
    pub to_entity: SemanticEntityKind,
    pub admissible_directions: &'static [TraversalDirection],
    pub cycles_allowed: bool,
    pub relationship_basis: RelationshipBasis,
    pub cross_namespace_auto_link: bool,
    pub authority_semantics: &'static str,
}

const OUTBOUND_AND_INBOUND: &[TraversalDirection] =
    &[TraversalDirection::Outbound, TraversalDirection::Inbound];
const OUTBOUND_ONLY: &[TraversalDirection] = &[TraversalDirection::Outbound];

/// Versioned semantic relation descriptors grounded in `docs/datastore-v2/logical_contract_v1.json`.
pub fn semantic_relation_descriptors() -> &'static [SemanticRelationDescriptor] {
    &[
        SemanticRelationDescriptor {
            id: "federation_node_edge_advisory",
            from_entity: SemanticEntityKind::FederationNode,
            to_entity: SemanticEntityKind::FederationNode,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: true,
            relationship_basis: RelationshipBasis::AdvisoryLink,
            cross_namespace_auto_link: false,
            authority_semantics: "Advisory typed multigraph edge between federation nodes; cycles allowed; never confers authoritative obligation or proof status.",
        },
        SemanticRelationDescriptor {
            id: "knowledge_supersession_link",
            from_entity: SemanticEntityKind::KnowledgeEntry,
            to_entity: SemanticEntityKind::KnowledgeEntry,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: true,
            relationship_basis: RelationshipBasis::AdvisoryLink,
            cross_namespace_auto_link: false,
            authority_semantics: "Advisory replacement lineage between repository knowledge records; preserves historical superseded rows by ID.",
        },
        SemanticRelationDescriptor {
            id: "knowledge_claim_advisory_link",
            from_entity: SemanticEntityKind::KnowledgeEntry,
            to_entity: SemanticEntityKind::HealthClaim,
            admissible_directions: OUTBOUND_ONLY,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::AdvisoryLink,
            cross_namespace_auto_link: false,
            authority_semantics: "Optional advisory citation from a knowledge entry to a health claim; never auto-links across namespaces.",
        },
        SemanticRelationDescriptor {
            id: "decision_federation_node_link",
            from_entity: SemanticEntityKind::Decision,
            to_entity: SemanticEntityKind::FederationNode,
            admissible_directions: OUTBOUND_ONLY,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::AdvisoryLink,
            cross_namespace_auto_link: false,
            authority_semantics: "Optional advisory projection from a recorded decision to a federation knowledge node.",
        },
        SemanticRelationDescriptor {
            id: "task_dependency_resolved_fk",
            from_entity: SemanticEntityKind::Task,
            to_entity: SemanticEntityKind::Task,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: true,
            relationship_basis: RelationshipBasis::ExplicitFk,
            cross_namespace_auto_link: false,
            authority_semantics: "Resolved relational FK dependency edge between existing tasks inside one repository.",
        },
        SemanticRelationDescriptor {
            id: "obligation_dependency_edge",
            from_entity: SemanticEntityKind::Obligation,
            to_entity: SemanticEntityKind::Obligation,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: true,
            relationship_basis: RelationshipBasis::ExplicitFk,
            cross_namespace_auto_link: false,
            authority_semantics: "Authoritative operational dependency graph between obligations; distinct from advisory node_edges.",
        },
        SemanticRelationDescriptor {
            id: "proof_event_claim_fk",
            from_entity: SemanticEntityKind::ProofEvent,
            to_entity: SemanticEntityKind::HealthClaim,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExplicitFk,
            cross_namespace_auto_link: false,
            authority_semantics: "Immutable historical proof evidence bound to a health claim.",
        },
        SemanticRelationDescriptor {
            id: "intent_to_requirement_derivation",
            from_entity: SemanticEntityKind::Requirement,
            to_entity: SemanticEntityKind::Intent,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::RecordedAssertion,
            cross_namespace_auto_link: false,
            authority_semantics: "Requirement derived from an explicit governed intent anchor; read-only projection does not grant readiness.",
        },
        SemanticRelationDescriptor {
            id: "task_to_intent_custody",
            from_entity: SemanticEntityKind::Task,
            to_entity: SemanticEntityKind::Intent,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ValidatedRef,
            cross_namespace_auto_link: false,
            authority_semantics: "Task custody bound to canonical intent anchor without waiving execution proof.",
        },
        SemanticRelationDescriptor {
            id: "commit_revision_anchor",
            from_entity: SemanticEntityKind::WorkUnit,
            to_entity: SemanticEntityKind::Commit,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::CryptographicBinding,
            cross_namespace_auto_link: false,
            authority_semantics: "Cryptographic SHA-1 or SHA-256 commit anchoring for workunit custody; never substitutes for current validation.",
        },
        SemanticRelationDescriptor {
            id: "commit_to_source_file_impact",
            from_entity: SemanticEntityKind::Commit,
            to_entity: SemanticEntityKind::SourceFile,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::CryptographicBinding,
            cross_namespace_auto_link: false,
            authority_semantics: "Git-anchored file modification edge from commit to repository source path.",
        },
        SemanticRelationDescriptor {
            id: "spec_to_source_file_coverage",
            from_entity: SemanticEntityKind::SpecDocument,
            to_entity: SemanticEntityKind::SourceFile,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ValidatedRef,
            cross_namespace_auto_link: false,
            authority_semantics: "Authored living-spec reference to repository source file; coverage is descriptive, not proof.",
        },
        SemanticRelationDescriptor {
            id: "ci_run_commit_observation",
            from_entity: SemanticEntityKind::CiRun,
            to_entity: SemanticEntityKind::Commit,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExternalObservation,
            cross_namespace_auto_link: false,
            authority_semantics: "Read-only external CI observation anchored to commit SHA; grants_readiness is strictly false.",
        },
        SemanticRelationDescriptor {
            id: "build_artifact_provenance_binding",
            from_entity: SemanticEntityKind::BuildArtifact,
            to_entity: SemanticEntityKind::Commit,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::CryptographicBinding,
            cross_namespace_auto_link: false,
            authority_semantics: "Digest-bound SBOM/SLSA build artifact provenance anchored to commit SHA; grants_readiness is strictly false.",
        },
        SemanticRelationDescriptor {
            id: "iac_unit_environment_impact",
            from_entity: SemanticEntityKind::IacUnit,
            to_entity: SemanticEntityKind::Environment,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExternalObservation,
            cross_namespace_auto_link: false,
            authority_semantics: "Read-only external IaC stack/plan/drift observation targeting a deployment environment; grants_readiness is strictly false.",
        },
        SemanticRelationDescriptor {
            id: "rollout_environment_delivery",
            from_entity: SemanticEntityKind::Rollout,
            to_entity: SemanticEntityKind::Environment,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExternalObservation,
            cross_namespace_auto_link: false,
            authority_semantics: "Read-only external rollout/canary/feature-flag observation targeting an environment; grants_readiness is strictly false.",
        },
        SemanticRelationDescriptor {
            id: "runtime_signal_incident_correlation",
            from_entity: SemanticEntityKind::Incident,
            to_entity: SemanticEntityKind::RuntimeSignal,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExternalObservation,
            cross_namespace_auto_link: false,
            authority_semantics: "Read-only external correlation between an incident/postmortem and an observed runtime alert/SLO signal.",
        },
        SemanticRelationDescriptor {
            id: "lesson_regression_task_closure",
            from_entity: SemanticEntityKind::InstitutionalLesson,
            to_entity: SemanticEntityKind::Task,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ValidatedRef,
            cross_namespace_auto_link: false,
            authority_semantics: "Closed-loop feedback edge binding an institutional lesson or postmortem finding to a governed regression task.",
        },
        SemanticRelationDescriptor {
            id: "external_source_advisory_retrieval",
            from_entity: SemanticEntityKind::KnowledgeEntry,
            to_entity: SemanticEntityKind::Decision,
            admissible_directions: OUTBOUND_ONLY,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ExternalObservation,
            cross_namespace_auto_link: false,
            authority_semantics: "Advisory retrieval or citation of a local document or external search result; strictly non-authoritative and never creates an adopted repository decision (#2494).",
        },
        SemanticRelationDescriptor {
            id: "adopted_decision_supersession",
            from_entity: SemanticEntityKind::Decision,
            to_entity: SemanticEntityKind::Decision,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::ValidatedRef,
            cross_namespace_auto_link: false,
            authority_semantics: "Authorized repository-scoped decision version supersession lineage across independent sessions within the same (repo_id, decision_id, scope) (#2494).",
        },
        SemanticRelationDescriptor {
            id: "adopted_decision_bound_check",
            from_entity: SemanticEntityKind::ProofEvent,
            to_entity: SemanticEntityKind::Decision,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: false,
            relationship_basis: RelationshipBasis::CryptographicBinding,
            cross_namespace_auto_link: false,
            authority_semantics: "Reverse-traversable check binding to an exact adopted (decision_id, decision_version, decision_digest, scope) and pinned (commit, tree); preserves historical pass separately from current applicability (#2494).",
        },
        SemanticRelationDescriptor {
            id: "bound_check_dependent_obligation",
            from_entity: SemanticEntityKind::Obligation,
            to_entity: SemanticEntityKind::ProofEvent,
            admissible_directions: OUTBOUND_AND_INBOUND,
            cycles_allowed: true,
            relationship_basis: RelationshipBasis::ValidatedRef,
            cross_namespace_auto_link: false,
            authority_semantics: "Reverse-traversable obligation dependency on a bound check; invalidation marks dependent obligations as reassessment_required without fabricating a test failure (#2494).",
        },
    ]
}

pub fn lookup_relation_descriptor(id: &str) -> Option<&'static SemanticRelationDescriptor> {
    semantic_relation_descriptors()
        .iter()
        .find(|desc| desc.id == id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolResolution {
    Canonical(&'static str),
    Ambiguous(&'static [&'static str]),
    Unknown,
}

/// Resolve repository-owned controlled vocabulary codes against `EVIDENCE_TAXONOMY_REVISION`.
/// Unknown or conflicting aliases never silently merge or broaden a query.
pub fn resolve_controlled_symbol(code: &str) -> SymbolResolution {
    match code.trim() {
        "topic:architecture" | "architecture" => SymbolResolution::Canonical("topic:architecture"),
        "topic:security" | "security" => SymbolResolution::Canonical("topic:security"),
        "topic:retrieval" | "retrieval" | "alias:context_graph" => {
            SymbolResolution::Canonical("topic:retrieval")
        }
        "topic:governance" | "governance" => SymbolResolution::Canonical("topic:governance"),
        "topic:storage" | "storage" => SymbolResolution::Canonical("topic:storage"),
        "topic:validation" | "validation" => SymbolResolution::Canonical("topic:validation"),
        "topic:proof" | "proof" => SymbolResolution::Canonical("topic:proof"),
        "topic:custody" | "custody" => SymbolResolution::Canonical("topic:custody"),
        "topic:interfaces" | "interfaces" => SymbolResolution::Canonical("topic:interfaces"),
        "topic:operations" | "operations" => SymbolResolution::Canonical("topic:operations"),
        "entity:knowledge_entry" => SymbolResolution::Canonical("entity:knowledge_entry"),
        "entity:federation_node" => SymbolResolution::Canonical("entity:federation_node"),
        "entity:decision" => SymbolResolution::Canonical("entity:decision"),
        "entity:health_claim" => SymbolResolution::Canonical("entity:health_claim"),
        "entity:task" => SymbolResolution::Canonical("entity:task"),
        "entity:obligation" => SymbolResolution::Canonical("entity:obligation"),
        "entity:proof_event" => SymbolResolution::Canonical("entity:proof_event"),
        "entity:source_file" => SymbolResolution::Canonical("entity:source_file"),
        // Declared conflicting legacy aliases fail transparently as ambiguous rather than merging.
        "alias:scope" | "ambiguous:scope" => {
            SymbolResolution::Ambiguous(&["topic:custody", "topic:security"])
        }
        "alias:claim" | "ambiguous:claim" => {
            SymbolResolution::Ambiguous(&["entity:health_claim", "topic:proof"])
        }
        _ => SymbolResolution::Unknown,
    }
}

fn symbol_match_keywords(canonical: &str) -> &'static [&'static str] {
    match canonical {
        "topic:architecture" => &["architecture", "module", "boundary", "kernel", "component"],
        "topic:security" => &[
            "security",
            "auth",
            "grant",
            "secret",
            "redaction",
            "confinement",
        ],
        "topic:retrieval" => &[
            "retrieval",
            "context",
            "query",
            "knowledge",
            "graph",
            "replay",
        ],
        "topic:governance" => &["governance", "plan", "intent", "policy", "checkpoint"],
        "topic:storage" => &["storage", "sqlite", "schema", "database", "compaction"],
        "topic:validation" => &["validation", "validate", "gate", "verify", "check"],
        "topic:proof" => &["proof", "claim", "evidence", "attestation", "receipt"],
        "topic:custody" => &["custody", "lease", "worktree", "ownership", "fence"],
        "topic:interfaces" => &["interface", "rpc", "cli", "contract", "api"],
        "topic:operations" => &["operations", "runbook", "deploy", "release", "incident"],
        _ => &[],
    }
}

// ---------------------------------------------------------------------------
// Strictly Allowlisted Read-Only Selection Plan AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceQueryMode {
    #[default]
    ReadOnly,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceTarget {
    Source,
    Knowledge,
    Relationship,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityClass {
    AdvisoryKnowledge,
    DeclaredDecision,
    RecordedAssertion,
    GovernedSource,
    BindingConstitution,
    ProofEvidence,
    DerivedCache,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Active,
    Disputed,
    Superseded,
    Deprecated,
    Open,
    Completed,
    Met,
    Failed,
    Revoked,
}

impl EvidenceStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Disputed => "disputed",
            Self::Superseded => "superseded",
            Self::Deprecated => "deprecated",
            Self::Open => "open",
            Self::Completed => "completed",
            Self::Met => "met",
            Self::Failed => "failed",
            Self::Revoked => "revoked",
        }
    }

    pub fn from_record_status(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "active" | "current" => Some(Self::Active),
            "disputed" | "contradicted" => Some(Self::Disputed),
            "superseded" => Some(Self::Superseded),
            "deprecated" | "archived" => Some(Self::Deprecated),
            "open" | "in_progress" | "pending" => Some(Self::Open),
            "completed" | "done" => Some(Self::Completed),
            "met" | "passed" | "verified" => Some(Self::Met),
            "failed" | "fail" => Some(Self::Failed),
            "revoked" | "expired" => Some(Self::Revoked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceOrder {
    #[default]
    CanonicalIdAsc,
    RelevanceDescIdAsc,
    UpdatedAtDescIdAsc,
    EventSeqAsc,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TimeIntervalFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RelationshipTraversalSpec {
    pub relation_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_entity_kind: Option<SemanticEntityKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_entity_kind: Option<SemanticEntityKind>,
    #[serde(default)]
    pub edge_types: Vec<String>,
    #[serde(default = "default_traversal_direction")]
    pub direction: TraversalDirection,
    pub seed_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_entity_kind: Option<SemanticEntityKind>,
    #[serde(default = "default_traversal_depth")]
    pub max_depth: usize,
    #[serde(default = "default_max_nodes")]
    pub max_nodes: usize,
    #[serde(default = "default_max_edges")]
    pub max_edges: usize,
}

fn default_traversal_direction() -> TraversalDirection {
    TraversalDirection::Outbound
}

fn default_traversal_depth() -> usize {
    DEFAULT_TRAVERSAL_DEPTH
}

fn default_max_nodes() -> usize {
    DEFAULT_MAX_NODES
}

fn default_max_edges() -> usize {
    DEFAULT_MAX_EDGES
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageBindField {
    SeedIds,
    ClaimIds,
    SourcePaths,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DependentStageSpec {
    pub stage_id: String,
    pub depends_on_stage: String,
    pub target: EvidenceTarget,
    pub bind_field: StageBindField,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation_kind: Option<String>,
    #[serde(default = "default_evidence_limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PinnedSnapshotAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_revision_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_doc_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sqlite_data_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_event_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taxonomy_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceQueryCursor {
    pub plan_digest: String,
    pub snapshot_revision_digest: String,
    pub offset: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_record_id: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceQueryPlan {
    #[serde(default = "default_plan_schema_version")]
    pub schema_version: String,
    #[serde(default)]
    pub mode: EvidenceQueryMode,
    pub target: EvidenceTarget,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub touched_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(default)]
    pub entity_kinds: Vec<SemanticEntityKind>,
    #[serde(default)]
    pub claim_kinds: Vec<String>,
    #[serde(default)]
    pub symbol_codes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relationship: Option<RelationshipTraversalSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_interval: Option<TimeIntervalFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default)]
    pub statuses: Vec<EvidenceStatus>,
    #[serde(default)]
    pub authority_classes: Vec<AuthorityClass>,
    #[serde(default)]
    pub order_by: EvidenceOrder,
    #[serde(default = "default_evidence_limit")]
    pub limit: usize,
    #[serde(default = "default_evidence_max_bytes")]
    pub max_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_snapshot: Option<PinnedSnapshotAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<EvidenceQueryCursor>,
    #[serde(default)]
    pub stages: Vec<DependentStageSpec>,
    #[serde(default)]
    pub revoked_grants: Vec<String>,
}

fn default_plan_schema_version() -> String {
    EVIDENCE_QUERY_PLAN_SCHEMA_VERSION.to_string()
}

fn default_scope() -> String {
    "repo".to_string()
}

fn default_evidence_limit() -> usize {
    DEFAULT_EVIDENCE_LIMIT
}

fn default_evidence_max_bytes() -> usize {
    DEFAULT_EVIDENCE_MAX_BYTES
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdmittedEvidenceQueryPlan {
    pub plan_digest: String,
    pub normalized_plan: EvidenceQueryPlan,
}

// ---------------------------------------------------------------------------
// Deterministic Replayable Read Receipt
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceQueryStatus {
    Ok,
    NoMatch,
    Ambiguous,
    Denied,
    StaleSource,
    ProjectionStale,
    Unavailable,
    Unsupported,
    OverBudget,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotRevision {
    pub snapshot_id: String,
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_doc_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sqlite_data_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_event_seq: Option<u64>,
    pub policy_revision: String,
    pub taxonomy_revision: String,
    pub store_watermark: String,
    pub as_of: String,
    pub consistent: bool,
    pub snapshot_revision_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EdgeProvenance {
    pub relation_kind: String,
    pub relationship_basis: RelationshipBasis,
    pub edge_type: String,
    pub from_id: String,
    pub to_id: String,
    pub direction: TraversalDirection,
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub id: String,
    pub entity_kind: SemanticEntityKind,
    pub record_kind: String,
    pub title: String,
    pub excerpt: String,
    pub scope: String,
    pub status: String,
    pub authority_class: AuthorityClass,
    pub provenance: Vec<String>,
    pub provenance_class: String,
    pub freshness: String,
    pub source_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_observation: BTreeMap<String, String>,
    pub selection_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_provenance: Option<EdgeProvenance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceCoverage {
    pub total_candidates: usize,
    pub authorized_candidates: usize,
    pub returned_count: usize,
    pub scanned_nodes: usize,
    pub scanned_edges: usize,
    pub content_bytes: usize,
    pub max_depth_reached: usize,
    pub cycles_detected: usize,
    pub complete: bool,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truncation_reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RedactedDisposition {
    pub code: String,
    pub entity_kind: Option<SemanticEntityKind>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnresolvedReference {
    pub code: String,
    pub reference: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceDispositions {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub excluded: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<RedactedDisposition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<UnresolvedReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceQueryResult {
    pub schema_version: String,
    pub plan_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub status: EvidenceQueryStatus,
    pub plan_digest: String,
    pub normalized_plan: EvidenceQueryPlan,
    pub snapshot_revision: SnapshotRevision,
    pub results: Vec<EvidenceRecord>,
    pub coverage: EvidenceCoverage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<EvidenceQueryCursor>,
    pub dispositions: EvidenceDispositions,
    pub result_digest: String,
}

// ---------------------------------------------------------------------------
// Fail-Closed Admission Validator
// ---------------------------------------------------------------------------

const FORBIDDEN_PLAN_KEYS: &[&str] = &[
    "$where",
    "$regex",
    "$expr",
    "sql",
    "raw_sql",
    "query_sql",
    "where_clause",
    "raw_table",
    "table",
    "mutate",
    "write",
    "delete",
    "drop",
    "insert",
    "update",
    "grant",
    "approve",
    "certify",
    "promote",
    "bypass",
    "eval",
    "exec",
    "shell",
    "command",
    "regex",
];

const ALLOWLISTED_CLAIM_KINDS: &[&str] = &[
    "decision",
    "preference",
    "lesson",
    "commitment",
    "observation",
    "handoff",
    "project",
    "person",
    "assertion",
    "invariance",
    "evidence",
    "source_anchor",
    "constitution_rule",
    "knowledge",
    "obligation",
    "task",
    "proof_event",
];

const ALLOWLISTED_NODE_EDGE_TYPES: &[&str] = &[
    "relates_to",
    "depends_on",
    "supersedes",
    "invalidated_by",
    "source",
];

fn plan_rejection(code: &str, detail: impl AsRef<str>) -> DecapodError {
    DecapodError::ValidationError(format!(
        "EVIDENCE_QUERY_PLAN_REJECTED[{code}]: {}",
        detail.as_ref()
    ))
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn canonical_json_bytes(value: &impl Serialize) -> Result<Vec<u8>, DecapodError> {
    serde_json::to_vec(value)
        .map_err(|e| DecapodError::ValidationError(format!("evidence query serialization: {e}")))
}

fn inspect_raw_plan_value(value: &Value, depth: usize) -> Result<(), DecapodError> {
    if depth > MAX_PLAN_JSON_DEPTH {
        return Err(plan_rejection(
            "PLAN_DEPTH_EXCEEDED",
            format!("plan JSON nesting depth exceeds {MAX_PLAN_JSON_DEPTH}"),
        ));
    }
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
        Value::String(s) => {
            if s.as_bytes().contains(&0) {
                return Err(plan_rejection(
                    "FORBIDDEN_NUL_BYTE",
                    "plan contains NUL (0x00) byte",
                ));
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                inspect_raw_plan_value(item, depth + 1)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                if k.as_bytes().contains(&0) {
                    return Err(plan_rejection(
                        "FORBIDDEN_NUL_BYTE",
                        "plan key contains NUL (0x00) byte",
                    ));
                }
                let lower = k.to_ascii_lowercase();
                if FORBIDDEN_PLAN_KEYS.contains(&lower.as_str()) || lower.starts_with('$') {
                    return Err(plan_rejection(
                        "FORBIDDEN_OPERATOR_OR_INTENT",
                        format!("disallowed operator or mutating key '{k}'"),
                    ));
                }
                inspect_raw_plan_value(v, depth + 1)?;
            }
            Ok(())
        }
    }
}

fn check_no_query_escape_hatch(field: &str, text: &str) -> Result<(), DecapodError> {
    if text.as_bytes().contains(&0) {
        return Err(plan_rejection(
            "FORBIDDEN_NUL_BYTE",
            format!("field '{field}' contains NUL byte"),
        ));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | ' '))
    {
        return Err(plan_rejection(
            "CONTROL_CHAR_REJECTED",
            format!("field '{field}' contains forbidden control characters"),
        ));
    }
    let upper = text.to_ascii_uppercase();
    for forbidden in [
        "SELECT ", "UNION ", "DROP ", "DELETE ", "INSERT ", "UPDATE ", "PRAGMA ", "ATTACH ",
        "DETACH ", "ALTER ", ";--", "/*", "*/",
    ] {
        if upper.contains(forbidden) {
            return Err(plan_rejection(
                "QUERY_ESCAPE_HATCH_REJECTED",
                format!("field '{field}' contains forbidden SQL/query escape token '{forbidden}'"),
            ));
        }
    }
    for unsafe_regex in ["(?=", "(?!", "(?<", ".*.*", "+)+", "*)+", "\\1", "\\2"] {
        if text.contains(unsafe_regex) {
            return Err(plan_rejection(
                "UNSAFE_EXPRESSION_REJECTED",
                format!("field '{field}' contains disallowed regex/expression construct"),
            ));
        }
    }
    if text.contains(';') {
        return Err(plan_rejection(
            "QUERY_ESCAPE_HATCH_REJECTED",
            format!("field '{field}' contains disallowed statement separator ';'"),
        ));
    }
    Ok(())
}

fn validate_plan_scope(scope: &str) -> Result<String, DecapodError> {
    let trimmed = scope.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err(plan_rejection(
            "INVALID_SCOPE",
            "scope must be 1..=256 UTF-8 bytes",
        ));
    }
    check_no_query_escape_hatch("scope", trimmed)?;
    match trimmed {
        "root" | "repo" | "specs" | "operations" | "runbooks" => Ok(trimmed.to_string()),
        "user" | "private" | "global" | "all" | "*" => Err(plan_rejection(
            "UNAUTHORIZED_SCOPE",
            format!("scope '{trimmed}' is not admissible for repository evidence retrieval"),
        )),
        _ if trimmed.starts_with("task:") => {
            let id = &trimmed["task:".len()..];
            if id.is_empty()
                || id.len() > 128
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                return Err(plan_rejection(
                    "INVALID_SCOPE",
                    format!("malformed task scope '{trimmed}'"),
                ));
            }
            Ok(trimmed.to_string())
        }
        _ if trimmed.starts_with("path:") => {
            let rel = &trimmed["path:".len()..];
            validate_relative_scope_path("scope", rel)?;
            Ok(format!("path:{rel}"))
        }
        _ => Err(plan_rejection(
            "UNAUTHORIZED_SCOPE",
            format!("unsupported scope '{trimmed}'"),
        )),
    }
}

fn validate_relative_scope_path(field: &str, rel: &str) -> Result<(), DecapodError> {
    if rel.is_empty() || rel.len() > 512 || rel.starts_with('/') || rel.contains('\\') {
        return Err(plan_rejection(
            "UNAUTHORIZED_SCOPE",
            format!("{field} path '{rel}' must be a bounded repo-relative POSIX path"),
        ));
    }
    let path = Path::new(rel);
    if !path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(plan_rejection(
            "PATH_TRAVERSAL_REJECTED",
            format!("{field} path '{rel}' contains disallowed traversal components"),
        ));
    }
    if is_secret_sensitive_path(rel)
        || rel.starts_with(".decapod/data")
        || rel.starts_with(".decapod/managed/sessions")
        || rel.starts_with(".git")
    {
        return Err(plan_rejection(
            "UNAUTHORIZED_SCOPE",
            format!("{field} path '{rel}' targets a restricted or secret-sensitive path"),
        ));
    }
    Ok(())
}

/// Parse RFC3339 (`2026-12-10T00:00:00Z`) or unix-epoch-Z (`1796965160Z`) into UTC seconds.
pub fn parse_timestamp_seconds(raw: &str) -> Result<i64, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(plan_rejection(
            "MALFORMED_TIMESTAMP",
            format!("invalid timestamp '{raw}'"),
        ));
    }
    if let Some(secs_str) = trimmed.strip_suffix('Z')
        && !secs_str.is_empty()
        && secs_str.bytes().all(|b| b.is_ascii_digit())
    {
        return secs_str.parse::<i64>().map_err(|_| {
            plan_rejection("MALFORMED_TIMESTAMP", format!("invalid epoch-Z '{raw}'"))
        });
    }
    time::parse_rfc3339(trimmed)
        .map(|dt| dt.unix_timestamp())
        .map_err(|_| plan_rejection("MALFORMED_TIMESTAMP", format!("invalid RFC3339 '{raw}'")))
}

fn validate_identifier_token(field: &str, id: &str) -> Result<String, DecapodError> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return Err(plan_rejection(
            "INVALID_IDENTIFIER",
            format!("{field} identifier must be 1..=160 bytes"),
        ));
    }
    check_no_query_escape_hatch(field, trimmed)?;
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/'))
    {
        return Err(plan_rejection(
            "INVALID_IDENTIFIER",
            format!("{field} identifier '{trimmed}' contains disallowed characters"),
        ));
    }
    Ok(trimmed.to_string())
}

/// Parse and validate a raw JSON plan value fail-closed.
pub fn admit_evidence_query_plan_value(
    raw: &Value,
) -> Result<AdmittedEvidenceQueryPlan, DecapodError> {
    if !raw.is_object() {
        return Err(plan_rejection(
            "INVALID_PLAN_SHAPE",
            "evidence query plan must be a JSON object",
        ));
    }
    inspect_raw_plan_value(raw, 0)?;
    let plan: EvidenceQueryPlan = serde_json::from_value(raw.clone()).map_err(|e| {
        plan_rejection(
            "UNKNOWN_OR_INVALID_FIELD",
            format!("plan failed strict allowlist schema validation: {e}"),
        )
    })?;
    admit_evidence_query_plan(plan)
}

/// Validate and canonicalize a typed `EvidenceQueryPlan` fail-closed before any execution.
pub fn admit_evidence_query_plan(
    mut plan: EvidenceQueryPlan,
) -> Result<AdmittedEvidenceQueryPlan, DecapodError> {
    if plan.schema_version != EVIDENCE_QUERY_PLAN_SCHEMA_VERSION {
        return Err(plan_rejection(
            "UNSUPPORTED_SCHEMA_VERSION",
            format!(
                "expected '{}', got '{}'",
                EVIDENCE_QUERY_PLAN_SCHEMA_VERSION, plan.schema_version
            ),
        ));
    }
    if plan.mode != EvidenceQueryMode::ReadOnly {
        return Err(plan_rejection(
            "MUTATING_INTENT_REJECTED",
            "only read_only mode is permitted",
        ));
    }
    if plan.limit == 0 || plan.limit > HARD_MAX_EVIDENCE_LIMIT {
        return Err(plan_rejection(
            "UNBOUNDED_LIMIT",
            format!(
                "limit must be within 1..={HARD_MAX_EVIDENCE_LIMIT}, got {}",
                plan.limit
            ),
        ));
    }
    if plan.max_bytes == 0 || plan.max_bytes > HARD_MAX_EVIDENCE_MAX_BYTES {
        return Err(plan_rejection(
            "UNBOUNDED_BYTE_BUDGET",
            format!(
                "max_bytes must be within 1..={HARD_MAX_EVIDENCE_MAX_BYTES}, got {}",
                plan.max_bytes
            ),
        ));
    }
    plan.scope = validate_plan_scope(&plan.scope)?;

    if let Some(ref task_id) = plan.task_id {
        let valid = validate_identifier_token("task_id", task_id)?;
        plan.task_id = Some(valid);
    }
    if let Some(ref expected_repo_id) = plan.expected_repo_id {
        let valid = validate_identifier_token("expected_repo_id", expected_repo_id)?;
        plan.expected_repo_id = Some(valid);
    }

    if plan.touched_paths.len() > HARD_MAX_TOUCHED_PATHS {
        return Err(plan_rejection(
            "OVERBROAD_TOUCHED_PATHS",
            format!("touched_paths exceeds max {HARD_MAX_TOUCHED_PATHS}"),
        ));
    }
    let mut norm_paths = BTreeSet::new();
    for path in &plan.touched_paths {
        let trimmed = path.trim();
        validate_relative_scope_path("touched_paths", trimmed)?;
        norm_paths.insert(trimmed.to_string());
    }
    plan.touched_paths = norm_paths.into_iter().collect();

    if let Some(ref topic) = plan.topic {
        let trimmed = topic.trim();
        if trimmed.len() > MAX_TOPIC_BYTES {
            return Err(plan_rejection(
                "TOPIC_TOO_LONG",
                format!("topic exceeds {MAX_TOPIC_BYTES} UTF-8 bytes"),
            ));
        }
        check_no_query_escape_hatch("topic", trimmed)?;
        plan.topic = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }

    // Deduplicate and canonical-sort sets so logically identical plans produce identical digests.
    plan.entity_kinds.sort();
    plan.entity_kinds.dedup();

    let mut norm_claims = BTreeSet::new();
    for kind in &plan.claim_kinds {
        let lower = kind.trim().to_ascii_lowercase();
        if !ALLOWLISTED_CLAIM_KINDS.contains(&lower.as_str()) {
            return Err(plan_rejection(
                "UNKNOWN_CLAIM_KIND",
                format!("claim/record kind '{kind}' is not allowlisted"),
            ));
        }
        norm_claims.insert(lower);
    }
    plan.claim_kinds = norm_claims.into_iter().collect();

    if plan.symbol_codes.len() > HARD_MAX_SYMBOL_CODES {
        return Err(plan_rejection(
            "OVERBROAD_SYMBOL_CODES",
            format!("symbol_codes exceeds max {HARD_MAX_SYMBOL_CODES}"),
        ));
    }
    let mut norm_symbols = BTreeSet::new();
    for sym in &plan.symbol_codes {
        let trimmed = sym.trim();
        validate_identifier_token("symbol_codes", trimmed)?;
        norm_symbols.insert(trimmed.to_string());
    }
    plan.symbol_codes = norm_symbols.into_iter().collect();

    plan.statuses.sort();
    plan.statuses.dedup();
    plan.authority_classes.sort();
    plan.authority_classes.dedup();

    let mut norm_revoked = BTreeSet::new();
    for rev in &plan.revoked_grants {
        let trimmed = validate_identifier_token("revoked_grants", rev)?;
        norm_revoked.insert(trimmed);
    }
    plan.revoked_grants = norm_revoked.into_iter().collect();

    if let Some(ref interval) = plan.time_interval {
        let start_s = interval
            .start
            .as_deref()
            .map(parse_timestamp_seconds)
            .transpose()?;
        let end_s = interval
            .end
            .as_deref()
            .map(parse_timestamp_seconds)
            .transpose()?;
        if let (Some(s), Some(e)) = (start_s, end_s)
            && s > e
        {
            return Err(plan_rejection(
                "INVALID_TIME_INTERVAL",
                "time_interval.start must be <= time_interval.end",
            ));
        }
    }
    if let Some(ref as_of) = plan.as_of {
        let _ = parse_timestamp_seconds(as_of)?;
    }

    // Validate relationship traversal spec against #2277/#2239 semantic relation descriptors.
    match (plan.target, &mut plan.relationship) {
        (EvidenceTarget::Relationship, None) => {
            return Err(plan_rejection(
                "MISSING_RELATIONSHIP_SPEC",
                "target 'relationship' requires a bounded relationship traversal spec",
            ));
        }
        (EvidenceTarget::Relationship, Some(rel)) => {
            validate_relationship_spec(rel)?;
        }
        (_, Some(rel)) => {
            validate_relationship_spec(rel)?;
        }
        (_, None) => {}
    }

    // Validate bounded dependent stages (at most HARD_MAX_STAGES, acyclic, backwards-only refs).
    if plan.stages.len() > HARD_MAX_STAGES {
        return Err(plan_rejection(
            "TOO_MANY_STAGES",
            format!("dependent stages exceed max {HARD_MAX_STAGES}"),
        ));
    }
    let mut seen_stages = BTreeSet::from(["root".to_string()]);
    for stage in &plan.stages {
        let sid = validate_identifier_token("stages.stage_id", &stage.stage_id)?;
        let dep = validate_identifier_token("stages.depends_on_stage", &stage.depends_on_stage)?;
        if sid == "root" || sid == dep || seen_stages.contains(&sid) {
            return Err(plan_rejection(
                "INVALID_STAGE_REFERENCE",
                format!("duplicate or cyclic stage_id '{sid}'"),
            ));
        }
        if !seen_stages.contains(&dep) {
            return Err(plan_rejection(
                "INVALID_STAGE_REFERENCE",
                format!("stage '{sid}' references unknown or forward stage '{dep}'"),
            ));
        }
        if stage.limit == 0 || stage.limit > HARD_MAX_EVIDENCE_LIMIT {
            return Err(plan_rejection(
                "UNBOUNDED_LIMIT",
                format!(
                    "stage '{sid}' limit must be 1..={HARD_MAX_EVIDENCE_LIMIT}, got {}",
                    stage.limit
                ),
            ));
        }
        if let Some(ref rk) = stage.relation_kind
            && lookup_relation_descriptor(rk).is_none()
        {
            return Err(plan_rejection(
                "UNKNOWN_RELATION_KIND",
                format!("stage '{sid}' references unknown relation_kind '{rk}'"),
            ));
        }
        seen_stages.insert(sid);
    }

    // Compute canonical plan digest excluding ephemeral pagination cursor so
    // page 1 and page 2 of the same plan share an identical `plan_digest`.
    let mut digest_plan = plan.clone();
    digest_plan.cursor = None;
    let plan_digest = sha256_prefixed(&canonical_json_bytes(&digest_plan)?);

    Ok(AdmittedEvidenceQueryPlan {
        plan_digest,
        normalized_plan: plan,
    })
}

fn validate_relationship_spec(rel: &mut RelationshipTraversalSpec) -> Result<(), DecapodError> {
    let Some(desc) = lookup_relation_descriptor(&rel.relation_kind) else {
        return Err(plan_rejection(
            "UNKNOWN_RELATION_KIND",
            format!(
                "relation_kind '{}' is not in the versioned semantic relation catalog",
                rel.relation_kind
            ),
        ));
    };
    if let Some(from) = rel.from_entity_kind
        && from != desc.from_entity
    {
        return Err(plan_rejection(
            "ENDPOINT_TYPE_MISMATCH",
            format!(
                "relation '{}' requires from_entity '{}', got '{}'",
                desc.id,
                desc.from_entity.as_str(),
                from.as_str()
            ),
        ));
    }
    if let Some(to) = rel.to_entity_kind
        && to != desc.to_entity
    {
        return Err(plan_rejection(
            "ENDPOINT_TYPE_MISMATCH",
            format!(
                "relation '{}' requires to_entity '{}', got '{}'",
                desc.id,
                desc.to_entity.as_str(),
                to.as_str()
            ),
        ));
    }
    if rel.direction != TraversalDirection::None
        && !desc.admissible_directions.contains(&rel.direction)
    {
        return Err(plan_rejection(
            "DISALLOWED_TRAVERSAL_DIRECTION",
            format!(
                "direction '{:?}' is not admissible for relation '{}'",
                rel.direction, desc.id
            ),
        ));
    }
    if rel.seed_ids.is_empty() || rel.seed_ids.len() > HARD_MAX_SEED_IDS {
        return Err(plan_rejection(
            "UNBOUNDED_SEEDS",
            format!(
                "relationship.seed_ids must contain 1..={HARD_MAX_SEED_IDS} IDs, got {}",
                rel.seed_ids.len()
            ),
        ));
    }
    let mut norm_seeds = BTreeSet::new();
    for seed in &rel.seed_ids {
        norm_seeds.insert(validate_identifier_token("relationship.seed_ids", seed)?);
    }
    rel.seed_ids = norm_seeds.into_iter().collect();

    if rel.max_depth > HARD_MAX_TRAVERSAL_DEPTH {
        return Err(plan_rejection(
            "UNBOUNDED_DEPTH",
            format!(
                "relationship.max_depth must be <= {HARD_MAX_TRAVERSAL_DEPTH}, got {}",
                rel.max_depth
            ),
        ));
    }
    if rel.max_nodes == 0 || rel.max_nodes > HARD_MAX_NODES {
        return Err(plan_rejection(
            "UNBOUNDED_NODES",
            format!(
                "relationship.max_nodes must be 1..={HARD_MAX_NODES}, got {}",
                rel.max_nodes
            ),
        ));
    }
    if rel.max_edges > HARD_MAX_EDGES {
        return Err(plan_rejection(
            "UNBOUNDED_EDGES",
            format!(
                "relationship.max_edges must be <= {HARD_MAX_EDGES}, got {}",
                rel.max_edges
            ),
        ));
    }
    let mut norm_edges = BTreeSet::new();
    for edge in &rel.edge_types {
        let lower = edge.trim().to_ascii_lowercase();
        if !ALLOWLISTED_NODE_EDGE_TYPES.contains(&lower.as_str()) {
            return Err(plan_rejection(
                "UNKNOWN_EDGE_TYPE",
                format!("edge_type '{edge}' is not allowlisted"),
            ));
        }
        norm_edges.insert(lower);
    }
    rel.edge_types = norm_edges.into_iter().collect();
    Ok(())
}

// ---------------------------------------------------------------------------
// Deterministic Read-Only Execution & Replay Engine
// ---------------------------------------------------------------------------

/// Validate and execute a raw JSON evidence-query plan deterministically.
pub fn evaluate_evidence_query_value(
    store: &Store,
    repo_root: &Path,
    raw_plan: &Value,
) -> Result<EvidenceQueryResult, DecapodError> {
    let admitted = admit_evidence_query_plan_value(raw_plan)?;
    execute_admitted_plan(store, repo_root, &admitted)
}

/// Validate and execute a typed `EvidenceQueryPlan` deterministically.
pub fn evaluate_evidence_query(
    store: &Store,
    repo_root: &Path,
    plan: EvidenceQueryPlan,
) -> Result<EvidenceQueryResult, DecapodError> {
    let admitted = admit_evidence_query_plan(plan)?;
    execute_admitted_plan(store, repo_root, &admitted)
}

fn build_policy_revision(repo_root: &Path) -> String {
    let cfg = config_input_hash(repo_root).unwrap_or_else(|_| "no_config".to_string());
    let chain_hash = org_overlay::resolve_authority_chain(repo_root)
        .ok()
        .and_then(|res| serde_json::to_vec(&res.chain).ok())
        .map(|b| sha256_prefixed(&b))
        .unwrap_or_else(|| "no_chain".to_string());
    sha256_prefixed(format!("{cfg}|{chain_hash}").as_bytes())
}

fn compute_store_watermark_readonly(conn_opt: Option<&Connection>) -> (Option<u64>, String) {
    let Some(conn) = conn_opt else {
        return (None, "uninitialized".to_string());
    };
    let domain_max_event_seq = if table_exists_on_conn(conn, "events") {
        conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM events WHERE stream IN ('knowledge', 'federation', 'workunit', 'verification', 'lcm')",
            [],
            |r| r.get::<_, u64>(0),
        )
        .ok()
    } else {
        None
    };
    let mut parts = Vec::new();
    let queries: &[(&str, &str)] = &[
        (
            "events",
            "SELECT COUNT(*), COALESCE(MAX(seq), 0) FROM events WHERE stream IN ('knowledge', 'federation', 'workunit', 'verification', 'lcm')",
        ),
        (
            "knowledge",
            "SELECT COUNT(*), COALESCE(MAX(COALESCE(updated_at, created_at)), '') FROM knowledge",
        ),
        (
            "nodes",
            "SELECT COUNT(*), COALESCE(MAX(updated_at), '') FROM nodes",
        ),
        (
            "node_edges",
            "SELECT COUNT(*), COALESCE(MAX(created_at), '') FROM node_edges",
        ),
        (
            "claims",
            "SELECT COUNT(*), COALESCE(MAX(created_at), '') FROM claims",
        ),
        (
            "proof_events",
            "SELECT COUNT(*), COALESCE(MAX(ts), '') FROM proof_events",
        ),
        (
            "decisions",
            "SELECT COUNT(*), COALESCE(MAX(created_at), '') FROM decisions",
        ),
        (
            "obligations",
            "SELECT COUNT(*), COALESCE(MAX(updated_at), '') FROM obligations",
        ),
        (
            "tasks",
            "SELECT COUNT(*), COALESCE(MAX(revision), 0) FROM tasks",
        ),
    ];
    for (table, sql) in queries {
        if !table_exists_on_conn(conn, table) {
            parts.push(format!("{table}:absent"));
            continue;
        }
        let summary = conn
            .query_row(sql, [], |r| {
                let count = r.get::<_, i64>(0)?;
                let mark = r
                    .get::<_, String>(1)
                    .or_else(|_| r.get::<_, i64>(1).map(|n| n.to_string()))
                    .unwrap_or_default();
                Ok(format!("{table}:{count}:{mark}"))
            })
            .unwrap_or_else(|_| format!("{table}:err"));
        parts.push(summary);
    }
    (
        domain_max_event_seq,
        sha256_prefixed(parts.join("|").as_bytes()),
    )
}

fn build_snapshot_revision(
    snapshot: &ObservationSnapshot,
    policy_revision: String,
    domain_max_event_seq: Option<u64>,
    store_watermark: String,
    as_of: String,
) -> SnapshotRevision {
    let snapshot_id = sha256_prefixed(
        format!(
            "{}|{}|{:?}|{:?}|{:?}|{}",
            EVIDENCE_QUERY_RESULT_SCHEMA_VERSION,
            snapshot.repository.repo_id,
            snapshot.worktree.head_commit,
            snapshot.governance_doc_sha256,
            domain_max_event_seq,
            store_watermark,
        )
        .as_bytes(),
    );
    let material = format!(
        "{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}",
        snapshot_id,
        snapshot.repository.repo_id,
        snapshot.worktree.head_commit,
        snapshot.governance_doc_sha256,
        snapshot.sqlite_revision.data_version,
        domain_max_event_seq,
        policy_revision,
        EVIDENCE_TAXONOMY_REVISION,
        store_watermark,
        as_of,
    );
    let snapshot_revision_digest = sha256_prefixed(material.as_bytes());
    SnapshotRevision {
        snapshot_id,
        repo_id: snapshot.repository.repo_id.clone(),
        git_head_sha: snapshot.worktree.head_commit.clone(),
        governance_doc_sha256: snapshot.governance_doc_sha256.clone(),
        sqlite_data_version: snapshot.sqlite_revision.data_version,
        max_event_seq: domain_max_event_seq,
        policy_revision,
        taxonomy_revision: EVIDENCE_TAXONOMY_REVISION.to_string(),
        store_watermark,
        as_of,
        consistent: snapshot.consistency.consistent,
        snapshot_revision_digest,
    }
}

fn finalize_result(mut result: EvidenceQueryResult) -> Result<EvidenceQueryResult, DecapodError> {
    result.result_digest.clear();
    let digest = sha256_prefixed(&canonical_json_bytes(&result)?);
    result.result_digest = digest;
    Ok(result)
}

fn authorized_scopes_for_plan(plan: &EvidenceQueryPlan) -> BTreeSet<String> {
    let mut scopes = BTreeSet::new();
    match plan.scope.as_str() {
        "root" | "repo" => {
            scopes.insert("root".to_string());
            scopes.insert("repo".to_string());
        }
        other => {
            scopes.insert(other.to_string());
            if let Some(rel) = other.strip_prefix("path:") {
                let mut cur = Path::new(rel);
                loop {
                    scopes.insert(format!("path:{}", cur.to_string_lossy()));
                    let Some(parent) = cur.parent().filter(|p| !p.as_os_str().is_empty()) else {
                        break;
                    };
                    cur = parent;
                }
            }
        }
    }
    if let Some(ref task) = plan.task_id {
        scopes.insert(format!("task:{task}"));
    }
    for rel in &plan.touched_paths {
        let mut cur = Path::new(rel);
        loop {
            scopes.insert(format!("path:{}", cur.to_string_lossy()));
            let Some(parent) = cur.parent().filter(|p| !p.as_os_str().is_empty()) else {
                break;
            };
            cur = parent;
        }
    }
    scopes
}

fn is_scope_authorized(record_scope: &str, authorized: &BTreeSet<String>) -> bool {
    let trimmed = record_scope.trim();
    if trimmed == "user" || trimmed == "private" {
        return false;
    }
    authorized.contains(trimmed)
}

fn is_revoked(
    revoked_set: &BTreeSet<String>,
    record_id: &str,
    scope: &str,
    actor: Option<&str>,
    status: &str,
) -> bool {
    if status.eq_ignore_ascii_case("revoked") {
        return true;
    }
    if revoked_set.contains(record_id)
        || revoked_set.contains(scope)
        || revoked_set.contains(&format!("id:{record_id}"))
        || revoked_set.contains(&format!("scope:{scope}"))
    {
        return true;
    }
    if let Some(act) = actor
        && (revoked_set.contains(act) || revoked_set.contains(&format!("actor:{act}")))
    {
        return true;
    }
    false
}

fn timestamp_in_interval(
    record_ts: Option<&str>,
    interval: Option<&TimeIntervalFilter>,
) -> Result<bool, DecapodError> {
    let Some(bounds) = interval else {
        return Ok(true);
    };
    let Some(ts_raw) = record_ts else {
        return Ok(false);
    };
    let Ok(ts) = parse_timestamp_seconds(ts_raw) else {
        return Ok(false);
    };
    if let Some(ref start) = bounds.start {
        let start_s = parse_timestamp_seconds(start)?;
        if ts < start_s {
            return Ok(false);
        }
    }
    if let Some(ref end) = bounds.end {
        let end_s = parse_timestamp_seconds(end)?;
        if ts > end_s {
            return Ok(false);
        }
    }
    Ok(true)
}

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    input
        .chars()
        .scan(0usize, |bytes, ch| {
            *bytes += ch.len_utf8();
            (*bytes <= max_bytes).then_some(ch)
        })
        .collect()
}

fn observe_file_source(repo_root: &Path, relative: &str) -> String {
    let Ok((norm, full)) = validate_repo_bounded_path(repo_root, relative) else {
        return "unavailable".to_string();
    };
    if is_secret_sensitive_path(&norm) {
        return "redacted_restricted_path".to_string();
    }
    let Ok(meta) = std::fs::metadata(&full) else {
        return "unavailable".to_string();
    };
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return "unavailable".to_string();
    }
    std::fs::read(&full)
        .map(|bytes| sha256_prefixed(&bytes))
        .unwrap_or_else(|_| "unavailable".to_string())
}

fn table_exists_on_conn(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        params![table],
        |row| row.get::<_, i64>(0),
    )
    .map(|count| count == 1)
    .unwrap_or(false)
}

fn read_write_attestations_readonly(
    conn: &Connection,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut attestations: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    if !table_exists_on_conn(conn, "events") {
        return attestations;
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
         FROM events
         WHERE stream = 'knowledge'
         ORDER BY seq ASC, event_id ASC
         LIMIT 2048",
    ) else {
        return attestations;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, String>(6)?,
        ))
    }) else {
        return attestations;
    };
    for row in rows.flatten() {
        let (event_id, ts, ev_type, actor, subject_kind, subject_id, raw) = row;
        let Ok(val) = events::reconstruct_stored_payload(
            events::KNOWLEDGE,
            &event_id,
            &ts,
            &ev_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw,
        ) else {
            continue;
        };
        let effective_type = if ev_type.is_empty() {
            val.get("event_type").and_then(Value::as_str).unwrap_or("")
        } else {
            ev_type.as_str()
        };
        if effective_type == "knowledge.write_attestation"
            && let (Some(entry_id), Some(prov), Some(sha)) = (
                val.get("entry_id").and_then(Value::as_str),
                val.get("provenance").and_then(Value::as_str),
                val.get("observed_source_sha256").and_then(Value::as_str),
            )
            && sha != "unavailable"
        {
            attestations
                .entry(entry_id.to_string())
                .or_default()
                .insert(prov.to_string(), sha.to_string());
        }
    }
    attestations
}

fn check_pinned_snapshot(
    pinned: &PinnedSnapshotAnchor,
    current: &SnapshotRevision,
) -> Vec<UnresolvedReference> {
    let mut mismatches = Vec::new();
    let mut check_opt = |field: &str, expected: Option<&str>, actual: Option<&str>| {
        if let Some(exp) = expected
            && actual != Some(exp)
        {
            mismatches.push(UnresolvedReference {
                code: "revision_mismatch".to_string(),
                reference: field.to_string(),
                detail: format!("pinned {field}='{exp}' does not match current '{actual:?}'"),
            });
        }
    };
    check_opt(
        "snapshot_id",
        pinned.snapshot_id.as_deref(),
        Some(current.snapshot_id.as_str()),
    );
    check_opt(
        "snapshot_revision_digest",
        pinned.snapshot_revision_digest.as_deref(),
        Some(current.snapshot_revision_digest.as_str()),
    );
    check_opt(
        "repo_id",
        pinned.repo_id.as_deref(),
        Some(current.repo_id.as_str()),
    );
    check_opt(
        "git_head_sha",
        pinned.git_head_sha.as_deref(),
        current.git_head_sha.as_deref(),
    );
    check_opt(
        "governance_doc_sha256",
        pinned.governance_doc_sha256.as_deref(),
        current.governance_doc_sha256.as_deref(),
    );
    check_opt(
        "policy_revision",
        pinned.policy_revision.as_deref(),
        Some(current.policy_revision.as_str()),
    );
    check_opt(
        "taxonomy_revision",
        pinned.taxonomy_revision.as_deref(),
        Some(current.taxonomy_revision.as_str()),
    );
    if let Some(exp_dv) = pinned.sqlite_data_version
        && current.sqlite_data_version != Some(exp_dv)
    {
        mismatches.push(UnresolvedReference {
            code: "revision_mismatch".to_string(),
            reference: "sqlite_data_version".to_string(),
            detail: format!(
                "pinned sqlite_data_version={exp_dv} does not match current {:?}",
                current.sqlite_data_version
            ),
        });
    }
    if let Some(exp_seq) = pinned.max_event_seq
        && current.max_event_seq != Some(exp_seq)
    {
        mismatches.push(UnresolvedReference {
            code: "revision_mismatch".to_string(),
            reference: "max_event_seq".to_string(),
            detail: format!(
                "pinned max_event_seq={exp_seq} does not match current {:?}",
                current.max_event_seq
            ),
        });
    }
    mismatches
}

fn empty_coverage() -> EvidenceCoverage {
    EvidenceCoverage {
        total_candidates: 0,
        authorized_candidates: 0,
        returned_count: 0,
        scanned_nodes: 0,
        scanned_edges: 0,
        content_bytes: 0,
        max_depth_reached: 0,
        cycles_detected: 0,
        complete: false,
        truncated: false,
        truncation_reasons: Vec::new(),
    }
}

struct ExecutionAccumulator {
    records: Vec<(EvidenceRecord, usize)>, // (record, relevance_score)
    dispositions: EvidenceDispositions,
    total_candidates: usize,
    scanned_nodes: usize,
    scanned_edges: usize,
    max_depth_reached: usize,
    cycles_detected: usize,
    truncated: bool,
    truncation_reasons: BTreeSet<String>,
    stale_source_seen: bool,
}

impl ExecutionAccumulator {
    fn new() -> Self {
        Self {
            records: Vec::new(),
            dispositions: EvidenceDispositions::default(),
            total_candidates: 0,
            scanned_nodes: 0,
            scanned_edges: 0,
            max_depth_reached: 0,
            cycles_detected: 0,
            truncated: false,
            truncation_reasons: BTreeSet::new(),
            stale_source_seen: false,
        }
    }

    fn exclude(&mut self, reason: &str) {
        *self
            .dispositions
            .excluded
            .entry(reason.to_string())
            .or_default() += 1;
    }

    fn deny(&mut self, code: &str, entity_kind: Option<SemanticEntityKind>, reason: &str) {
        self.dispositions.denied.push(RedactedDisposition {
            code: code.to_string(),
            entity_kind,
            reason: reason.to_string(),
        });
    }

    fn unresolved(&mut self, code: &str, reference: &str, detail: impl Into<String>) {
        self.dispositions.unresolved.push(UnresolvedReference {
            code: code.to_string(),
            reference: reference.to_string(),
            detail: detail.into(),
        });
    }
}

/// Execute an admitted plan strictly read-only against the current repository snapshot.
pub fn execute_admitted_plan(
    store: &Store,
    repo_root: &Path,
    admitted: &AdmittedEvidenceQueryPlan,
) -> Result<EvidenceQueryResult, DecapodError> {
    let plan = &admitted.normalized_plan;
    let as_of = plan.as_of.clone().unwrap_or_else(time::now_epoch_z);
    let reference_ts = parse_timestamp_seconds(&as_of)?;
    let policy_revision = build_policy_revision(repo_root);

    let (snapshot, exec_outcome) = capture_observation_with(repo_root, |root, _obs_data_root| {
        // Use the caller-provided Store's data root when reading SQLite so hermetic tests
        // with explicit Store paths and normal repo worktrees both work deterministically.
        let data_root = &store.root;
        let conn_opt = if store.kind == StoreKind::Repo
            && !crate::core::cloud_workspace::is_cloud_project(root)
        {
            open_sqlite_readonly(data_root).unwrap_or_default()
        } else {
            None
        };
        Ok(conn_opt)
    })?;

    let (domain_max_event_seq, store_watermark) =
        compute_store_watermark_readonly(exec_outcome.as_deref());
    let snapshot_revision = build_snapshot_revision(
        &snapshot,
        policy_revision,
        domain_max_event_seq,
        store_watermark,
        as_of,
    );

    // 1. Store boundary check: private/user store is never admissible.
    if store.kind != StoreKind::Repo {
        let mut dispositions = EvidenceDispositions::default();
        dispositions.denied.push(RedactedDisposition {
            code: "private_store_excluded".to_string(),
            entity_kind: None,
            reason: "private user store is excluded from repository evidence queries".to_string(),
        });
        return finalize_result(EvidenceQueryResult {
            schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
            plan_schema_version: plan.schema_version.clone(),
            read_only: true,
            authoritative: false,
            status: EvidenceQueryStatus::Denied,
            plan_digest: admitted.plan_digest.clone(),
            normalized_plan: plan.clone(),
            snapshot_revision,
            results: Vec::new(),
            coverage: empty_coverage(),
            next_cursor: None,
            dispositions,
            result_digest: String::new(),
        });
    }

    // 2. Cloud boundary check: never quietly fall back to retained Local storage.
    if crate::core::cloud_workspace::is_cloud_project(repo_root) {
        let mut dispositions = EvidenceDispositions::default();
        dispositions.unresolved.push(UnresolvedReference {
            code: "cloud_backend_unsupported".to_string(),
            reference: "backend:cloud".to_string(),
            detail: "typed local evidence-query execution never falls back from Cloud to retained Local storage".to_string(),
        });
        return finalize_result(EvidenceQueryResult {
            schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
            plan_schema_version: plan.schema_version.clone(),
            read_only: true,
            authoritative: false,
            status: EvidenceQueryStatus::Unsupported,
            plan_digest: admitted.plan_digest.clone(),
            normalized_plan: plan.clone(),
            snapshot_revision,
            results: Vec::new(),
            coverage: empty_coverage(),
            next_cursor: None,
            dispositions,
            result_digest: String::new(),
        });
    }

    // 3. Repository identity boundary check: cross-repo queries fail closed.
    if let Some(ref expected) = plan.expected_repo_id
        && expected != &snapshot_revision.repo_id
    {
        let mut dispositions = EvidenceDispositions::default();
        dispositions.denied.push(RedactedDisposition {
            code: "cross_repo_denied".to_string(),
            entity_kind: None,
            reason: "expected_repo_id does not match observed repository scope".to_string(),
        });
        return finalize_result(EvidenceQueryResult {
            schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
            plan_schema_version: plan.schema_version.clone(),
            read_only: true,
            authoritative: false,
            status: EvidenceQueryStatus::Denied,
            plan_digest: admitted.plan_digest.clone(),
            normalized_plan: plan.clone(),
            snapshot_revision,
            results: Vec::new(),
            coverage: empty_coverage(),
            next_cursor: None,
            dispositions,
            result_digest: String::new(),
        });
    }

    // 4. Pinned snapshot/revision replay check: changed source/policy/DB invalidates replay.
    if let Some(ref pinned) = plan.pinned_snapshot {
        let mismatches = check_pinned_snapshot(pinned, &snapshot_revision);
        if !mismatches.is_empty() {
            let dispositions = EvidenceDispositions {
                unresolved: mismatches,
                ..Default::default()
            };
            return finalize_result(EvidenceQueryResult {
                schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
                plan_schema_version: plan.schema_version.clone(),
                read_only: true,
                authoritative: false,
                status: EvidenceQueryStatus::ProjectionStale,
                plan_digest: admitted.plan_digest.clone(),
                normalized_plan: plan.clone(),
                snapshot_revision,
                results: Vec::new(),
                coverage: empty_coverage(),
                next_cursor: None,
                dispositions,
                result_digest: String::new(),
            });
        }
    }

    // 5. Cursor validation: cursor must match exact plan_digest & snapshot_revision_digest.
    let mut start_offset = 0usize;
    if let Some(ref cursor) = plan.cursor {
        if cursor.plan_digest != admitted.plan_digest
            || cursor.snapshot_revision_digest != snapshot_revision.snapshot_revision_digest
        {
            let mut dispositions = EvidenceDispositions::default();
            dispositions.unresolved.push(UnresolvedReference {
                code: "cursor_mismatch".to_string(),
                reference: "cursor".to_string(),
                detail: "cursor plan_digest or snapshot_revision_digest does not match current admitted plan/snapshot".to_string(),
            });
            return finalize_result(EvidenceQueryResult {
                schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
                plan_schema_version: plan.schema_version.clone(),
                read_only: true,
                authoritative: false,
                status: EvidenceQueryStatus::ProjectionStale,
                plan_digest: admitted.plan_digest.clone(),
                normalized_plan: plan.clone(),
                snapshot_revision,
                results: Vec::new(),
                coverage: empty_coverage(),
                next_cursor: None,
                dispositions,
                result_digest: String::new(),
            });
        }
        start_offset = cursor.offset;
    }

    // 6. Controlled vocabulary symbol validation (never silently merges or invents synonyms).
    let mut acc = ExecutionAccumulator::new();
    let mut canonical_symbols = Vec::new();
    let mut symbol_ambiguous = false;
    let mut symbol_unknown = false;
    for raw_code in &plan.symbol_codes {
        match resolve_controlled_symbol(raw_code) {
            SymbolResolution::Canonical(canon) => canonical_symbols.push(canon),
            SymbolResolution::Ambiguous(candidates) => {
                symbol_ambiguous = true;
                acc.unresolved(
                    "ambiguous_symbol_code",
                    raw_code,
                    format!(
                        "symbol '{}' is ambiguous across canonical codes [{}]; disambiguate explicitly",
                        raw_code,
                        candidates.join(", ")
                    ),
                );
            }
            SymbolResolution::Unknown => {
                symbol_unknown = true;
                acc.unresolved(
                    "unknown_symbol_code",
                    raw_code,
                    format!(
                        "symbol '{}' is not registered in {}",
                        raw_code, EVIDENCE_TAXONOMY_REVISION
                    ),
                );
            }
        }
    }
    if symbol_ambiguous {
        return finalize_result(EvidenceQueryResult {
            schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
            plan_schema_version: plan.schema_version.clone(),
            read_only: true,
            authoritative: false,
            status: EvidenceQueryStatus::Ambiguous,
            plan_digest: admitted.plan_digest.clone(),
            normalized_plan: plan.clone(),
            snapshot_revision,
            results: Vec::new(),
            coverage: empty_coverage(),
            next_cursor: None,
            dispositions: acc.dispositions,
            result_digest: String::new(),
        });
    }
    if symbol_unknown && canonical_symbols.is_empty() {
        return finalize_result(EvidenceQueryResult {
            schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
            plan_schema_version: plan.schema_version.clone(),
            read_only: true,
            authoritative: false,
            status: EvidenceQueryStatus::NoMatch,
            plan_digest: admitted.plan_digest.clone(),
            normalized_plan: plan.clone(),
            snapshot_revision,
            results: Vec::new(),
            coverage: empty_coverage(),
            next_cursor: None,
            dispositions: acc.dispositions,
            result_digest: String::new(),
        });
    }

    let authorized_scopes = authorized_scopes_for_plan(plan);
    let revoked_set: BTreeSet<String> = plan.revoked_grants.iter().cloned().collect();
    let query_terms = extract_query_terms(plan.topic.as_deref(), &canonical_symbols);
    let explicit_empty_topic = plan
        .topic
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty() && extract_query_terms(Some(t), &[]).is_empty());

    let conn_opt = exec_outcome;
    match plan.target {
        EvidenceTarget::Knowledge => {
            if let Some(ref conn) = conn_opt {
                evaluate_knowledge_target(
                    conn,
                    repo_root,
                    plan,
                    &authorized_scopes,
                    &revoked_set,
                    &query_terms,
                    explicit_empty_topic,
                    reference_ts,
                    &mut acc,
                )?;
            } else {
                acc.unresolved(
                    "store_uninitialized",
                    "decapod.db",
                    "local canonical datastore is not initialized; zero records fabricated",
                );
            }
        }
        EvidenceTarget::Source => {
            evaluate_source_target(
                repo_root,
                &snapshot,
                plan,
                &authorized_scopes,
                &revoked_set,
                &query_terms,
                explicit_empty_topic,
                &mut acc,
            )?;
        }
        EvidenceTarget::Relationship => {
            if let Some(ref conn) = conn_opt {
                evaluate_relationship_target(
                    conn,
                    repo_root,
                    plan,
                    &authorized_scopes,
                    &revoked_set,
                    &query_terms,
                    reference_ts,
                    &mut acc,
                )?;
            } else {
                acc.unresolved(
                    "store_uninitialized",
                    "decapod.db",
                    "local canonical datastore is not initialized for relationship traversal",
                );
            }
        }
    }

    // Execute optional bounded dependent stages (at most HARD_MAX_STAGES).
    if !plan.stages.is_empty() && !acc.records.is_empty() {
        let seed_snapshot: Vec<EvidenceRecord> =
            acc.records.iter().map(|(r, _)| r.clone()).collect();
        for stage in &plan.stages {
            execute_dependent_stage(
                conn_opt.as_deref(),
                repo_root,
                &snapshot,
                plan,
                stage,
                &seed_snapshot,
                &authorized_scopes,
                &revoked_set,
                reference_ts,
                &mut acc,
            )?;
        }
    }

    // Deduplicate by (entity_kind, id) keeping highest relevance score deterministically.
    let mut deduped = BTreeMap::<(SemanticEntityKind, String), (EvidenceRecord, usize)>::new();
    for (rec, score) in std::mem::take(&mut acc.records) {
        let key = (rec.entity_kind, rec.id.clone());
        match deduped.get_mut(&key) {
            Some((existing_rec, existing_score)) => {
                if score > *existing_score {
                    *existing_rec = rec;
                    *existing_score = score;
                }
            }
            None => {
                deduped.insert(key, (rec, score));
            }
        }
    }
    let mut authorized: Vec<(EvidenceRecord, usize)> = deduped.into_values().collect();
    sort_authorized_records(&mut authorized, plan.order_by);

    let authorized_candidates = authorized.len();
    let mut returned = Vec::new();
    let mut content_bytes = 0usize;
    let mut truncated = acc.truncated;
    let mut truncation_reasons = std::mem::take(&mut acc.truncation_reasons);

    if start_offset < authorized.len() {
        for (rec, _score) in authorized.iter().skip(start_offset) {
            if returned.len() >= plan.limit {
                truncated = true;
                truncation_reasons.insert("page_limit_reached".to_string());
                break;
            }
            let rec_bytes = rec.title.len() + rec.excerpt.len();
            if content_bytes + rec_bytes > plan.max_bytes {
                truncated = true;
                truncation_reasons.insert("byte_budget_reached".to_string());
                acc.exclude("output_budget_exceeded");
                break;
            }
            content_bytes += rec_bytes;
            returned.push(rec.clone());
        }
    }

    let next_offset = start_offset + returned.len();
    let has_more = next_offset < authorized_candidates;
    if has_more {
        truncated = true;
    }
    let next_cursor = if has_more {
        Some(EvidenceQueryCursor {
            plan_digest: admitted.plan_digest.clone(),
            snapshot_revision_digest: snapshot_revision.snapshot_revision_digest.clone(),
            offset: next_offset,
            last_record_id: returned.last().map(|r| r.id.clone()),
            has_more: true,
        })
    } else {
        None
    };

    let has_ambiguous = acc
        .dispositions
        .unresolved
        .iter()
        .any(|u| u.code == "ambiguous_identity" || u.code == "ambiguous_symbol_code");
    let has_denied = !acc.dispositions.denied.is_empty();
    let store_missing = acc
        .dispositions
        .unresolved
        .iter()
        .any(|u| u.code == "store_uninitialized");

    let status = if !returned.is_empty() {
        if acc.stale_source_seen {
            EvidenceQueryStatus::StaleSource
        } else {
            EvidenceQueryStatus::Ok
        }
    } else if has_ambiguous {
        EvidenceQueryStatus::Ambiguous
    } else if has_denied && authorized_candidates == 0 {
        EvidenceQueryStatus::Denied
    } else if store_missing {
        EvidenceQueryStatus::Unavailable
    } else if truncated && truncation_reasons.contains("byte_budget_reached") {
        EvidenceQueryStatus::OverBudget
    } else {
        EvidenceQueryStatus::NoMatch
    };

    let complete = !truncated
        && !has_denied
        && acc.dispositions.unresolved.is_empty()
        && snapshot_revision.consistent;

    let coverage = EvidenceCoverage {
        total_candidates: acc.total_candidates,
        authorized_candidates,
        returned_count: returned.len(),
        scanned_nodes: acc.scanned_nodes,
        scanned_edges: acc.scanned_edges,
        content_bytes,
        max_depth_reached: acc.max_depth_reached,
        cycles_detected: acc.cycles_detected,
        complete,
        truncated,
        truncation_reasons: truncation_reasons.into_iter().collect(),
    };

    finalize_result(EvidenceQueryResult {
        schema_version: EVIDENCE_QUERY_RESULT_SCHEMA_VERSION.to_string(),
        plan_schema_version: plan.schema_version.clone(),
        read_only: true,
        authoritative: false,
        status,
        plan_digest: admitted.plan_digest.clone(),
        normalized_plan: plan.clone(),
        snapshot_revision,
        results: returned,
        coverage,
        next_cursor,
        dispositions: acc.dispositions,
        result_digest: String::new(),
    })
}

fn extract_query_terms(
    topic: Option<&str>,
    canonical_symbols: &[&'static str],
) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    if let Some(raw) = topic {
        for word in raw.split(|c: char| !c.is_alphanumeric()) {
            let lower = word.to_ascii_lowercase();
            if lower.len() >= 3 {
                terms.insert(lower);
            }
        }
    }
    for sym in canonical_symbols {
        for kw in symbol_match_keywords(sym) {
            terms.insert((*kw).to_string());
        }
    }
    terms
}

fn lexical_overlap_score(terms: &BTreeSet<String>, title: &str, body: &str) -> usize {
    if terms.is_empty() {
        return 1;
    }
    let title_words: BTreeSet<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() >= 3)
        .collect();
    let body_words: BTreeSet<String> = body
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() >= 3)
        .collect();
    let title_hits = terms.intersection(&title_words).count();
    let body_hits = terms.intersection(&body_words).count();
    title_hits * 3 + body_hits
}

fn sort_authorized_records(records: &mut [(EvidenceRecord, usize)], order: EvidenceOrder) {
    records.sort_by(|(a, score_a), (b, score_b)| match order {
        EvidenceOrder::CanonicalIdAsc => {
            a.id.cmp(&b.id)
                .then_with(|| a.entity_kind.cmp(&b.entity_kind))
        }
        EvidenceOrder::RelevanceDescIdAsc => score_b
            .cmp(score_a)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.entity_kind.cmp(&b.entity_kind)),
        EvidenceOrder::UpdatedAtDescIdAsc => {
            let ta = a
                .timestamp
                .as_deref()
                .and_then(|s| parse_timestamp_seconds(s).ok())
                .unwrap_or(i64::MIN);
            let tb = b
                .timestamp
                .as_deref()
                .and_then(|s| parse_timestamp_seconds(s).ok())
                .unwrap_or(i64::MIN);
            tb.cmp(&ta)
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.entity_kind.cmp(&b.entity_kind))
        }
        EvidenceOrder::EventSeqAsc => a
            .event_seq
            .unwrap_or(u64::MAX)
            .cmp(&b.event_seq.unwrap_or(u64::MAX))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.entity_kind.cmp(&b.entity_kind)),
    });
}

fn passes_kind_status_authority(
    plan: &EvidenceQueryPlan,
    entity_kind: SemanticEntityKind,
    record_kind: &str,
    status: &str,
    authority: AuthorityClass,
) -> Result<(), &'static str> {
    if !plan.entity_kinds.is_empty() && !plan.entity_kinds.contains(&entity_kind) {
        return Err("entity_kind_filtered");
    }
    if !plan.claim_kinds.is_empty()
        && !plan
            .claim_kinds
            .iter()
            .any(|k| k.eq_ignore_ascii_case(record_kind))
    {
        return Err("claim_kind_filtered");
    }
    if !plan.authority_classes.is_empty() && !plan.authority_classes.contains(&authority) {
        return Err("authority_class_filtered");
    }
    if !plan.statuses.is_empty() {
        let Some(parsed) = EvidenceStatus::from_record_status(status) else {
            return Err("status_filtered");
        };
        if !plan.statuses.contains(&parsed) {
            return Err("status_filtered");
        }
    } else if matches!(
        status.to_ascii_lowercase().as_str(),
        "superseded" | "deprecated" | "revoked"
    ) {
        // Default status filter excludes superseded/deprecated/revoked unless explicitly requested.
        return Err("inactive_status_excluded");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn evaluate_knowledge_target(
    conn: &Connection,
    repo_root: &Path,
    plan: &EvidenceQueryPlan,
    authorized_scopes: &BTreeSet<String>,
    revoked_set: &BTreeSet<String>,
    query_terms: &BTreeSet<String>,
    explicit_empty_topic: bool,
    reference_ts: i64,
    acc: &mut ExecutionAccumulator,
) -> Result<(), DecapodError> {
    let write_attestations = read_write_attestations_readonly(conn);

    // A. Repository `knowledge` table
    if table_exists_on_conn(conn, "knowledge") {
        let mut stmt = conn.prepare(
            "SELECT id, title, content, provenance, claim_id, created_at, updated_at,
                    status, expires_ts, supersedes_id, scope
             FROM knowledge
             ORDER BY id ASC
             LIMIT ?1",
        )?;
        let scan_limit = (MAX_SCAN_CANDIDATES + 1) as i64;
        let rows = stmt.query_map(params![scan_limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, String>(10)?,
            ))
        })?;
        let mut fetched = Vec::new();
        for r in rows {
            fetched.push(r?);
        }
        if fetched.len() > MAX_SCAN_CANDIDATES {
            acc.truncated = true;
            acc.truncation_reasons
                .insert("candidate_scan_cap_reached".to_string());
            fetched.truncate(MAX_SCAN_CANDIDATES);
        }

        for (
            id,
            title,
            content,
            provenance,
            _claim_id,
            created_at,
            updated_at,
            status,
            expires_ts,
            supersedes_id,
            scope,
        ) in fetched
        {
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            if !is_scope_authorized(&scope, authorized_scopes) {
                acc.deny(
                    "scope_denied",
                    Some(SemanticEntityKind::KnowledgeEntry),
                    "knowledge record outside authorized query scope",
                );
                continue;
            }
            if is_revoked(revoked_set, &id, &scope, None, &status) {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::KnowledgeEntry),
                    "knowledge record excluded by revoked grant or status",
                );
                continue;
            }
            if [&id, &title, &content, &provenance]
                .into_iter()
                .any(|t| gatekeeper::contains_secret_material(t))
            {
                acc.deny(
                    "secret_redacted",
                    Some(SemanticEntityKind::KnowledgeEntry),
                    "record excluded due to secret material detection",
                );
                continue;
            }
            if let Some(ref exp) = expires_ts
                && !parse_timestamp_seconds(exp).is_ok_and(|e| e > reference_ts)
            {
                acc.exclude("expired_or_invalid_expiry");
                continue;
            }
            let effective_ts = updated_at.as_deref().unwrap_or(created_at.as_str());
            if !timestamp_in_interval(Some(effective_ts), plan.time_interval.as_ref())? {
                acc.exclude("outside_time_interval");
                continue;
            }
            let authority = AuthorityClass::AdvisoryKnowledge;
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::KnowledgeEntry,
                "knowledge",
                &status,
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            if explicit_empty_topic {
                acc.exclude("irrelevant");
                continue;
            }
            let score = lexical_overlap_score(query_terms, &title, &content);
            if !query_terms.is_empty() && score == 0 {
                acc.exclude("irrelevant");
                continue;
            }
            let mut freshness = "not_captured_at_write".to_string();
            let mut provenance_class = "recorded_source_unverified".to_string();
            let mut source_observation = BTreeMap::new();
            let mut reasons = vec!["authorized_knowledge_scope".to_string()];
            if let Some(rel) = provenance.strip_prefix("file:") {
                let rel_clean = rel.split('#').next().unwrap_or("");
                let observed = observe_file_source(repo_root, rel_clean);
                if observed == "unavailable" {
                    freshness = "source_unavailable".to_string();
                    acc.unresolved(
                        "source_unavailable",
                        &provenance,
                        "cited file source is unavailable in repository snapshot",
                    );
                } else if let Some(attested) =
                    write_attestations.get(&id).and_then(|m| m.get(&provenance))
                {
                    provenance_class = "write_time_source_attested".to_string();
                    if attested == &observed {
                        freshness = "source_attested_current".to_string();
                    } else {
                        freshness = "source_changed_since_write".to_string();
                        acc.stale_source_seen = true;
                        reasons.push("source_file_modified_since_attestation".to_string());
                        acc.unresolved(
                            "stale_source",
                            &provenance,
                            "cited file bytes differ from write-time attestation digest",
                        );
                    }
                }
                source_observation.insert(provenance.clone(), observed);
            }
            let source_hash = sha256_prefixed(
                format!("{id}|{title}|{content}|{provenance}|{scope}|{status}").as_bytes(),
            );
            acc.records.push((
                EvidenceRecord {
                    id,
                    entity_kind: SemanticEntityKind::KnowledgeEntry,
                    record_kind: "knowledge".to_string(),
                    title,
                    excerpt: truncate_utf8_bytes(&content, MAX_EXCERPT_BYTES),
                    scope,
                    status,
                    authority_class: authority,
                    provenance: if provenance.is_empty() {
                        vec![]
                    } else {
                        vec![provenance]
                    },
                    provenance_class,
                    freshness,
                    source_hash,
                    timestamp: Some(effective_ts.to_string()),
                    event_seq: None,
                    source_observation,
                    selection_reasons: reasons,
                    supersedes_id: supersedes_id.filter(|s| !s.is_empty()),
                    edge_provenance: None,
                },
                score,
            ));
        }
    }

    // B. Federation `nodes` table
    if table_exists_on_conn(conn, "nodes") {
        let mut stmt = conn.prepare(
            "SELECT id, node_type, status, confidence, title, body, scope,
                    created_at, updated_at, effective_from, effective_to, actor
             FROM nodes
             ORDER BY id ASC
             LIMIT ?1",
        )?;
        let scan_limit = (MAX_SCAN_CANDIDATES + 1) as i64;
        let rows = stmt.query_map(params![scan_limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, String>(11)?,
            ))
        })?;
        let mut fetched = Vec::new();
        for r in rows {
            fetched.push(r?);
        }
        if fetched.len() > MAX_SCAN_CANDIDATES {
            acc.truncated = true;
            acc.truncation_reasons
                .insert("candidate_scan_cap_reached".to_string());
            fetched.truncate(MAX_SCAN_CANDIDATES);
        }

        for (
            id,
            node_type,
            status,
            confidence,
            title,
            body,
            scope,
            created_at,
            updated_at,
            effective_from,
            effective_to,
            actor,
        ) in fetched
        {
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            if !is_scope_authorized(&scope, authorized_scopes) {
                acc.deny(
                    "scope_denied",
                    Some(SemanticEntityKind::FederationNode),
                    "federation node outside authorized query scope",
                );
                continue;
            }
            if is_revoked(revoked_set, &id, &scope, Some(&actor), &status) {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::FederationNode),
                    "federation node excluded by revoked grant or status",
                );
                continue;
            }
            if [&id, &title, &body]
                .into_iter()
                .any(|t| gatekeeper::contains_secret_material(t))
            {
                acc.deny(
                    "secret_redacted",
                    Some(SemanticEntityKind::FederationNode),
                    "federation node excluded due to secret material detection",
                );
                continue;
            }
            if !node_in_effective_window(
                effective_from.as_deref(),
                effective_to.as_deref(),
                reference_ts,
            ) {
                acc.exclude("outside_effective_window");
                continue;
            }
            let effective_ts = if updated_at.is_empty() {
                created_at.as_str()
            } else {
                updated_at.as_str()
            };
            if !timestamp_in_interval(Some(effective_ts), plan.time_interval.as_ref())? {
                acc.exclude("outside_time_interval");
                continue;
            }
            let authority = if node_type == "decision" {
                AuthorityClass::DeclaredDecision
            } else {
                AuthorityClass::AdvisoryKnowledge
            };
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::FederationNode,
                &node_type,
                &status,
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            if explicit_empty_topic {
                acc.exclude("irrelevant");
                continue;
            }
            let score = lexical_overlap_score(query_terms, &title, &body);
            if !query_terms.is_empty() && score == 0 {
                acc.exclude("irrelevant");
                continue;
            }
            let sources = read_node_sources_readonly(conn, &id);
            let source_hash = sha256_prefixed(
                format!("{id}|{node_type}|{title}|{body}|{scope}|{status}|{confidence}").as_bytes(),
            );
            acc.records.push((
                EvidenceRecord {
                    id: format!("federation:{id}"),
                    entity_kind: SemanticEntityKind::FederationNode,
                    record_kind: node_type,
                    title,
                    excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                    scope,
                    status,
                    authority_class: authority,
                    provenance: sources,
                    provenance_class: format!("declared_{confidence}"),
                    freshness: "not_captured_at_write".to_string(),
                    source_hash,
                    timestamp: Some(effective_ts.to_string()),
                    event_seq: None,
                    source_observation: BTreeMap::new(),
                    selection_reasons: vec!["authorized_federation_node".to_string()],
                    supersedes_id: None,
                    edge_provenance: None,
                },
                score,
            ));
        }
    }

    // C. Health `claims` and `proof_events` (when requested or unfiltered)
    if (plan.entity_kinds.is_empty()
        || plan.entity_kinds.contains(&SemanticEntityKind::HealthClaim))
        && table_exists_on_conn(conn, "claims")
    {
        let mut stmt = conn.prepare(
            "SELECT id, subject, kind, provenance, created_at
             FROM claims
             ORDER BY id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![MAX_SCAN_CANDIDATES as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for row in rows.flatten() {
            let (id, subject, kind, provenance, created_at) = row;
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                acc.deny(
                    "scope_denied",
                    Some(SemanticEntityKind::HealthClaim),
                    "health claim outside authorized query scope",
                );
                continue;
            }
            if is_revoked(revoked_set, &id, scope, None, "active") {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::HealthClaim),
                    "health claim excluded by revoked grant",
                );
                continue;
            }
            if !timestamp_in_interval(Some(&created_at), plan.time_interval.as_ref())? {
                acc.exclude("outside_time_interval");
                continue;
            }
            let authority = AuthorityClass::RecordedAssertion;
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::HealthClaim,
                &kind,
                "active",
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            if explicit_empty_topic {
                acc.exclude("irrelevant");
                continue;
            }
            let score =
                lexical_overlap_score(query_terms, &subject, provenance.as_deref().unwrap_or(""));
            if !query_terms.is_empty() && score == 0 {
                acc.exclude("irrelevant");
                continue;
            }
            let source_hash =
                sha256_prefixed(format!("{id}|{subject}|{kind}|{created_at}").as_bytes());
            acc.records.push((
                EvidenceRecord {
                    id,
                    entity_kind: SemanticEntityKind::HealthClaim,
                    record_kind: kind,
                    title: subject,
                    excerpt: truncate_utf8_bytes(
                        provenance
                            .as_deref()
                            .unwrap_or("claim recorded without inline prose"),
                        MAX_EXCERPT_BYTES,
                    ),
                    scope: scope.to_string(),
                    status: "active".to_string(),
                    authority_class: authority,
                    provenance: provenance.into_iter().filter(|p| !p.is_empty()).collect(),
                    provenance_class: "recorded_claim".to_string(),
                    freshness: "snapshot_bound".to_string(),
                    source_hash,
                    timestamp: Some(created_at),
                    event_seq: None,
                    source_observation: BTreeMap::new(),
                    selection_reasons: vec!["authorized_health_claim".to_string()],
                    supersedes_id: None,
                    edge_provenance: None,
                },
                score,
            ));
        }
    }

    if (plan.entity_kinds.is_empty() || plan.entity_kinds.contains(&SemanticEntityKind::ProofEvent))
        && table_exists_on_conn(conn, "proof_events")
    {
        let mut stmt = conn.prepare(
            "SELECT event_id, claim_id, ts, surface, result, sla_seconds
             FROM proof_events
             ORDER BY event_id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![MAX_SCAN_CANDIDATES as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows.flatten() {
            let (event_id, claim_id, ts, surface, result_str, sla_seconds) = row;
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                acc.deny(
                    "scope_denied",
                    Some(SemanticEntityKind::ProofEvent),
                    "proof event outside authorized query scope",
                );
                continue;
            }
            if is_revoked(revoked_set, &event_id, scope, None, &result_str) {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::ProofEvent),
                    "proof event excluded by revoked grant",
                );
                continue;
            }
            if !timestamp_in_interval(Some(&ts), plan.time_interval.as_ref())? {
                acc.exclude("outside_time_interval");
                continue;
            }
            let authority = AuthorityClass::ProofEvidence;
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::ProofEvent,
                "proof_event",
                &result_str,
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            let body = format!(
                "claim={claim_id} surface={surface} result={result_str} sla={sla_seconds}s"
            );
            if explicit_empty_topic {
                acc.exclude("irrelevant");
                continue;
            }
            let score = lexical_overlap_score(query_terms, &surface, &body);
            if !query_terms.is_empty() && score == 0 {
                acc.exclude("irrelevant");
                continue;
            }
            let source_hash = sha256_prefixed(
                format!("{event_id}|{claim_id}|{ts}|{surface}|{result_str}|{sla_seconds}")
                    .as_bytes(),
            );
            acc.records.push((
                EvidenceRecord {
                    id: event_id,
                    entity_kind: SemanticEntityKind::ProofEvent,
                    record_kind: "proof_event".to_string(),
                    title: format!("Proof event ({surface})"),
                    excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                    scope: scope.to_string(),
                    status: result_str,
                    authority_class: authority,
                    provenance: vec![format!("claim:{claim_id}")],
                    provenance_class: "historical_proof_event".to_string(),
                    freshness: "immutable_event".to_string(),
                    source_hash,
                    timestamp: Some(ts),
                    event_seq: None,
                    source_observation: BTreeMap::new(),
                    selection_reasons: vec!["authorized_proof_evidence".to_string()],
                    supersedes_id: None,
                    edge_provenance: None,
                },
                score,
            ));
        }
    }

    Ok(())
}

fn node_in_effective_window(
    effective_from: Option<&str>,
    effective_to: Option<&str>,
    reference_ts: i64,
) -> bool {
    let start = effective_from
        .filter(|s| !s.trim().is_empty())
        .map(parse_timestamp_seconds)
        .transpose();
    let end = effective_to
        .filter(|s| !s.trim().is_empty())
        .map(parse_timestamp_seconds)
        .transpose();
    match (start, end) {
        (Ok(s), Ok(e)) => {
            if let (Some(sv), Some(ev)) = (s, e)
                && sv >= ev
            {
                return false;
            }
            let after_start = s.is_none_or(|sv| reference_ts >= sv);
            let before_end = e.is_none_or(|ev| reference_ts < ev);
            after_start && before_end
        }
        _ => false,
    }
}

fn read_node_sources_readonly(conn: &Connection, node_id: &str) -> Vec<String> {
    if !table_exists_on_conn(conn, "node_edges") {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT json_extract(metadata, '$.source')
         FROM node_edges
         WHERE source_id = ?1 AND edge_type = 'source'
         ORDER BY json_extract(metadata, '$.source') ASC
         LIMIT 16",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![node_id], |row| row.get::<_, Option<String>>(0)) else {
        return Vec::new();
    };
    rows.flatten().flatten().collect()
}

#[allow(clippy::too_many_arguments)]
fn evaluate_source_target(
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    plan: &EvidenceQueryPlan,
    authorized_scopes: &BTreeSet<String>,
    revoked_set: &BTreeSet<String>,
    query_terms: &BTreeSet<String>,
    explicit_empty_topic: bool,
    acc: &mut ExecutionAccumulator,
) -> Result<(), DecapodError> {
    // A. Explicit repo-bounded source files from path scope and touched_paths
    let mut candidate_paths = BTreeSet::new();
    if let Some(rel) = plan.scope.strip_prefix("path:") {
        candidate_paths.insert(rel.to_string());
    }
    for rel in &plan.touched_paths {
        candidate_paths.insert(rel.clone());
    }

    if plan.entity_kinds.is_empty() || plan.entity_kinds.contains(&SemanticEntityKind::SourceFile) {
        for rel in candidate_paths {
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            if is_secret_sensitive_path(&rel) {
                acc.deny(
                    "secret_path_denied",
                    Some(SemanticEntityKind::SourceFile),
                    "secret-sensitive path rejected",
                );
                continue;
            }
            let scope = format!("path:{rel}");
            if !is_scope_authorized(&scope, authorized_scopes) {
                acc.deny(
                    "scope_denied",
                    Some(SemanticEntityKind::SourceFile),
                    "source path outside authorized scope",
                );
                continue;
            }
            if is_revoked(revoked_set, &rel, &scope, None, "active") {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::SourceFile),
                    "source path excluded by revoked grant",
                );
                continue;
            }
            let authority = AuthorityClass::GovernedSource;
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::SourceFile,
                "source_anchor",
                "active",
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            match read_source_anchor(repo_root, snapshot, &rel, 1, 64, MAX_EXCERPT_BYTES * 2) {
                Ok(anchor) => {
                    if gatekeeper::contains_secret_material(&anchor.content) {
                        acc.deny(
                            "secret_redacted",
                            Some(SemanticEntityKind::SourceFile),
                            "source anchor excluded due to secret material",
                        );
                        continue;
                    }
                    if explicit_empty_topic {
                        acc.exclude("irrelevant");
                        continue;
                    }
                    let score = lexical_overlap_score(query_terms, &anchor.path, &anchor.content);
                    if !query_terms.is_empty() && score == 0 {
                        acc.exclude("irrelevant");
                        continue;
                    }
                    let mut source_obs = BTreeMap::new();
                    source_obs.insert(format!("file:{}", anchor.path), anchor.file_sha256.clone());
                    acc.records.push((
                        EvidenceRecord {
                            id: format!("source:{}", anchor.path),
                            entity_kind: SemanticEntityKind::SourceFile,
                            record_kind: "source_anchor".to_string(),
                            title: anchor.path.clone(),
                            excerpt: truncate_utf8_bytes(&anchor.content, MAX_EXCERPT_BYTES),
                            scope,
                            status: "active".to_string(),
                            authority_class: authority,
                            provenance: vec![format!("file:{}", anchor.path)],
                            provenance_class: "repo_bounded_source_anchor".to_string(),
                            freshness: "source_attested_current".to_string(),
                            source_hash: anchor.file_sha256,
                            timestamp: None,
                            event_seq: None,
                            source_observation: source_obs,
                            selection_reasons: vec!["authorized_repo_source".to_string()],
                            supersedes_id: None,
                            edge_provenance: None,
                        },
                        score,
                    ));
                }
                Err(_) => {
                    acc.unresolved(
                        "source_unavailable",
                        &format!("file:{rel}"),
                        "source file does not exist or is unreadable in current snapshot",
                    );
                }
            }
        }
    }

    // B. Scoped Constitution / Living Spec fragments via existing `docs::resolve_scoped_context`
    if plan.entity_kinds.is_empty()
        || plan
            .entity_kinds
            .contains(&SemanticEntityKind::ConstitutionFragment)
    {
        let doc_scope = match plan.scope.as_str() {
            "specs" | "operations" | "runbooks" => Some(plan.scope.as_str()),
            _ => None,
        };
        let scoped = docs::resolve_scoped_context(
            repo_root,
            plan.topic.as_deref(),
            None,
            &plan.touched_paths,
            &[],
            plan.limit,
            doc_scope,
        );
        for frag in scoped.fragments {
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            let authority = AuthorityClass::BindingConstitution;
            if let Err(reason) = passes_kind_status_authority(
                plan,
                SemanticEntityKind::ConstitutionFragment,
                "constitution_rule",
                "active",
                authority,
            ) {
                acc.exclude(reason);
                continue;
            }
            if is_revoked(revoked_set, &frag.r#ref, &plan.scope, None, "active") {
                acc.deny(
                    "revoked_grant",
                    Some(SemanticEntityKind::ConstitutionFragment),
                    "constitution fragment excluded by revoked grant",
                );
                continue;
            }
            let score = lexical_overlap_score(query_terms, &frag.title, &frag.excerpt);
            acc.records.push((
                EvidenceRecord {
                    id: format!("constitution:{}", frag.r#ref),
                    entity_kind: SemanticEntityKind::ConstitutionFragment,
                    record_kind: "constitution_rule".to_string(),
                    title: frag.title,
                    excerpt: truncate_utf8_bytes(&frag.excerpt, MAX_EXCERPT_BYTES),
                    scope: plan.scope.clone(),
                    status: "active".to_string(),
                    authority_class: authority,
                    provenance: vec![frag.r#ref],
                    provenance_class: "embedded_constitution_projection".to_string(),
                    freshness: "binary_pinned".to_string(),
                    source_hash: frag.hash,
                    timestamp: None,
                    event_seq: None,
                    source_observation: BTreeMap::new(),
                    selection_reasons: vec!["scoped_constitution_fragment".to_string()],
                    supersedes_id: None,
                    edge_provenance: None,
                },
                score.max(1),
            ));
        }
    }

    Ok(())
}

/// Check if an untyped seed ID matches multiple distinct entity tables in `decapod.db`
/// to prevent silent cross-namespace identity conflation (#2277).
fn matching_entity_kinds_for_id(conn: &Connection, id: &str) -> Vec<SemanticEntityKind> {
    let mut matched = Vec::new();
    let checks: &[(&str, &str, SemanticEntityKind)] = &[
        (
            "knowledge",
            "SELECT 1 FROM knowledge WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::KnowledgeEntry,
        ),
        (
            "nodes",
            "SELECT 1 FROM nodes WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::FederationNode,
        ),
        (
            "decisions",
            "SELECT 1 FROM decisions WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::Decision,
        ),
        (
            "claims",
            "SELECT 1 FROM claims WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::HealthClaim,
        ),
        (
            "tasks",
            "SELECT 1 FROM tasks WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::Task,
        ),
        (
            "obligations",
            "SELECT 1 FROM obligations WHERE id = ?1 LIMIT 1",
            SemanticEntityKind::Obligation,
        ),
        (
            "proof_events",
            "SELECT 1 FROM proof_events WHERE event_id = ?1 LIMIT 1",
            SemanticEntityKind::ProofEvent,
        ),
    ];
    for (table, sql, kind) in checks {
        if table_exists_on_conn(conn, table)
            && conn
                .query_row(sql, params![id], |r| r.get::<_, i64>(0))
                .optional()
                .ok()
                .flatten()
                .is_some()
        {
            matched.push(*kind);
        }
    }
    matched
}

enum LoadedNodeOutcome {
    Authorized(Box<EvidenceRecord>),
    Denied(&'static str, &'static str),
    Filtered(&'static str),
    Missing,
}

#[allow(clippy::too_many_arguments)]
fn load_authorized_entity(
    conn: &Connection,
    repo_root: &Path,
    kind: SemanticEntityKind,
    id: &str,
    plan: &EvidenceQueryPlan,
    authorized_scopes: &BTreeSet<String>,
    revoked_set: &BTreeSet<String>,
    reference_ts: i64,
    edge_provenance: Option<EdgeProvenance>,
    write_attestations: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<LoadedNodeOutcome, DecapodError> {
    match kind {
        SemanticEntityKind::FederationNode => {
            if !table_exists_on_conn(conn, "nodes") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, node_type, status, confidence, title, body, scope,
                            created_at, updated_at, effective_from, effective_to, actor
                     FROM nodes WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, String>(8)?,
                            r.get::<_, Option<String>>(9)?,
                            r.get::<_, Option<String>>(10)?,
                            r.get::<_, String>(11)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                nid,
                node_type,
                status,
                confidence,
                title,
                body,
                scope,
                created_at,
                updated_at,
                effective_from,
                effective_to,
                actor,
            )) = row
            else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            if !is_scope_authorized(&scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable federation node is outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &nid, &scope, Some(&actor), &status) {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable federation node excluded by revoked grant or status",
                ));
            }
            if [&nid, &title, &body]
                .into_iter()
                .any(|t| gatekeeper::contains_secret_material(t))
            {
                return Ok(LoadedNodeOutcome::Denied(
                    "secret_redacted",
                    "reachable federation node excluded due to secret material",
                ));
            }
            if !node_in_effective_window(
                effective_from.as_deref(),
                effective_to.as_deref(),
                reference_ts,
            ) {
                return Ok(LoadedNodeOutcome::Filtered("outside_effective_window"));
            }
            let ts = if updated_at.is_empty() {
                created_at.as_str()
            } else {
                updated_at.as_str()
            };
            if !timestamp_in_interval(Some(ts), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = if node_type == "decision" {
                AuthorityClass::DeclaredDecision
            } else {
                AuthorityClass::AdvisoryKnowledge
            };
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, &node_type, &status, authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let sources = read_node_sources_readonly(conn, &nid);
            let source_hash = sha256_prefixed(
                format!("{nid}|{node_type}|{title}|{body}|{scope}|{status}|{confidence}")
                    .as_bytes(),
            );
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: format!("federation:{nid}"),
                entity_kind: kind,
                record_kind: node_type,
                title,
                excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                scope,
                status,
                authority_class: authority,
                provenance: sources,
                provenance_class: format!("declared_{confidence}"),
                freshness: "not_captured_at_write".to_string(),
                source_hash,
                timestamp: Some(ts.to_string()),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec![if edge_provenance.is_some() {
                    "authorized_relationship_traversal".to_string()
                } else {
                    "authorized_relationship_seed".to_string()
                }],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        SemanticEntityKind::KnowledgeEntry => {
            if !table_exists_on_conn(conn, "knowledge") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, title, content, provenance, created_at, updated_at,
                            status, expires_ts, supersedes_id, scope
                     FROM knowledge WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, Option<String>>(7)?,
                            r.get::<_, Option<String>>(8)?,
                            r.get::<_, String>(9)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                kid,
                title,
                content,
                provenance,
                created_at,
                updated_at,
                status,
                expires_ts,
                supersedes_id,
                scope,
            )) = row
            else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            if !is_scope_authorized(&scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable knowledge entry is outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &kid, &scope, None, &status) {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable knowledge entry excluded by revoked grant or status",
                ));
            }
            if [&kid, &title, &content, &provenance]
                .into_iter()
                .any(|t| gatekeeper::contains_secret_material(t))
            {
                return Ok(LoadedNodeOutcome::Denied(
                    "secret_redacted",
                    "reachable knowledge entry excluded due to secret material",
                ));
            }
            if let Some(ref exp) = expires_ts
                && !parse_timestamp_seconds(exp).is_ok_and(|e| e > reference_ts)
            {
                return Ok(LoadedNodeOutcome::Filtered("expired_or_invalid_expiry"));
            }
            let ts = updated_at.as_deref().unwrap_or(created_at.as_str());
            if !timestamp_in_interval(Some(ts), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::AdvisoryKnowledge;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, "knowledge", &status, authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let mut freshness = "not_captured_at_write".to_string();
            let mut provenance_class = "recorded_source_unverified".to_string();
            let mut source_observation = BTreeMap::new();
            if let Some(rel) = provenance.strip_prefix("file:") {
                let rel_clean = rel.split('#').next().unwrap_or("");
                let observed = observe_file_source(repo_root, rel_clean);
                if observed == "unavailable" {
                    freshness = "source_unavailable".to_string();
                } else if let Some(attested) = write_attestations
                    .get(&kid)
                    .and_then(|m| m.get(&provenance))
                {
                    provenance_class = "write_time_source_attested".to_string();
                    freshness = if attested == &observed {
                        "source_attested_current".to_string()
                    } else {
                        "source_changed_since_write".to_string()
                    };
                }
                source_observation.insert(provenance.clone(), observed);
            }
            let source_hash = sha256_prefixed(
                format!("{kid}|{title}|{content}|{provenance}|{scope}|{status}").as_bytes(),
            );
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: kid,
                entity_kind: kind,
                record_kind: "knowledge".to_string(),
                title,
                excerpt: truncate_utf8_bytes(&content, MAX_EXCERPT_BYTES),
                scope,
                status,
                authority_class: authority,
                provenance: if provenance.is_empty() {
                    vec![]
                } else {
                    vec![provenance]
                },
                provenance_class,
                freshness,
                source_hash,
                timestamp: Some(ts.to_string()),
                event_seq: None,
                source_observation,
                selection_reasons: vec![if edge_provenance.is_some() {
                    "authorized_relationship_traversal".to_string()
                } else {
                    "authorized_relationship_seed".to_string()
                }],
                supersedes_id: supersedes_id.filter(|s| !s.is_empty()),
                edge_provenance,
            })))
        }
        SemanticEntityKind::HealthClaim => {
            if !table_exists_on_conn(conn, "claims") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, subject, kind, provenance, created_at FROM claims WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?;
            let Some((cid, subject, ckind, provenance, created_at)) = row else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable health claim outside authorized scope",
                ));
            }
            if is_revoked(revoked_set, &cid, scope, None, "active") {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable health claim excluded by revoked grant",
                ));
            }
            if !timestamp_in_interval(Some(&created_at), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::RecordedAssertion;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, &ckind, "active", authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let source_hash =
                sha256_prefixed(format!("{cid}|{subject}|{ckind}|{created_at}").as_bytes());
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: cid,
                entity_kind: kind,
                record_kind: ckind,
                title: subject,
                excerpt: truncate_utf8_bytes(
                    provenance.as_deref().unwrap_or("recorded health claim"),
                    MAX_EXCERPT_BYTES,
                ),
                scope: scope.to_string(),
                status: "active".to_string(),
                authority_class: authority,
                provenance: provenance.into_iter().filter(|p| !p.is_empty()).collect(),
                provenance_class: "recorded_claim".to_string(),
                freshness: "snapshot_bound".to_string(),
                source_hash,
                timestamp: Some(created_at),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec!["authorized_relationship_traversal".to_string()],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        SemanticEntityKind::Task => {
            if !table_exists_on_conn(conn, "tasks") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, title, description, status, scope, created_at, updated_at, owner
                     FROM tasks WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                        ))
                    },
                )
                .optional()?;
            let Some((tid, title, description, status, scope, created_at, updated_at, owner)) = row
            else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            let effective_scope = if scope.trim().is_empty() {
                format!("task:{tid}")
            } else {
                scope
            };
            if !is_scope_authorized(&effective_scope, authorized_scopes)
                && !is_scope_authorized(&format!("task:{tid}"), authorized_scopes)
            {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable task outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &tid, &effective_scope, Some(&owner), &status) {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable task excluded by revoked grant",
                ));
            }
            let ts = if updated_at.is_empty() {
                created_at.as_str()
            } else {
                updated_at.as_str()
            };
            if !timestamp_in_interval(Some(ts), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::RecordedAssertion;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, "task", &status, authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let source_hash =
                sha256_prefixed(format!("{tid}|{title}|{description}|{status}").as_bytes());
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: tid,
                entity_kind: kind,
                record_kind: "task".to_string(),
                title,
                excerpt: truncate_utf8_bytes(&description, MAX_EXCERPT_BYTES),
                scope: effective_scope,
                status,
                authority_class: authority,
                provenance: vec![],
                provenance_class: "canonical_task_record".to_string(),
                freshness: "snapshot_bound".to_string(),
                source_hash,
                timestamp: Some(ts.to_string()),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec!["authorized_relationship_traversal".to_string()],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        SemanticEntityKind::Obligation => {
            if !table_exists_on_conn(conn, "obligations") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at
                     FROM obligations WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                        ))
                    },
                )
                .optional()?;
            let Some((oid, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)) =
                row
            else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable obligation outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &oid, scope, None, &status) {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable obligation excluded by revoked grant",
                ));
            }
            let ts = if updated_at.is_empty() {
                created_at.as_str()
            } else {
                updated_at.as_str()
            };
            if !timestamp_in_interval(Some(ts), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::RecordedAssertion;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, "obligation", &status, authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let body = format!(
                "intent_ref={intent_ref} risk_tier={risk_tier} required_proofs={required_proofs}"
            );
            let source_hash = sha256_prefixed(format!("{oid}|{body}|{status}").as_bytes());
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: oid,
                entity_kind: kind,
                record_kind: "obligation".to_string(),
                title: format!("Obligation ({intent_ref})"),
                excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                scope: scope.to_string(),
                status,
                authority_class: authority,
                provenance: vec![intent_ref],
                provenance_class: "canonical_obligation_record".to_string(),
                freshness: "snapshot_bound".to_string(),
                source_hash,
                timestamp: Some(ts.to_string()),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec!["authorized_relationship_traversal".to_string()],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        SemanticEntityKind::Decision => {
            if !table_exists_on_conn(conn, "decisions") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT id, question_text, chosen_label, rationale, created_at, actor
                     FROM decisions WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((did, question, chosen, rationale, created_at, actor)) = row else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable decision outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &did, scope, Some(&actor), "active") {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable decision excluded by revoked grant",
                ));
            }
            if !timestamp_in_interval(Some(&created_at), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::DeclaredDecision;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, "decision", "active", authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let body = format!("{chosen}: {}", rationale.unwrap_or_default());
            let source_hash = sha256_prefixed(format!("{did}|{question}|{body}").as_bytes());
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: did,
                entity_kind: kind,
                record_kind: "decision".to_string(),
                title: question,
                excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                scope: scope.to_string(),
                status: "active".to_string(),
                authority_class: authority,
                provenance: vec![],
                provenance_class: "recorded_decision".to_string(),
                freshness: "snapshot_bound".to_string(),
                source_hash,
                timestamp: Some(created_at),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec!["authorized_relationship_seed".to_string()],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        SemanticEntityKind::ProofEvent => {
            if !table_exists_on_conn(conn, "proof_events") {
                return Ok(LoadedNodeOutcome::Missing);
            }
            let row = conn
                .query_row(
                    "SELECT event_id, claim_id, ts, surface, result, sla_seconds
                     FROM proof_events WHERE event_id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((eid, claim_id, ts, surface, result_str, sla_seconds)) = row else {
                return Ok(LoadedNodeOutcome::Missing);
            };
            let scope = "repo";
            if !is_scope_authorized(scope, authorized_scopes) {
                return Ok(LoadedNodeOutcome::Denied(
                    "scope_denied",
                    "reachable proof event outside authorized query scope",
                ));
            }
            if is_revoked(revoked_set, &eid, scope, None, &result_str) {
                return Ok(LoadedNodeOutcome::Denied(
                    "revoked_grant",
                    "reachable proof event excluded by revoked grant",
                ));
            }
            if !timestamp_in_interval(Some(&ts), plan.time_interval.as_ref())? {
                return Ok(LoadedNodeOutcome::Filtered("outside_time_interval"));
            }
            let authority = AuthorityClass::ProofEvidence;
            if let Err(reason) =
                passes_kind_status_authority(plan, kind, "proof_event", &result_str, authority)
            {
                return Ok(LoadedNodeOutcome::Filtered(reason));
            }
            let body = format!(
                "claim={claim_id} surface={surface} result={result_str} sla={sla_seconds}s"
            );
            let source_hash = sha256_prefixed(format!("{eid}|{body}").as_bytes());
            Ok(LoadedNodeOutcome::Authorized(Box::new(EvidenceRecord {
                id: eid,
                entity_kind: kind,
                record_kind: "proof_event".to_string(),
                title: format!("Proof event ({surface})"),
                excerpt: truncate_utf8_bytes(&body, MAX_EXCERPT_BYTES),
                scope: scope.to_string(),
                status: result_str,
                authority_class: authority,
                provenance: vec![format!("claim:{claim_id}")],
                provenance_class: "historical_proof_event".to_string(),
                freshness: "immutable_event".to_string(),
                source_hash,
                timestamp: Some(ts),
                event_seq: None,
                source_observation: BTreeMap::new(),
                selection_reasons: vec!["authorized_relationship_traversal".to_string()],
                supersedes_id: None,
                edge_provenance,
            })))
        }
        _ => Ok(LoadedNodeOutcome::Missing),
    }
}

fn fetch_neighbors_readonly(
    conn: &Connection,
    desc: &SemanticRelationDescriptor,
    rel: &RelationshipTraversalSpec,
    current_id: &str,
) -> Result<Vec<(String, SemanticEntityKind, String)>, DecapodError> {
    let mut out = Vec::new();
    match desc.id {
        "federation_node_edge_advisory" => {
            if !table_exists_on_conn(conn, "node_edges") {
                return Ok(out);
            }
            let (sql, next_kind) = match rel.direction {
                TraversalDirection::Outbound => (
                    "SELECT target_id, edge_type FROM node_edges
                     WHERE source_id = ?1 AND edge_type != 'source'
                     ORDER BY target_id ASC, edge_type ASC LIMIT 64",
                    SemanticEntityKind::FederationNode,
                ),
                TraversalDirection::Inbound => (
                    "SELECT source_id, edge_type FROM node_edges
                     WHERE target_id = ?1 AND edge_type != 'source'
                     ORDER BY source_id ASC, edge_type ASC LIMIT 64",
                    SemanticEntityKind::FederationNode,
                ),
                TraversalDirection::None => return Ok(out),
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map(params![current_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for (target_id, edge_type) in rows.flatten() {
                if !rel.edge_types.is_empty() && !rel.edge_types.contains(&edge_type) {
                    continue;
                }
                out.push((target_id, next_kind, edge_type));
            }
        }
        "knowledge_supersession_link" => {
            if !table_exists_on_conn(conn, "knowledge") {
                return Ok(out);
            }
            match rel.direction {
                TraversalDirection::Outbound => {
                    if let Some(target) = conn
                        .query_row(
                            "SELECT supersedes_id FROM knowledge WHERE id = ?1",
                            params![current_id],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .optional()?
                        .flatten()
                        .filter(|s| !s.is_empty())
                    {
                        out.push((
                            target,
                            SemanticEntityKind::KnowledgeEntry,
                            "supersedes".to_string(),
                        ));
                    }
                }
                TraversalDirection::Inbound => {
                    let mut stmt = conn.prepare(
                        "SELECT id FROM knowledge WHERE supersedes_id = ?1 ORDER BY id ASC LIMIT 64",
                    )?;
                    let rows = stmt.query_map(params![current_id], |r| r.get::<_, String>(0))?;
                    for src in rows.flatten() {
                        out.push((
                            src,
                            SemanticEntityKind::KnowledgeEntry,
                            "superseded_by".to_string(),
                        ));
                    }
                }
                TraversalDirection::None => {}
            }
        }
        "knowledge_claim_advisory_link" => {
            if !table_exists_on_conn(conn, "knowledge") {
                return Ok(out);
            }
            if rel.direction == TraversalDirection::Outbound
                && let Some(claim_id) = conn
                    .query_row(
                        "SELECT claim_id FROM knowledge WHERE id = ?1",
                        params![current_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .filter(|s| !s.is_empty())
            {
                out.push((
                    claim_id,
                    SemanticEntityKind::HealthClaim,
                    "cites_claim".to_string(),
                ));
            }
        }
        "decision_federation_node_link" => {
            if !table_exists_on_conn(conn, "decisions") {
                return Ok(out);
            }
            if rel.direction == TraversalDirection::Outbound
                && let Some(node_id) = conn
                    .query_row(
                        "SELECT federation_node_id FROM decisions WHERE id = ?1",
                        params![current_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .filter(|s| !s.is_empty())
            {
                out.push((
                    node_id,
                    SemanticEntityKind::FederationNode,
                    "projects_to_node".to_string(),
                ));
            }
        }
        "task_dependency_resolved_fk" => {
            if !table_exists_on_conn(conn, "task_dependencies") {
                return Ok(out);
            }
            let sql = match rel.direction {
                TraversalDirection::Outbound => {
                    "SELECT depends_on_task_id FROM task_dependencies WHERE task_id = ?1 ORDER BY depends_on_task_id ASC LIMIT 64"
                }
                TraversalDirection::Inbound => {
                    "SELECT task_id FROM task_dependencies WHERE depends_on_task_id = ?1 ORDER BY task_id ASC LIMIT 64"
                }
                TraversalDirection::None => return Ok(out),
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map(params![current_id], |r| r.get::<_, String>(0))?;
            for neighbor in rows.flatten() {
                out.push((neighbor, SemanticEntityKind::Task, "depends_on".to_string()));
            }
        }
        "obligation_dependency_edge" => {
            if !table_exists_on_conn(conn, "obligation_edges") {
                return Ok(out);
            }
            let sql = match rel.direction {
                TraversalDirection::Outbound => {
                    "SELECT to_id, kind FROM obligation_edges WHERE from_id = ?1 ORDER BY to_id ASC LIMIT 64"
                }
                TraversalDirection::Inbound => {
                    "SELECT from_id, kind FROM obligation_edges WHERE to_id = ?1 ORDER BY from_id ASC LIMIT 64"
                }
                TraversalDirection::None => return Ok(out),
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map(params![current_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for (neighbor, kind) in rows.flatten() {
                out.push((neighbor, SemanticEntityKind::Obligation, kind));
            }
        }
        "proof_event_claim_fk" => {
            if !table_exists_on_conn(conn, "proof_events") {
                return Ok(out);
            }
            match rel.direction {
                TraversalDirection::Outbound => {
                    if let Some(claim_id) = conn
                        .query_row(
                            "SELECT claim_id FROM proof_events WHERE event_id = ?1",
                            params![current_id],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()?
                    {
                        out.push((
                            claim_id,
                            SemanticEntityKind::HealthClaim,
                            "evidences_claim".to_string(),
                        ));
                    }
                }
                TraversalDirection::Inbound => {
                    let mut stmt = conn.prepare(
                        "SELECT event_id FROM proof_events WHERE claim_id = ?1 ORDER BY event_id ASC LIMIT 64",
                    )?;
                    let rows = stmt.query_map(params![current_id], |r| r.get::<_, String>(0))?;
                    for eid in rows.flatten() {
                        out.push((
                            eid,
                            SemanticEntityKind::ProofEvent,
                            "evidenced_by_proof".to_string(),
                        ));
                    }
                }
                TraversalDirection::None => {}
            }
        }
        _ => {}
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_relationship_target(
    conn: &Connection,
    repo_root: &Path,
    plan: &EvidenceQueryPlan,
    authorized_scopes: &BTreeSet<String>,
    revoked_set: &BTreeSet<String>,
    query_terms: &BTreeSet<String>,
    reference_ts: i64,
    acc: &mut ExecutionAccumulator,
) -> Result<(), DecapodError> {
    let Some(ref rel) = plan.relationship else {
        return Ok(());
    };
    let Some(desc) = lookup_relation_descriptor(&rel.relation_kind) else {
        return Err(plan_rejection(
            "UNKNOWN_RELATION_KIND",
            format!("unknown relation_kind '{}'", rel.relation_kind),
        ));
    };
    let write_attestations = read_write_attestations_readonly(conn);

    let default_seed_kind = match rel.direction {
        TraversalDirection::Inbound => desc.to_entity,
        TraversalDirection::Outbound | TraversalDirection::None => desc.from_entity,
    };

    let mut visited = BTreeSet::<(SemanticEntityKind, String)>::new();
    let mut queue = VecDeque::<(SemanticEntityKind, String, usize)>::new();

    for seed_id in &rel.seed_ids {
        // Explicit identity ambiguity check when caller did not specify `seed_entity_kind`.
        let seed_kind = if let Some(explicit) = rel.seed_entity_kind {
            explicit
        } else {
            let matches = matching_entity_kinds_for_id(conn, seed_id);
            if matches.len() > 1 {
                acc.unresolved(
                    "ambiguous_identity",
                    seed_id,
                    format!(
                        "seed ID '{}' matches multiple entity kinds ({:?}); specify relationship.seed_entity_kind",
                        seed_id,
                        matches.iter().map(|k| k.as_str()).collect::<Vec<_>>()
                    ),
                );
                continue;
            }
            default_seed_kind
        };

        acc.total_candidates += 1;
        acc.scanned_nodes += 1;
        match load_authorized_entity(
            conn,
            repo_root,
            seed_kind,
            seed_id,
            plan,
            authorized_scopes,
            revoked_set,
            reference_ts,
            None,
            &write_attestations,
        )? {
            LoadedNodeOutcome::Authorized(rec) => {
                let score = lexical_overlap_score(query_terms, &rec.title, &rec.excerpt);
                if query_terms.is_empty() || score > 0 {
                    acc.records.push((*rec, score.max(1)));
                } else {
                    acc.exclude("irrelevant");
                }
                visited.insert((seed_kind, seed_id.clone()));
                if rel.direction != TraversalDirection::None && rel.max_depth > 0 {
                    queue.push_back((seed_kind, seed_id.clone(), 0));
                }
            }
            LoadedNodeOutcome::Denied(code, reason) => {
                acc.deny(code, Some(seed_kind), reason);
            }
            LoadedNodeOutcome::Filtered(reason) => {
                acc.exclude(reason);
            }
            LoadedNodeOutcome::Missing => {
                acc.unresolved(
                    "missing_endpoint",
                    seed_id,
                    format!(
                        "seed {} '{}' was not found in authorized snapshot",
                        seed_kind.as_str(),
                        seed_id
                    ),
                );
            }
        }
    }

    // Cycle-safe, strictly bounded BFS traversal with per-node authorization enforcement.
    while let Some((_cur_kind, cur_id, depth)) = queue.pop_front() {
        if depth >= rel.max_depth {
            continue;
        }
        let neighbors = fetch_neighbors_readonly(conn, desc, rel, &cur_id)?;
        for (neighbor_id, neighbor_kind, edge_type) in neighbors {
            if acc.scanned_edges >= rel.max_edges {
                acc.truncated = true;
                acc.truncation_reasons
                    .insert("max_edges_reached".to_string());
                return Ok(());
            }
            acc.scanned_edges += 1;

            if visited.contains(&(neighbor_kind, neighbor_id.clone())) {
                acc.cycles_detected += 1;
                continue;
            }
            if acc.scanned_nodes >= rel.max_nodes {
                acc.truncated = true;
                acc.truncation_reasons
                    .insert("max_nodes_reached".to_string());
                return Ok(());
            }
            visited.insert((neighbor_kind, neighbor_id.clone()));
            acc.total_candidates += 1;
            acc.scanned_nodes += 1;
            let next_depth = depth + 1;
            if next_depth > acc.max_depth_reached {
                acc.max_depth_reached = next_depth;
            }

            let edge_prov = EdgeProvenance {
                relation_kind: desc.id.to_string(),
                relationship_basis: desc.relationship_basis,
                edge_type,
                from_id: cur_id.clone(),
                to_id: neighbor_id.clone(),
                direction: rel.direction,
                depth: next_depth,
            };

            // CRITICAL INVARIANT: A reachable node is NEVER authorized merely because reachable.
            match load_authorized_entity(
                conn,
                repo_root,
                neighbor_kind,
                &neighbor_id,
                plan,
                authorized_scopes,
                revoked_set,
                reference_ts,
                Some(edge_prov),
                &write_attestations,
            )? {
                LoadedNodeOutcome::Authorized(rec) => {
                    let score = lexical_overlap_score(query_terms, &rec.title, &rec.excerpt);
                    if query_terms.is_empty() || score > 0 {
                        acc.records.push((*rec, score.max(1)));
                    } else {
                        acc.exclude("irrelevant");
                    }
                    if next_depth < rel.max_depth {
                        queue.push_back((neighbor_kind, neighbor_id, next_depth));
                    } else {
                        // Peek whether unexpanded outgoing edges exist so truncation is disclosed honestly.
                        let further = fetch_neighbors_readonly(conn, desc, rel, &neighbor_id)?;
                        if !further.is_empty() {
                            acc.truncated = true;
                            acc.truncation_reasons
                                .insert("max_depth_reached".to_string());
                        }
                    }
                }
                LoadedNodeOutcome::Denied(code, reason) => {
                    // Denied reachable node is NEVER returned and NEVER expanded further.
                    acc.deny(code, Some(neighbor_kind), reason);
                }
                LoadedNodeOutcome::Filtered(reason) => {
                    acc.exclude(reason);
                }
                LoadedNodeOutcome::Missing => {
                    acc.unresolved(
                        "missing_endpoint",
                        &neighbor_id,
                        format!(
                            "referenced {} endpoint '{}' is missing in snapshot (orphaned ref preserved)",
                            neighbor_kind.as_str(),
                            neighbor_id
                        ),
                    );
                }
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn execute_dependent_stage(
    conn_opt: Option<&Connection>,
    repo_root: &Path,
    snapshot: &ObservationSnapshot,
    plan: &EvidenceQueryPlan,
    stage: &DependentStageSpec,
    prior_records: &[EvidenceRecord],
    authorized_scopes: &BTreeSet<String>,
    revoked_set: &BTreeSet<String>,
    reference_ts: i64,
    acc: &mut ExecutionAccumulator,
) -> Result<(), DecapodError> {
    match (stage.target, stage.bind_field) {
        (EvidenceTarget::Source, StageBindField::SourcePaths) => {
            let mut bound_paths = BTreeSet::new();
            for rec in prior_records {
                for prov in &rec.provenance {
                    if let Some(rel) = prov.strip_prefix("file:") {
                        let clean = rel.split('#').next().unwrap_or("");
                        if validate_relative_scope_path("stage.source_paths", clean).is_ok() {
                            bound_paths.insert(clean.to_string());
                        }
                    }
                }
            }
            for rel in bound_paths.into_iter().take(stage.limit) {
                if let Ok(anchor) =
                    read_source_anchor(repo_root, snapshot, &rel, 1, 48, MAX_EXCERPT_BYTES * 2)
                    && !gatekeeper::contains_secret_material(&anchor.content)
                {
                    let mut source_obs = BTreeMap::new();
                    source_obs.insert(format!("file:{}", anchor.path), anchor.file_sha256.clone());
                    acc.records.push((
                        EvidenceRecord {
                            id: format!("source:{}", anchor.path),
                            entity_kind: SemanticEntityKind::SourceFile,
                            record_kind: "source_anchor".to_string(),
                            title: anchor.path.clone(),
                            excerpt: truncate_utf8_bytes(&anchor.content, MAX_EXCERPT_BYTES),
                            scope: format!("path:{}", anchor.path),
                            status: "active".to_string(),
                            authority_class: AuthorityClass::GovernedSource,
                            provenance: vec![format!("file:{}", anchor.path)],
                            provenance_class: "staged_source_anchor".to_string(),
                            freshness: "source_attested_current".to_string(),
                            source_hash: anchor.file_sha256,
                            timestamp: None,
                            event_seq: None,
                            source_observation: source_obs,
                            selection_reasons: vec![format!("dependent_stage:{}", stage.stage_id)],
                            supersedes_id: None,
                            edge_provenance: None,
                        },
                        1,
                    ));
                }
            }
        }
        (EvidenceTarget::Relationship, StageBindField::ClaimIds | StageBindField::SeedIds) => {
            let Some(conn) = conn_opt else {
                return Ok(());
            };
            let Some(rel_kind) = stage.relation_kind.as_deref() else {
                return Ok(());
            };
            let Some(desc) = lookup_relation_descriptor(rel_kind) else {
                return Ok(());
            };
            let write_attestations = read_write_attestations_readonly(conn);
            let mut bound_ids = BTreeSet::new();
            for rec in prior_records {
                let raw_id = rec
                    .id
                    .strip_prefix("federation:")
                    .unwrap_or(rec.id.as_str());
                bound_ids.insert(raw_id.to_string());
            }
            for seed in bound_ids.into_iter().take(stage.limit) {
                let fake_rel = RelationshipTraversalSpec {
                    relation_kind: rel_kind.to_string(),
                    from_entity_kind: Some(desc.from_entity),
                    to_entity_kind: Some(desc.to_entity),
                    edge_types: vec![],
                    direction: TraversalDirection::Outbound,
                    seed_ids: vec![seed.clone()],
                    seed_entity_kind: Some(desc.from_entity),
                    max_depth: 1,
                    max_nodes: stage.limit.min(HARD_MAX_NODES),
                    max_edges: stage.limit.min(HARD_MAX_EDGES),
                };
                for (nid, nkind, etype) in fetch_neighbors_readonly(conn, desc, &fake_rel, &seed)? {
                    let ep = EdgeProvenance {
                        relation_kind: desc.id.to_string(),
                        relationship_basis: desc.relationship_basis,
                        edge_type: etype,
                        from_id: seed.clone(),
                        to_id: nid.clone(),
                        direction: TraversalDirection::Outbound,
                        depth: 1,
                    };
                    if let LoadedNodeOutcome::Authorized(mut rec) = load_authorized_entity(
                        conn,
                        repo_root,
                        nkind,
                        &nid,
                        plan,
                        authorized_scopes,
                        revoked_set,
                        reference_ts,
                        Some(ep),
                        &write_attestations,
                    )? {
                        rec.selection_reasons
                            .push(format!("dependent_stage:{}", stage.stage_id));
                        acc.records.push((*rec, 1));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{events, schemas};
    use crate::plugins::{federation, health};
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn init_fixture_repo() -> (tempfile::TempDir, Store) {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join(".decapod/data")).unwrap();
        let data = root.join(".decapod/data");
        crate::db::initialize_knowledge_db(&data).unwrap();
        federation::initialize_federation_db(&data).unwrap();
        health::initialize_health_db(&data).unwrap();
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        events::ensure_tables(&conn).unwrap();
        let store = Store {
            kind: StoreKind::Repo,
            root: data,
        };
        (tmp, store)
    }

    #[test]
    fn admission_rejects_unknown_operators_unbounded_limits_and_mutating_intents() {
        // Unknown field / operator
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "unknown_operator": true
        }))
        .unwrap_err();
        assert!(err.to_string().contains("EVIDENCE_QUERY_PLAN_REJECTED"));

        // Raw SQL escape hatch in key
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "raw_sql": "SELECT * FROM tasks"
        }))
        .unwrap_err();
        assert!(err.to_string().contains("FORBIDDEN_OPERATOR_OR_INTENT"));

        // SQL escape hatch inside topic value
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "topic": "architecture; DROP TABLE knowledge;--"
        }))
        .unwrap_err();
        assert!(err.to_string().contains("QUERY_ESCAPE_HATCH_REJECTED"));

        // Unbounded limit
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "limit": 999
        }))
        .unwrap_err();
        assert!(err.to_string().contains("UNBOUNDED_LIMIT"));

        // Unauthorized scope (user / private / traversal)
        for bad_scope in ["user", "private", "path:../secret", "path:.env"] {
            let err = admit_evidence_query_plan_value(&json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "scope": bad_scope
            }))
            .unwrap_err();
            assert!(
                err.to_string().contains("EVIDENCE_QUERY_PLAN_REJECTED"),
                "expected rejection for scope {bad_scope}, got {err}"
            );
        }

        // Malformed time interval (start > end)
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "time_interval": {
                "start": "2026-12-10T12:00:00Z",
                "end": "2026-12-09T12:00:00Z"
            }
        }))
        .unwrap_err();
        assert!(err.to_string().contains("INVALID_TIME_INTERVAL"));

        // Unknown relation kind
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "relationship",
            "relationship": {
                "relation_kind": "fabricated_edge",
                "seed_ids": ["n1"]
            }
        }))
        .unwrap_err();
        assert!(err.to_string().contains("UNKNOWN_RELATION_KIND"));

        // Endpoint type mismatch
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "relationship",
            "relationship": {
                "relation_kind": "knowledge_claim_advisory_link",
                "from_entity_kind": "task",
                "seed_ids": ["k1"]
            }
        }))
        .unwrap_err();
        assert!(err.to_string().contains("ENDPOINT_TYPE_MISMATCH"));

        // Mutating intent key
        let err = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "approve": true
        }))
        .unwrap_err();
        assert!(err.to_string().contains("FORBIDDEN_OPERATOR_OR_INTENT"));
    }

    #[test]
    fn deterministic_execution_replay_and_cursor_pinning() {
        let (tmp, store) = init_fixture_repo();
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
        for (id, title, content, ts) in [
            (
                "k_alpha",
                "Retrieval architecture rule",
                "Deterministic retrieval uses bounded plans",
                "2026-12-08T10:00:00Z",
            ),
            (
                "k_beta",
                "Retrieval replay rule",
                "Deterministic replay pins snapshot revision",
                "2026-12-09T10:00:00Z",
            ),
            (
                "k_gamma",
                "Retrieval cursor rule",
                "Deterministic cursor binds plan digest",
                "2026-12-10T10:00:00Z",
            ),
        ] {
            conn.execute(
                "INSERT INTO knowledge(id, title, content, provenance, created_at, updated_at, dir_path, scope, status)
                 VALUES(?1, ?2, ?3, 'cmd:fixture', ?4, ?4, '', 'repo', 'active')",
                params![id, title, content, ts],
            )
            .unwrap();
        }
        drop(conn);

        let plan_json = json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "scope": "repo",
            "topic": "retrieval",
            "order_by": "canonical_id_asc",
            "limit": 2,
            "as_of": "2026-12-11T00:00:00Z"
        });

        let r1 = evaluate_evidence_query_value(&store, tmp.path(), &plan_json).unwrap();
        let r2 = evaluate_evidence_query_value(&store, tmp.path(), &plan_json).unwrap();
        assert_eq!(r1.status, EvidenceQueryStatus::Ok);
        assert_eq!(r1.plan_digest, r2.plan_digest);
        assert_eq!(r1.snapshot_revision, r2.snapshot_revision);
        assert_eq!(r1.result_digest, r2.result_digest);
        assert_eq!(
            serde_json::to_vec(&r1).unwrap(),
            serde_json::to_vec(&r2).unwrap(),
            "replaying the same admitted plan on the same snapshot must be byte-identical"
        );
        assert_eq!(r1.results.len(), 2);
        assert_eq!(r1.results[0].id, "k_alpha");
        assert_eq!(r1.results[1].id, "k_beta");
        assert!(r1.coverage.truncated);
        assert!(
            r1.coverage
                .truncation_reasons
                .contains(&"page_limit_reached".to_string())
        );

        // Page 2 using returned cursor
        let cursor = r1.next_cursor.clone().expect("next_cursor expected");
        let page2_json = json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "scope": "repo",
            "topic": "retrieval",
            "order_by": "canonical_id_asc",
            "limit": 2,
            "as_of": "2026-12-11T00:00:00Z",
            "cursor": cursor
        });
        let p2 = evaluate_evidence_query_value(&store, tmp.path(), &page2_json).unwrap();
        assert_eq!(p2.status, EvidenceQueryStatus::Ok);
        assert_eq!(p2.results.len(), 1);
        assert_eq!(p2.results[0].id, "k_gamma");
        assert!(p2.next_cursor.is_none());

        // Replay with pinned snapshot succeeds before mutation, fails closed after mutation
        let pinned_json = json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "scope": "repo",
            "topic": "retrieval",
            "as_of": "2026-12-11T00:00:00Z",
            "pinned_snapshot": {
                "snapshot_revision_digest": r1.snapshot_revision.snapshot_revision_digest,
                "max_event_seq": r1.snapshot_revision.max_event_seq
            }
        });
        let ok_pinned = evaluate_evidence_query_value(&store, tmp.path(), &pinned_json).unwrap();
        assert_eq!(ok_pinned.status, EvidenceQueryStatus::Ok);

        // Mutate events table to advance max_event_seq
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
        events::append_on_conn(
            &conn,
            events::KNOWLEDGE,
            &json!({
                "event_id": "ev-bump-1",
                "event_type": "knowledge.add",
                "ts": "2026-12-11T00:00:01Z",
                "actor": "tester",
                "payload": {}
            }),
        )
        .unwrap();
        drop(conn);

        let stale = evaluate_evidence_query_value(&store, tmp.path(), &pinned_json).unwrap();
        assert_eq!(stale.status, EvidenceQueryStatus::ProjectionStale);
        assert!(stale.results.is_empty());
        assert!(
            stale
                .dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "revision_mismatch")
        );
    }

    #[test]
    fn reachable_out_of_scope_node_is_denied_and_cycles_terminate_cleanly() {
        let (tmp, store) = init_fixture_repo();
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();

        // Seed authorized repo node -> authorized repo neighbor (cycle back) AND -> unauthorized task-scoped neighbor
        conn.execute(
            "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
             VALUES('node_a', 'decision', 'active', 'notable', 'human_confirmed', 'Public Decision A', 'Authorized decision body', 'repo', '', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'tester')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
             VALUES('node_b', 'lesson', 'active', 'notable', 'agent_inferred', 'Public Lesson B', 'Authorized lesson body', 'repo', '', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'tester')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
             VALUES('node_secret_scope', 'decision', 'active', 'critical', 'human_confirmed', 'Cross-Scope Restricted', 'Must never leak via reachability', 'task:other_private_task', '', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'tester')",
            [],
        )
        .unwrap();

        // Edges: node_a -> node_b, node_b -> node_a (cycle), node_a -> node_secret_scope, node_a -> node_missing
        for (eid, src, dst) in [
            ("e1", "node_a", "node_b"),
            ("e2", "node_b", "node_a"),
            ("e3", "node_a", "node_secret_scope"),
            ("e4", "node_a", "node_missing"),
        ] {
            conn.execute(
                "INSERT INTO node_edges(id, source_id, target_id, edge_type, metadata, created_at, actor)
                 VALUES(?1, ?2, ?3, 'relates_to', '{}', '2026-12-08T00:00:00Z', 'tester')",
                params![eid, src, dst],
            )
            .unwrap();
        }
        drop(conn);

        let plan = json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "relationship",
            "scope": "repo",
            "as_of": "2026-12-11T00:00:00Z",
            "relationship": {
                "relation_kind": "federation_node_edge_advisory",
                "from_entity_kind": "federation_node",
                "to_entity_kind": "federation_node",
                "direction": "outbound",
                "seed_ids": ["node_a"],
                "seed_entity_kind": "federation_node",
                "max_depth": 2,
                "max_nodes": 16,
                "max_edges": 32
            }
        });

        let res = evaluate_evidence_query_value(&store, tmp.path(), &plan).unwrap();
        assert_eq!(res.status, EvidenceQueryStatus::Ok);
        let ids: Vec<&str> = res.results.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"federation:node_a"));
        assert!(ids.contains(&"federation:node_b"));
        assert!(
            !ids.contains(&"federation:node_secret_scope"),
            "cross-scope reachable node MUST NOT be authorized or returned"
        );
        assert!(
            res.dispositions
                .denied
                .iter()
                .any(|d| d.code == "scope_denied"),
            "denied cross-scope reachable node must be disclosed safely"
        );
        assert!(
            res.dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "missing_endpoint" && u.reference == "node_missing"),
            "missing endpoint must be disclosed explicitly"
        );
        assert!(res.coverage.cycles_detected >= 1, "cycle must be detected");
        assert!(
            !res.coverage.complete,
            "partial coverage with denied/unresolved nodes must report complete=false"
        );
    }

    #[test]
    fn time_interval_and_authority_class_filtering_preserves_provenance() {
        let (tmp, store) = init_fixture_repo();
        fs::write(tmp.path().join("DESIGN.md"), "canonical design bytes").unwrap();
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();

        conn.execute(
            "INSERT INTO knowledge(id, title, content, provenance, created_at, updated_at, dir_path, scope, status)
             VALUES('k_old', 'Old Note', 'Outside time window', 'file:DESIGN.md', '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z', '', 'repo', 'active')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO knowledge(id, title, content, provenance, created_at, updated_at, dir_path, scope, status)
             VALUES('k_in', 'Current Note', 'Inside time window', 'file:DESIGN.md', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '', 'repo', 'active')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO claims(id, subject, kind, provenance, created_at)
             VALUES('c_1', 'Claim inside window', 'assertion', 'file:DESIGN.md', '2026-12-09T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds)
             VALUES('pe_1', 'c_1', '2026-12-09T01:00:00Z', 'cargo_test', 'passed', 300)",
            [],
        )
        .unwrap();
        drop(conn);

        let plan = json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "scope": "repo",
            "authority_classes": ["advisory_knowledge", "proof_evidence"],
            "time_interval": {
                "start": "2026-12-01T00:00:00Z",
                "end": "2026-12-10T23:59:59Z"
            },
            "as_of": "2026-12-11T00:00:00Z"
        });

        let res = evaluate_evidence_query_value(&store, tmp.path(), &plan).unwrap();
        assert_eq!(res.status, EvidenceQueryStatus::Ok);
        assert!(!res.authoritative);
        assert!(res.read_only);
        let ids: Vec<&str> = res.results.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["k_in", "pe_1"]);
        assert_eq!(
            res.results[0].authority_class,
            AuthorityClass::AdvisoryKnowledge
        );
        assert_eq!(res.results[0].provenance, vec!["file:DESIGN.md"]);
        assert!(
            res.results[0]
                .source_observation
                .get("file:DESIGN.md")
                .is_some_and(|sha| sha.starts_with("sha256:"))
        );
        assert_eq!(
            res.results[1].authority_class,
            AuthorityClass::ProofEvidence
        );
        assert_eq!(res.results[1].provenance, vec!["claim:c_1"]);
    }

    #[test]
    fn controlled_vocabulary_ambiguous_identity_revoked_grant_and_cross_repo_controls() {
        let (tmp, store) = init_fixture_repo();
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();

        // Insert identical ID in both `knowledge` and `nodes` to test ambiguous_identity detection.
        conn.execute(
            "INSERT INTO knowledge(id, title, content, provenance, created_at, updated_at, dir_path, scope, status)
             VALUES('shared_01', 'Knowledge Shared', 'Retrieval architecture body', 'cmd:fixture', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '', 'repo', 'active')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
             VALUES('shared_01', 'decision', 'active', 'notable', 'human_confirmed', 'Node Shared', 'Decision graph body', 'repo', '', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '', 'actor_revoked')",
            [],
        )
        .unwrap();
        drop(conn);

        // 1. Ambiguous alias returns Ambiguous status without silently merging.
        let ambig_sym = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "symbol_codes": ["ambiguous:scope"],
                "as_of": "2026-12-11T00:00:00Z"
            }),
        )
        .unwrap();
        assert_eq!(ambig_sym.status, EvidenceQueryStatus::Ambiguous);
        assert!(
            ambig_sym
                .dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "ambiguous_symbol_code")
        );

        // 2. Unknown symbol code returns NoMatch with inspectable unknown_symbol_code.
        let unk_sym = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "symbol_codes": ["topic:nonexistent_code"],
                "as_of": "2026-12-11T00:00:00Z"
            }),
        )
        .unwrap();
        assert_eq!(unk_sym.status, EvidenceQueryStatus::NoMatch);
        assert!(
            unk_sym
                .dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "unknown_symbol_code")
        );

        // 3. Ambiguous seed identity across namespaces when seed_entity_kind omitted.
        let ambig_id = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "relationship",
                "as_of": "2026-12-11T00:00:00Z",
                "relationship": {
                    "relation_kind": "federation_node_edge_advisory",
                    "direction": "outbound",
                    "seed_ids": ["shared_01"]
                }
            }),
        )
        .unwrap();
        assert_eq!(ambig_id.status, EvidenceQueryStatus::Ambiguous);
        assert!(
            ambig_id
                .dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "ambiguous_identity" && u.reference == "shared_01")
        );

        // 4. Revoked grant excludes matching actor/record with redacted disposition.
        let revoked = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "relationship",
                "as_of": "2026-12-11T00:00:00Z",
                "revoked_grants": ["actor:actor_revoked"],
                "relationship": {
                    "relation_kind": "federation_node_edge_advisory",
                    "direction": "none",
                    "seed_ids": ["shared_01"],
                    "seed_entity_kind": "federation_node"
                }
            }),
        )
        .unwrap();
        assert_eq!(revoked.status, EvidenceQueryStatus::Denied);
        assert!(revoked.results.is_empty());
        assert!(
            revoked
                .dispositions
                .denied
                .iter()
                .any(|d| d.code == "revoked_grant")
        );

        // 5. Cross-repo expected_repo_id mismatch fails closed with Denied.
        let cross_repo = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "expected_repo_id": "repo_0000000000000000",
                "as_of": "2026-12-11T00:00:00Z"
            }),
        )
        .unwrap();
        assert_eq!(cross_repo.status, EvidenceQueryStatus::Denied);
        assert!(
            cross_repo
                .dispositions
                .denied
                .iter()
                .any(|d| d.code == "cross_repo_denied")
        );

        // 6. Private store excluded fail-closed.
        let user_store = Store {
            kind: StoreKind::User,
            root: store.root.clone(),
        };
        let priv_res = evaluate_evidence_query_value(
            &user_store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "as_of": "2026-12-11T00:00:00Z"
            }),
        )
        .unwrap();
        assert_eq!(priv_res.status, EvidenceQueryStatus::Denied);
        assert!(
            priv_res
                .dispositions
                .denied
                .iter()
                .any(|d| d.code == "private_store_excluded")
        );
    }

    #[test]
    fn source_target_dependent_stages_and_cursor_mismatch_handling() {
        let (tmp, store) = init_fixture_repo();
        fs::write(
            tmp.path().join("GUIDE.md"),
            "# Retrieval Guide\nTyped evidence plans preserve provenance.\n",
        )
        .unwrap();
        let conn = Connection::open(store.root.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute(
            "INSERT INTO knowledge(id, title, content, provenance, created_at, updated_at, dir_path, scope, status)
             VALUES('k_guide', 'Guide Reference', 'Points to GUIDE.md', 'file:GUIDE.md', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z', '', 'repo', 'active')",
            [],
        )
        .unwrap();
        drop(conn);

        // Valid dependent stage: knowledge -> source_paths
        let staged = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "knowledge",
                "scope": "repo",
                "as_of": "2026-12-11T00:00:00Z",
                "stages": [{
                    "stage_id": "stage_sources",
                    "depends_on_stage": "root",
                    "target": "source",
                    "bind_field": "source_paths",
                    "limit": 4
                }]
            }),
        )
        .unwrap();
        assert_eq!(staged.status, EvidenceQueryStatus::Ok);
        let ids: Vec<&str> = staged.results.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"k_guide"));
        assert!(ids.contains(&"source:GUIDE.md"));

        // Invalid forward stage reference rejected fail-closed before execution
        let bad_stage = admit_evidence_query_plan_value(&json!({
            "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
            "target": "knowledge",
            "stages": [{
                "stage_id": "s1",
                "depends_on_stage": "s2",
                "target": "source",
                "bind_field": "source_paths"
            }]
        }))
        .unwrap_err();
        assert!(bad_stage.to_string().contains("INVALID_STAGE_REFERENCE"));

        // Forged/mismatched cursor fails closed with ProjectionStale
        let bad_cursor = evaluate_evidence_query_value(
            &store,
            tmp.path(),
            &json!({
                "schema_version": EVIDENCE_QUERY_PLAN_SCHEMA_VERSION,
                "target": "source",
                "scope": "path:GUIDE.md",
                "entity_kinds": ["source_file"],
                "as_of": "2026-12-11T00:00:00Z",
                "cursor": {
                    "plan_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                    "snapshot_revision_digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
                    "offset": 1,
                    "has_more": true
                }
            }),
        )
        .unwrap();
        assert_eq!(bad_cursor.status, EvidenceQueryStatus::ProjectionStale);
        assert!(
            bad_cursor
                .dispositions
                .unresolved
                .iter()
                .any(|u| u.code == "cursor_mismatch")
        );
    }
}
