//! Decapod RPC Interface
//!
//! This module implements Decapod's agent-native structured RPC interface.
//! Agents communicate with Decapod via structured JSON messages over stdin/stdout.
//!
//! # Standard Response Envelope
//!
//! Every RPC response returns:
//! - `receipt`: What happened, hashes, touched paths, governing anchors
//! - `context_capsule`: Minimal relevant spec/arch/security/standards slices
//! - `allowed_next_ops`: Contract for what to do next
//! - `blocked_by`: Missing answers/proofs

use crate::core::container_runtime;
use crate::core::docs::{DocFragment, Mandate};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::HashMap;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OrientationPacket {
    pub user_goal: String,
    pub task_id: Option<String>,
    pub governed_plan: GovernedPlanContext,
    pub constraints: Vec<String>,
    pub allowed_scope: Vec<String>,
    pub forbidden_scope: Vec<String>,
    pub relevant_areas: Vec<String>,
    pub proof_required: Vec<String>,
    pub known_unknowns: Vec<String>,
    pub decision_gates: Vec<DecisionGate>,
    pub next_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection: Option<crate::core::mentor::reflection::Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_request: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_duties: Vec<crate::core::professional_defaults::DerivedProfessionalDuty>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty_summary: Option<crate::core::professional_defaults::DutyCompactSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_endpoint: Option<crate::core::professional_defaults::ResolvedDeliveryContract>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<crate::core::action_admission::SecurityOrientationSummary>,
    #[cfg(feature = "legacy-bundled-plugins")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge: Option<crate::plugins::ambient_learning::AmbientKnowledgePacket>,
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge: Option<serde_json::Value>,
}

/// The plan context agents must see before selecting an implementation path.
///
/// The plan is the durable sketchpad for ideation and human-intent convergence:
/// early inference reports its intent, state, task binding, open questions, and
/// proof hooks. Plan mutation remains an explicit `decapod govern plan`
/// operation so agents cannot silently rewrite the human-facing contract.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct GovernedPlanContext {
    pub status: String,
    pub path: String,
    pub title: Option<String>,
    pub intent: Option<String>,
    pub state: Option<String>,
    pub todo_ids: Vec<String>,
    pub proof_hooks: Vec<String>,
    pub unresolved_items: Vec<String>,
    pub forbidden_paths: Vec<String>,
    pub file_touch_budget: Option<usize>,
    pub task_binding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_readiness: Option<crate::plan_governance::InstructionReadiness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_lineage: Option<crate::core::custody::InstructionLineage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_request: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_duties: Vec<crate::core::professional_defaults::DerivedProfessionalDuty>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty_summary: Option<crate::core::professional_defaults::DutyCompactSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_endpoint: Option<crate::core::professional_defaults::ResolvedDeliveryContract>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DecisionGate {
    pub decision: String,
    pub rationale: String,
    pub options: Vec<DecisionOption>,
    pub recommendation: String,
    pub validation_proof: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DecisionOption {
    pub label: String,
    pub impact: String,
}

/// Architectural inference pressure. A keyword never establishes missing human
/// authority; the existing reflection protocol evaluates real dependencies.
pub fn architectural_alignment_required(goal: &str) -> bool {
    let goal = goal.to_lowercase();
    ["refactor", "architecture", "interface"]
        .iter()
        .any(|term| goal.contains(term))
}

/// Standard RPC request envelope
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RpcRequest {
    /// Operation to perform
    pub op: String,
    /// Operation parameters
    #[serde(default)]
    pub params: serde_json::Value,
    /// Request ID for correlation
    #[serde(default = "default_request_id")]
    pub id: String,
    /// Session token (optional, can use env var)
    #[serde(default)]
    pub session: Option<String>,
}

// --- Typed RPC Parameters and Results ---

// Agent Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentInitParams {}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentInitResult {
    pub environment_context: EnvironmentContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconciliation: Option<crate::core::init_reconciliation::ReconciliationReport>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EnvironmentContext {
    pub repo_root: String,
    pub workspace_path: String,
    pub tool_summary: ToolSummary,
    pub done_means: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ToolSummary {
    pub docker_available: bool,
    pub in_container: bool,
}

// Workspace Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceStatusParams {}

/// Exclusive claims use the authenticated RPC actor.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TodoClaimParams {
    pub id: String,
    pub lease_seconds: Option<u64>,
    pub intent_anchor: Option<String>,
}

/// Add a task over RPC under explicit caller directory and actor scope.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TodoAddParams {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_todo_priority")]
    pub priority: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default, rename = "ref")]
    pub ref_id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub depends_on: String,
    #[serde(default)]
    pub blocks: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub one_shot: i32,
    #[serde(default)]
    pub external_intent_uri: Option<String>,
    #[serde(default)]
    pub sync_policy: Option<String>,
}

/// Fail-closed intent intake (`decapod.intent.intake.v1`) with optional bound task creation (#2464).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentIntakeParams {
    pub external_intent_uri: String,
    pub prompt_text: String,
    #[serde(default)]
    pub submitted_by_principal: Option<String>,
    #[serde(default)]
    pub sync_policy: Option<String>,
    #[serde(default)]
    pub create_task: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_todo_priority")]
    pub priority: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub dir: Option<String>,
}

fn default_todo_priority() -> String {
    "medium".to_string()
}

/// Complete a task over RPC under explicit caller actor scope.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TodoDoneParams {
    pub id: String,
    #[serde(default)]
    pub validated: bool,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub artifact: Vec<String>,
    /// Optional expected authoritative task revision for conditional CAS (#2126).
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

/// Read-only task listing over RPC.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TodoListParams {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tags: Option<String>,
    #[serde(default)]
    pub title_search: Option<String>,
    #[serde(default)]
    pub dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceStatusResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_isolation: Option<crate::core::workspace::RootIsolation>,
    pub git_branch: String,
    pub git_is_protected: bool,
    pub in_container: bool,
    pub can_work: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceEnsureParams {
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceEnsureResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_isolation: Option<crate::core::workspace::RootIsolation>,
    pub branch: String,
    pub worktree_path: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceAttachParams {
    pub task_id: String,
    #[serde(default)]
    pub external_ref: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDetachParams {}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePublishParams {
    pub title: Option<String>,
    pub description: Option<String>,
    pub snapshot_resume: Option<std::path::PathBuf>,
    pub provider_artifacts: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspacePublishResult {
    pub branch: String,
    pub commit_hash: String,
    pub remote_url: String,
    pub pr_url: Option<String>,
    #[serde(default)]
    pub delivery_tier: crate::core::workspace::DeliveryTier,
    #[serde(default)]
    pub remote_verified: bool,
    #[serde(default)]
    pub git_published: bool,
    #[serde(default)]
    pub forge_admitted: bool,
    #[serde(default)]
    pub pr_verified: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

// Context Subsystem
/// Explicit projection tier for `context.resolve` (#2274).
///
/// Context tiers are bounded projections of the same semantic contract, never
/// different governance realities: `Minimal` trims redundant copies and verbose
/// spec prose for constrained/small-window models while retaining accepted
/// intent, obligations, authority, custody/scope, proof hooks, and drill-down
/// pointers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextProjectionTier {
    Minimal,
    #[default]
    Standard,
    Full,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextResolveParams {
    #[serde(default)]
    pub task_id: Option<String>,
    pub op: Option<String>,
    pub touched_paths: Option<Vec<String>>,
    pub intent_tags: Option<Vec<String>>,
    pub query: Option<String>,
    pub limit: Option<usize>,
    /// Optional point-in-time evaluation instant (`<epoch>Z` or RFC3339 with
    /// explicit offset) separating "what was accepted at that time?" from
    /// "what is authorized now?" (#2051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_plan: Option<serde_json::Value>,
    /// Optional bounded zero-write inquisition queries evaluated and embedded in the context result (#2447).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inquisition_queries: Option<Vec<crate::core::inquisition::InquisitionQuerySpec>>,
    #[serde(default)]
    pub tier: Option<ContextProjectionTier>,
    #[serde(default)]
    pub host_administered_duties: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextResolveResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<ContextProjectionTier>,
    pub governed_plan: GovernedPlanContext,
    #[serde(default)]
    pub knowledge: crate::plugins::knowledge::KnowledgeContext,
    pub fragments: Vec<DocFragment>,
    pub scoped_fragments: Vec<DocFragment>,
    pub local_project_specs: LocalProjectSpecs,
    pub resolved_authority: Vec<crate::core::assets::ResolvedOverrideEvidence>,
    #[serde(default)]
    pub selection: crate::core::docs::ContextSelection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_query: Option<crate::core::evidence_query::EvidenceQueryResult>,
    /// Optional bounded zero-write inquisition envelopes embedded when `inquisition_queries` is requested (#2447).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inquisition_results: Vec<crate::core::inquisition::InquisitionEnvelope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted_sections: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drill_down_ops: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_administered_duties: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LocalProjectSpecs {
    pub canonical_paths: Vec<String>,
    pub constitution_refs: Vec<String>,
    pub intent: Option<String>,
    pub architecture: Option<String>,
    pub interfaces: Option<String>,
    pub validation: Option<String>,
    pub update_guidance: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextCapsuleQueryParams {
    pub topic: String,
    pub scope: String,
    pub task_id: Option<String>,
    pub workunit_id: Option<String>,
    pub limit: Option<usize>,
    pub risk_tier: Option<String>,
    pub write: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextBundleExportParams {
    pub topic: String,
    pub scope: String,
    pub task_id: Option<String>,
    pub workunit_id: Option<String>,
    pub limit: Option<usize>,
    pub risk_tier: Option<String>,
    pub uncertainty: Option<Vec<String>>,
    pub constraints: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextBundleImportParams {
    pub path: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextBindingsParams {}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionGetParams {
    pub section: String,
    pub subsection: Option<String>,
    #[serde(default)]
    pub resolved: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionGetResult {
    pub section: String,
    pub title: String,
    pub category: String,
    pub dependencies: Vec<String>,
    pub content: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
}

/// Request accepted by `constitution.overlay.status`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConstitutionOverlayStatusParams {}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionOverlayStatusResult {
    pub overlay: crate::core::org_overlay::OrganizationOverlayStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionLinksQueryParams {
    pub section: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionLinksQueryResult {
    pub section: String,
    pub references: Vec<String>,
    pub referenced_by: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionLinksNavigateParams {
    pub start_section: String,
    pub intent: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionLinksNavigateResult {
    pub path: Vec<String>,
    pub recommended_sections: Vec<String>,
}

// Specs Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SpecsRefreshParams {}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SpecsRefreshResult {
    pub manifest_path: String,
    pub repo_signal_fingerprint: String,
    pub refreshed_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PolicyGrantExplainParams {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_units: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_prestate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_id: Option<String>,
}

/// Parameters for read-only `recovery.plan` compound-refusal solver (`#2011`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryPlanParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<crate::core::recovery_plan::RecoveryBinding>,
    #[serde(default)]
    pub predicates: Vec<crate::core::recovery_plan::BlockingPredicate>,
    #[serde(default)]
    pub candidates: Vec<crate::core::recovery_plan::RecoveryCandidateOp>,
    #[serde(default)]
    pub symptoms: Vec<crate::core::recovery_plan::RefusalSymptom>,
}

/// Parameters for read-only `counterexample.evaluate` verification consumer (`#2010`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CounterexampleEvaluateParams {
    pub artifact: crate::core::counterexample::CounterexampleArtifact,
    pub expected: crate::core::counterexample::ExpectedCounterexampleContext,
    #[serde(default = "default_counterexample_policy_mode")]
    pub policy_mode: crate::core::counterexample::PolicyEnforcementMode,
    #[serde(default)]
    pub include_sarif: bool,
}

/// Parameters for offline `verify.lane.capabilities` discovery (`#2380`).
#[cfg_attr(test, derive(Debug, Serialize))]
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VerifyLaneCapabilitiesParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<crate::core::deterministic_verification::VerificationLaneConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_platform: Option<String>,
}

/// Parameters for bounded `verify.lane.run` adjudication and canonical persistence (`#2380`).
#[cfg_attr(test, derive(Debug, Serialize))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyLaneRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<crate::core::deterministic_verification::VerificationLaneConfig>,
    pub obligation: crate::core::deterministic_verification::VerificationObligation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<crate::core::deterministic_verification::VerificationRunnerObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_input: Option<crate::core::deterministic_verification::ProviderRunInput>,
    #[serde(default = "default_verify_lane_persist")]
    pub persist: bool,
}

fn default_verify_lane_persist() -> bool {
    true
}

/// Parameters for read-only `verify.lane.inspect` canonical evidence inspection (`#2380`).
#[cfg_attr(test, derive(Debug, Serialize))]
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VerifyLaneInspectParams {
    #[serde(default)]
    pub filter: crate::core::deterministic_verification::VerificationInspectFilter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_context:
        Option<crate::core::deterministic_verification::CurrentVerificationContext>,
}

/// Parameters for read-only `verify.lane.replay` deterministic replay verification (`#2380`).
#[cfg_attr(test, derive(Debug, Serialize))]
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyLaneReplayParams {
    pub evidence_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_observation:
        Option<crate::core::deterministic_verification::VerificationRunnerObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_context:
        Option<crate::core::deterministic_verification::CurrentVerificationContext>,
}

/// Parameters for zero-write pre-merge counterfactual simulation (`inquisition.simulate`, `#2460`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InquisitionSimulateParams {
    #[serde(default)]
    pub request: crate::core::counterfactual_sim::SimulationRequest,
    #[serde(default)]
    pub scan_workspace: bool,
}

/// Parameters for policy-bounded autonomous maintenance evaluation (`maintenance.evaluate`, `#2461`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaintenanceEvaluateParams {
    pub contract: crate::core::maintenance_program::MaintenanceProgramContract,
    pub state: crate::core::maintenance_program::MaintenanceExecutionState,
    pub candidate: crate::core::maintenance_program::MaintenanceCandidateProposal,
}

/// Parameters for formal verification proof-artifact evaluation (`verify.lane.formal`, `#2462`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyLaneFormalParams {
    pub artifact: crate::core::formal_proof::FormalProofArtifact,
    pub context: crate::core::formal_proof::FormalVerificationContext,
}

/// Parameters for offline federated PQ attestation & archival seal verification (`attest.verify_upstream`, `#2463`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttestVerifyUpstreamParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<crate::core::pq_archival_seal::FederatedAttestationEnvelope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archival_seal: Option<crate::core::pq_archival_seal::ArchivalCustodySeal>,
    #[serde(default)]
    pub policy: crate::core::pq_archival_seal::OfflineTrustPolicy,
}

/// Parameters for read-only, session-free `auth.status` inspection (`#2483`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthStatusParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_epoch: Option<i64>,
}

/// Parameters for read-only, session-free `auth.whoami` principal inspection (`#2483`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthWhoamiParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_epoch: Option<i64>,
}

/// Parameters for read-only, session-free `config.effective` inspection (`#2483`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigEffectiveParams {
    #[serde(default)]
    pub offline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_epoch: Option<i64>,
}

/// Parameters for `config.external` (#2602).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigExternalParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default)]
    pub include_values: bool,
    #[serde(default)]
    pub redact_sensitive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

/// Parameters for `config.preservation` (#2601).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigPreservationParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

/// Parameters for `upgrade.plan` (#2601).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradePlanParams {
    pub base: String,
    pub upstream: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// Parameters for `upgrade.verify` (#2601).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradeVerifyParams {
    pub base: String,
    pub upstream: String,
    pub candidate: String,
}

/// Parameters for `upgrade.apply` (#2601).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradeApplyParams {
    pub base: String,
    pub upstream: String,
    pub candidate: String,
}

/// Parameters for harness-independent pre-action admission (`action.admit`, `#2031`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionAdmitParams {
    pub request: crate::core::action_admission::ActionAdmissionRequest,
    /// Optional caller-supplied policy for explicit simulated/dry-run evaluation only.
    /// Omit to run authoritative kernel-derived policy, custody, and durable replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::core::action_admission::BoundaryPolicy>,
    #[serde(default)]
    pub nonce_ledger: crate::core::action_admission::NonceReplayLedger,
    /// Claimed task ID used by the kernel to derive live lease custody from `decapod.db::tasks`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// When true, supplying an untrusted caller `policy` fails closed immediately.
    #[serde(default)]
    pub require_authoritative: bool,
}

/// Parameters for kernel-witnessed confined execution (`action.execute_confined`, `#2031`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionExecuteConfinedParams {
    pub request: crate::core::action_admission::ActionAdmissionRequest,
    pub execution_spec: crate::core::action_admission::ConfinedExecutionSpec,
    /// Claimed task ID used by the kernel to re-verify live custody before launching execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// OCI image reference required when executing a WorkspaceWriteFile under oci_container_mediated_wrapper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oci_image: Option<String>,
}

/// Parameters for post-action effect reconciliation (`action.reconcile`, `#2031`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionReconcileParams {
    pub request: crate::core::action_admission::ActionAdmissionRequest,
    /// Optional caller-supplied policy for explicit simulated evaluation only.
    /// Caller-supplied policy/observation can never produce `governed_ready = true` over RPC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::core::action_admission::BoundaryPolicy>,
    pub observation: crate::core::action_admission::ActionEffectObservation,
    /// Claimed task ID used by the kernel to re-verify live custody at reconciliation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Optional independently verified OCI container boundary evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oci_boundary_evidence: Option<crate::core::action_admission::OciBoundaryEvidence>,
}

/// Parameters for read-only host enforcement conformance matrix (`action.matrix`, `#2031`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionMatrixParams {}

/// Parameters for read-only security boundary orientation and witness status (`action.status`, `#2145`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionStatusParams {
    /// Optional claimed task ID for custody, flow taint, and witness binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

/// Parameters for read-only four-question Intent · Custody · Trajectory · Proof audit (`action.audit`, `#2047`, `#2145`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionAuditParams {
    /// Optional claimed task ID for audit binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

/// Parameters for `secret.ref.list` (`#2449`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRefListParams {
    pub registry_path: String,
}

/// Parameters for `secret.ref.inspect` (`#2449`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRefInspectParams {
    pub registry_path: String,
    pub secret_ref_id: String,
}

/// Parameters for `secret.ref.drift` (`#2449`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRefDriftParams {
    pub registry_path: String,
    #[serde(default)]
    pub referenced_ids: Vec<String>,
    #[serde(default)]
    pub observations: Vec<crate::core::secret_registry::TargetSecretObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_epoch: Option<u64>,
}

/// Parameters for `ext.verify` (`#2450`, `#2764`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtVerifyParams {
    pub manifest: crate::core::extension_sdk::ExtensionManifest,
    /// Optional path to artifact bytes (`--artifact` parity in RPC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_path: Option<String>,
    /// Optional lowercase hex-encoded artifact bytes (`--artifact` parity without disk path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_hex: Option<String>,
}

/// Parameters for `ext.lint` (`#2765`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtLintParams {
    pub manifest: crate::core::extension_sdk::ExtensionManifest,
}

/// Parameters for `ext.admit` (`#2764`).
/// Deliberately excludes platform trust root keys; caller/request can never supply trust roots.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtAdmitParams {
    pub manifest: crate::core::extension_sdk::ExtensionManifest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_hex: Option<String>,
    pub target: String,
    #[serde(default = "default_ext_admit_operation")]
    pub operation: crate::core::extension_sdk::marketplace::Operation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_listing: Option<String>,
    #[serde(default)]
    pub listing_revision: u64,
    #[serde(default)]
    pub publisher_id: String,
    #[serde(default = "default_ext_host_api")]
    pub host_api: String,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<crate::core::extension_sdk::marketplace::ProofEnvelope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::core::extension_sdk::marketplace::AdmissionPolicy>,
}

fn default_ext_admit_operation() -> crate::core::extension_sdk::marketplace::Operation {
    crate::core::extension_sdk::marketplace::Operation::Run
}

fn default_ext_host_api() -> String {
    "v1".to_string()
}

/// Parameters for `marketplace.search` (`#2768`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceSearchParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<String>,
    #[serde(default = "default_marketplace_search_limit")]
    pub limit: usize,
}

fn default_marketplace_search_limit() -> usize {
    20
}

/// Parameters for `marketplace.inspect` (`#2768`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceInspectParams {
    pub listing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Parameters for `marketplace.login` (`#2768`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceLoginParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_code: Option<String>,
}

/// Parameters for `marketplace.install`, `marketplace.restore`, `marketplace.update` (`#2768`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceInstallParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Parameters for `marketplace.pin` (`#2768`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplacePinParams {
    pub listing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub unpin: bool,
}

/// Parameters for `marketplace.rollback` and `marketplace.remove` (`#2768`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceListingParams {
    pub listing_id: String,
}

/// Parameters for `machines.status` and `machines.list` (`#2775`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MachinesQueryParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default)]
    pub include_retired: bool,
}

/// Parameters for `machines.retire` (`#2775`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MachinesRetireParams {
    pub machine_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

/// Parameters for `crypto.cbom` (`#2454`).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CryptoCbomParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_files: Option<usize>,
}

/// Parameters for `compliance.check` (`#2454`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceCheckParams {
    pub framework_id: String,
    pub revision_anchor: crate::core::crypto_agility::DualGitCommitAnchor,
    #[serde(default)]
    pub evidence: Vec<crate::core::compliance_pack::ComplianceEvidenceItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiled_at_epoch: Option<u64>,
}

/// Parameters for `compliance.verify_pack` (`#2454`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceVerifyPackParams {
    pub pack: crate::core::compliance_pack::CompliancePack,
}

fn default_counterexample_policy_mode() -> crate::core::counterexample::PolicyEnforcementMode {
    crate::core::counterexample::PolicyEnforcementMode::Informational
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentReconcileParams {
    /// Optional full immutable Git base commit for bounded source/spec impact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IntentReconcileResult {
    pub report: crate::core::intent_reconcile::ReconciliationReport,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionMigrateParams {
    pub target_version: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConstitutionMigrateResult {
    pub from_version: String,
    pub to_version: String,
    pub nodes_migrated: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentRegistryQueryParams {
    pub active_only: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentRegistryQueryResult {
    pub agents: Vec<AgentSessionInfo>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentSessionInfo {
    pub agent_id: String,
    pub provider: String,
    pub session_id: String,
    pub active_task_id: Option<String>,
    pub last_heartbeat: String,
}

// Schema Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SchemaGetParams {
    pub entity: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SchemaGetResult {
    pub schema_version: String,
    pub json_schema: serde_json::Value,
}

/// Read-only repository-local inventory. Resource limits are semantic policy;
/// physical snapshot execution remains owned by Dactyl.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageInventoryParams {
    pub scope: String,
    pub options: crate::core::storage_inventory::InventoryOptions,
}

/// Read-only single-claim health inspection parameters (`health.inspect`, #2194).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthInspectParams {
    pub id: String,
    #[serde(default)]
    pub scope: Option<String>,
}

fn default_health_list_limit() -> usize {
    crate::plugins::health::INSPECTION_DEFAULT_LIMIT
}

/// Read-only bounded claim health list/filter/pagination parameters (`health.list`, #2194).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct HealthListParams {
    pub after: Option<String>,
    pub kind: Option<String>,
    pub state: Option<String>,
    pub subject: Option<String>,
    pub scope: Option<String>,
    #[serde(default = "default_health_list_limit")]
    pub limit: usize,
}

impl Default for HealthListParams {
    fn default() -> Self {
        Self {
            after: None,
            kind: None,
            state: None,
            subject: None,
            scope: None,
            limit: default_health_list_limit(),
        }
    }
}

impl Default for StorageInventoryParams {
    fn default() -> Self {
        Self {
            scope: "repository".into(),
            options: crate::core::storage_inventory::InventoryOptions::default(),
        }
    }
}

/// Parameters for lossless measured datastore compaction (`data.compact`, #1630).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageCompactParams {
    pub dry_run: bool,
    pub reclaim_pages: bool,
}

/// Governed capability discovery for local agent database maintenance (#1568).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseCapabilitiesParams {
    pub probes: Vec<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseMaintainInspectParams {
    pub operation_id: Option<String>,
    pub expected_policy_sha256: Option<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseVerifyParams {
    pub operation_id: Option<String>,
    pub expected_policy_sha256: Option<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseBackupParams {
    pub destination: std::path::PathBuf,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub expected_policy_sha256: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseRecoverParams {
    pub preserve_original_at: std::path::PathBuf,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub expected_policy_sha256: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseLockDiagnoseParams {
    pub timeout_ms: u64,
    pub operation_id: Option<String>,
    pub expected_policy_sha256: Option<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseLockRetryParams {
    pub target: crate::core::db_maintenance::RetryTargetCapability,
    #[serde(default)]
    pub destination: Option<std::path::PathBuf>,
    #[serde(default = "crate::core::db_maintenance::default_retry_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "crate::core::db_maintenance::default_retry_initial_backoff_ms")]
    pub initial_backoff_ms: u64,
    #[serde(default = "crate::core::db_maintenance::default_retry_deadline_ms")]
    pub deadline_ms: u64,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub expected_policy_sha256: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub delegated_grant_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseLockReleaseOwnParams {
    pub operation_id: Option<String>,
    pub expected_policy_sha256: Option<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

fn default_wal_checkpoint_timeout_ms() -> u64 {
    500
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseWalCheckpointParams {
    #[serde(default = "default_wal_checkpoint_timeout_ms")]
    pub timeout_ms: u64,
    pub operation_id: Option<String>,
    pub expected_policy_sha256: Option<String>,
    pub actor: Option<String>,
    pub delegated_grant_id: Option<String>,
}

impl Default for DatabaseWalCheckpointParams {
    fn default() -> Self {
        Self {
            timeout_ms: default_wal_checkpoint_timeout_ms(),
            operation_id: None,
            expected_policy_sha256: None,
            actor: None,
            delegated_grant_id: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseAuditParams {
    pub limit: usize,
    pub actor: Option<String>,
}

impl Default for DatabaseAuditParams {
    fn default() -> Self {
        Self {
            limit: 50,
            actor: None,
        }
    }
}

// Store Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StoreUpsertParams {
    pub entity: Option<String>,
    pub payload: Option<serde_json::Value>,
    pub provenance: Option<String>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StoreUpsertResult {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

// Store Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StoreQueryParams {
    pub entity: Option<String>,
    pub query: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StoreQueryResult {
    pub items: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_page: Option<serde_json::Value>,
}

// Validate Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ValidateRunParams {
    pub gate: Option<String>,
    #[serde(default)]
    pub refresh_specs: bool,
    #[serde(default)]
    pub snapshot_prepare: bool,
    pub snapshot_resume: Option<std::path::PathBuf>,
    pub snapshot_adopt: Option<String>,
    pub provider_artifacts: Option<std::path::PathBuf>,
    #[serde(default)]
    pub carrier_proof: Option<std::path::PathBuf>,
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ValidateRunResult {
    pub success: bool,
    pub report: String,
    pub scope: String,
    pub publication_ready: bool,
}

// Scaffold Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScaffoldNextQuestionParams {
    pub project_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScaffoldNextQuestionResult {
    pub interview_id: String,
    pub question: Option<crate::core::interview::Question>,
    pub complete: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScaffoldApplyAnswerParams {
    pub question_id: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScaffoldApplyAnswerResult {
    pub answers_count: usize,
    pub is_complete: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ScaffoldGenerateArtifactsParams {}

// Standards Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StandardsResolveParams {}

// Mentor Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MentorObligationsParams {
    pub op: Option<String>,
    pub params: Option<serde_json::Value>,
    pub touched_paths: Option<Vec<String>>,
    pub diff_summary: Option<String>,
    pub project_profile_id: Option<String>,
    pub session_id: Option<String>,
    pub high_risk: Option<bool>,
    pub reflection: Option<crate::core::mentor::reflection::Request>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MentorObligationsResult {
    pub obligations: crate::core::mentor::Obligations,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection: Option<crate::core::mentor::reflection::Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_escalation: Option<crate::core::headless::HeadlessEscalationEnvelope>,
}

// Assurance Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssuranceEvaluateParams {
    pub op: Option<String>,
    pub params: Option<serde_json::Value>,
    pub touched_paths: Option<Vec<String>>,
    pub diff_summary: Option<String>,
    pub session_id: Option<String>,
    pub phase: Option<crate::core::assurance::AssurancePhase>,
    pub time_budget_s: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssuranceEvaluateResult {
    pub assurance_evaluated: bool,
    pub interlock_code: Option<String>,
}

// Interoperability subsystem (issues #870/#871)
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InteropManifestParams {
    /// When true, also run manifest validation and report violations.
    #[serde(default)]
    pub validate: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InteropManifestResult {
    pub manifest: crate::core::interop::InteropManifest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation: Option<Vec<crate::core::interop::ManifestViolation>>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InteropNegotiateParams {
    #[serde(default)]
    pub required_ops: Vec<String>,
    #[serde(default)]
    pub optional_ops: Vec<String>,
    #[serde(default)]
    pub required_extensions: Vec<String>,
    #[serde(default)]
    pub optional_extensions: Vec<String>,
    #[serde(default)]
    pub requested_profile: Option<String>,
    #[serde(default)]
    pub profile_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InteropNegotiateResult {
    pub outcome: crate::core::interop::NegotiationOutcome,
}

/// Projection request accepted by `interop.project`.
pub type InteropProjectParams = crate::core::projection::ProjectRequest;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InteropProjectResult {
    pub projection: serde_json::Value,
    /// Origin of the data being transformed, not the projection's RPC receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_origin: Option<String>,
    /// Pure projection does not authenticate the supplied operation or policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_state_verified: Option<bool>,
}

/// Request accepted by `interop.capability_contracts`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InteropCapabilityContractsParams {
    /// Include the multi-repository Decapod -> Dactyl -> Propodus compatibility fixture suite.
    #[serde(default)]
    pub fixture: bool,
    /// Optional caller-supplied `decapod.capability-contract.v1` JSON object to check against accepted policy.
    #[serde(default)]
    pub contract: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteropCapabilityContractsResult {
    pub inspection: crate::core::capability_contract::CapabilityInspectionReport,
    pub input_origin: String,
    pub canonical_state_verified: bool,
}

/// Request accepted by `interop.cloud_parity`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InteropCloudParityParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteropCloudParityResult {
    pub inspection: crate::core::cloud_parity_matrix::CloudParityInspectionReport,
    pub input_origin: String,
    pub canonical_state_verified: bool,
}

// State Subsystem
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StateResolveParams {
    pub workunit_id: Option<String>,
    pub trajectory_run_id: Option<String>,
    pub intent_id: Option<String>,
    pub obligation_id: Option<String>,
    pub include_proof_details: Option<bool>,
    pub include_obligation_graph: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StateResolveResult {
    pub resolution: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StateDiffParams {
    pub from_state_commit: Option<String>,
    pub to_state_commit: Option<String>,
    pub from_revision: Option<String>,
    pub to_revision: Option<String>,
    pub from_workunit_id: Option<String>,
    pub to_workunit_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StateDiffResult {
    pub diff: serde_json::Value,
}

fn default_list_operation() -> String {
    "list".to_string()
}

// Darkmatter Admin Subsystem
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudOrgsParams {
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudMembersParams {
    #[serde(default = "default_list_operation")]
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub slot: Option<u32>,
    #[serde(default)]
    pub member_account_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub after: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudInvitesParams {
    #[serde(default = "default_list_operation")]
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub recipient_account_id: Option<String>,
    #[serde(default)]
    pub invitation_id: Option<String>,
    #[serde(default)]
    pub invitation_secret: Option<crate::core::cloud_admin::RedactedSecret>,
    #[serde(default)]
    pub after: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudIdentityParams {
    pub operation: String,
    #[serde(default)]
    pub provider: Option<crate::core::cloud_admin::CloudIdentityProvider>,
    #[serde(default)]
    pub intent_id: Option<String>,
    #[serde(default)]
    pub stepup_secret: Option<crate::core::cloud_admin::RedactedSecret>,
    #[serde(default)]
    pub decision: Option<crate::core::cloud_admin::CloudQuarantineDecision>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudBillingParams {
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudEnrollParams {
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub provider_token: Option<crate::core::cloud_admin::RedactedSecret>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub plan_tier: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudAdminsParams {
    #[serde(default = "default_list_operation")]
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub member_account_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudRecoveryParams {
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub recovery_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudPoliciesParams {
    #[serde(default = "default_list_operation")]
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub revision: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudUpgradesParams {
    pub operation: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub target_tier: Option<String>,
    #[serde(default)]
    pub upgrade_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveGroupConvergenceParams {
    #[serde(default)]
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub observed_edge_pins: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveGroupBlastRadiusParams {
    pub repo: String,
    #[serde(default)]
    pub max_hops: Option<usize>,
    #[serde(default)]
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub workspace_root: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveGroupLineageParams {
    pub repo: String,
    #[serde(default)]
    pub max_hops: Option<usize>,
    #[serde(default)]
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub workspace_root: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GroupVerifyReceiptParams {
    pub receipt: crate::core::federation_group::CrossRepoReceiptRef,
    #[serde(default)]
    pub upstream_payload_utf8: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveSupplyChainParams {
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub repo_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyChainVerifyParams {
    pub provenance: crate::core::supply_chain::SupplyChainProvenanceV1,
    pub expected_anchor: crate::core::supply_chain::SupplyChainRepoAnchor,
    #[serde(default)]
    pub trusted_public_key_hex: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyChainBindRuntimeParams {
    pub binding: crate::core::supply_chain::SupplyChainRuntimeDigestV1,
    pub expected_anchor: crate::core::supply_chain::SupplyChainRepoAnchor,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FleetCapsuleDriftParams {
    pub hydrated: crate::core::fleet_workforce::HydratedCapsuleSnapshot,
    pub current: crate::core::fleet_workforce::CurrentRepoContextState,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FleetHandoffVerifyParams {
    pub envelope: crate::core::fleet_workforce::HandoffEnvelopeV2,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FleetPostmortemProposeParams {
    pub incident: crate::core::fleet_workforce::IncidentRootCauseBundle,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryPolicyEvaluateParams {
    pub policy: crate::core::delivery_execution::DeliveryPolicyV1,
    pub anchor: crate::core::delivery_execution::DeliveryRepoAnchor,
    pub environment: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryExecutorDispatchParams {
    pub policy: crate::core::delivery_execution::DeliveryPolicyV1,
    pub request: crate::core::delivery_execution::DeliveryExecutionRequest,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryReadbackReconcileParams {
    pub expected_anchor: crate::core::delivery_execution::DeliveryRepoAnchor,
    #[serde(default)]
    pub expected_artifact_digest: Option<String>,
    pub observation: crate::core::delivery_execution::ReadbackTransportObservation,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryReceiptVerifyParams {
    pub receipts: Vec<crate::core::delivery_execution::DeliveryReceiptV1>,
}

pub fn default_request_id() -> String {
    crate::core::ulid::new_ulid()
}

/// Standard RPC response envelope
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RpcResponse {
    /// Request ID for correlation
    pub id: String,
    /// Whether the operation succeeded
    pub success: bool,
    /// Receipt of what happened
    pub receipt: Receipt,
    /// Mandates governing this specific operation
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mandates: Vec<Mandate>,
    /// Context capsule with relevant documentation slices
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_capsule: Option<ContextCapsule>,
    /// Result of the operation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Allowed next operations
    #[serde(default)]
    pub allowed_next_ops: Vec<AllowedOp>,
    /// Blockers preventing progress
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<Blocker>,
    /// Binding enforcement interlock
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interlock: Option<Interlock>,
    /// Non-binding advisory guidance
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory: Option<Advisory>,
    /// Structured evidence for this operation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<Attestation>,
    /// Compact runtime time, deadline, lease-margin, and resource budget snapshot (#2615)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_budget: Option<crate::core::runtime_budget::RuntimeBudgetSnapshot>,
    /// Error details (if success is false)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    /// Piggyback a compact runtime budget snapshot onto an existing structured
    /// response without issuing extra model calls or telemetry (#2615).
    pub fn with_runtime_budget(
        mut self,
        budget: crate::core::runtime_budget::RuntimeBudgetSnapshot,
    ) -> Self {
        self.runtime_budget = Some(budget);
        self
    }
}

/// Receipt documenting what happened
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Receipt {
    /// Operation performed
    pub op: String,
    /// Timestamp (ISO 8601)
    pub timestamp: String,
    /// Content hash of inputs
    pub inputs_hash: String,
    /// Content hash of outputs
    pub outputs_hash: String,
    /// Paths touched by the operation
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched_paths: Vec<String>,
    /// Governing anchors (rules that governed this operation)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub governing_anchors: Vec<String>,
}

/// Context capsule containing relevant documentation
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContextCapsule {
    /// Relevant fragments from the constitution/authority docs
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fragments: Vec<DocFragment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_authority: Vec<crate::core::assets::ResolvedOverrideEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_chain: Option<crate::core::org_overlay::AuthorityChainProvenance>,
    /// Relevant spec slices
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// Relevant architecture slices
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// Relevant security slices
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<String>,
    /// Resolved standards applicable to this operation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standards: Option<HashMap<String, serde_json::Value>>,
}

/// Allowed next operation
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AllowedOp {
    /// Operation name
    pub op: String,
    /// Why this is allowed
    pub reason: String,
    /// Required parameters
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_params: Vec<String>,
}

/// Blocker preventing operation completion
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Blocker {
    /// Blocker type
    pub kind: BlockerKind,
    /// Human-readable description
    pub message: String,
    /// How to resolve
    pub resolve_hint: String,
}

/// Types of blockers
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    MissingAnswer,
    MissingProof,
    Unauthorized,
    Conflict,
    ValidationFailed,
    WorkspaceRequired,
    ProtectedBranch,
    CloudAuthRequired,
}

/// RPC error details
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RpcError {
    /// Error code
    pub code: String,
    /// Error message
    pub message: String,
    /// Additional context
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// Capabilities report for agent discovery
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CapabilitiesReport {
    /// Decapod version
    pub version: String,
    /// Compiled `memoria-core` engine version embedded in this binary
    pub memoria_core_version: String,
    /// Embedded Memoria engine metadata and standalone CLI availability
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memoria: Option<crate::core::memoria_cli::EmbeddedMemoriaInfo>,
    /// Supported repository storage backends
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backends: Vec<BackendCapability>,
    /// Capabilities offered
    pub capabilities: Vec<Capability>,
    /// Subsystems available
    pub subsystems: Vec<SubsystemInfo>,
    /// Workspace features
    pub workspace: WorkspaceCapabilities,
    /// Interview features
    pub interview: InterviewCapabilities,
    /// Stable interlock codes exposed by the assurance harness
    pub interlock_codes: Vec<String>,
    /// Active repository configuration
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<crate::cli::DecapodProjectConfig>,
    /// Current version status against crates.io. True only when the registry
    /// was reached and reports the running version as the newest release; an
    /// unreachable registry is never reported as current (#1533).
    pub is_latest: bool,
    /// Latest version available on crates.io; null when the registry could
    /// not be reached or parsed (#1533).
    pub latest_version: Option<String>,
    /// Outcome of the crates.io reachability check
    pub version_check: VersionCheckStatus,
    /// Bounded, opt-in/dismissible optional capability hints (#2769).
    /// Strictly non-authoritative: never affects policy, proof, or validation readiness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional_capabilities:
        Option<crate::core::optional_capabilities::OptionalCapabilityDiscoveryReport>,
}

/// Outcome of the crates.io version check (#1533). `Unavailable` means the
/// registry request failed, so the running version's currency is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionCheckStatus {
    Ok,
    Unavailable,
}

/// Pure version-status computation (#1533): `is_latest` is true only when the
/// registry was reachable and reports `latest_version` equal to the running
/// version. An unreachable registry is never "latest".
pub(crate) fn compute_is_latest(
    version_check: VersionCheckStatus,
    latest_version: Option<&str>,
    current_version: &str,
) -> bool {
    version_check == VersionCheckStatus::Ok && latest_version == Some(current_version)
}

/// Supported repository storage backend descriptor
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct BackendCapability {
    /// Canonical config selector (`local` or `cloud`)
    pub id: String,
    /// Product name (`Decapod Local` or `Darkmatter`)
    pub name: String,
    /// Summary of the backend's operating model
    pub description: String,
    /// Whether this backend is the default
    pub default: bool,
    /// Whether an authenticated account is required
    pub account_required: bool,
}

/// Individual capability
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Capability {
    /// Capability name
    pub name: String,
    /// Description
    pub description: String,
    /// Stability: stable, beta, alpha
    pub stability: String,
    /// Cost metric (relative)
    pub cost: String,
}

/// Subsystem information
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SubsystemInfo {
    /// Subsystem name
    pub name: String,
    /// Status: active, deprecated
    pub status: String,
    /// Operations supported
    pub ops: Vec<String>,
}

/// Workspace capabilities
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceCapabilities {
    /// Whether workspace enforcement is available
    pub enforcement_available: bool,
    /// Whether docker execution is available
    pub docker_available: bool,
    /// Protected branch patterns
    pub protected_patterns: Vec<String>,
}

/// Interview capabilities
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InterviewCapabilities {
    /// Whether interview engine is available
    pub available: bool,
    /// Artifact types that can be generated
    pub artifact_types: Vec<String>,
    /// Standards resolution available
    pub standards_resolution: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Interlock {
    pub code: String,
    pub message: String,
    pub unblock_ops: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EvidenceRef {
    pub source: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReconciliationPointer {
    pub kind: String,
    pub r#ref: String,
    pub title: String,
    pub why_short: String,
    pub evidence: EvidenceRef,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReconciliationSets {
    pub must: Vec<ReconciliationPointer>,
    pub recommended: Vec<ReconciliationPointer>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VerificationPlan {
    pub required: Vec<String>,
    pub checklist: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoopSignal {
    pub code: String,
    pub message: String,
    pub suggested_redirect_ops: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Advisory {
    pub reconciliations: ReconciliationSets,
    pub verification_plan: VerificationPlan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_signal: Option<LoopSignal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Attestation {
    pub id: String,
    pub op: String,
    pub timestamp: String,
    pub input_hash: String,
    pub touched_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interlock_code: Option<String>,
    pub outcome: String,
    pub trace_path: String,
}

/// Generate capabilities report
pub fn generate_capabilities() -> CapabilitiesReport {
    generate_capabilities_with_optional(false)
}

/// Generate capabilities report with explicit opt-in override for bounded
/// optional capability hints (`#2769`).
pub fn generate_capabilities_with_optional(explicit_opt_in: bool) -> CapabilitiesReport {
    let mut report = static_capabilities();
    report.memoria = Some(crate::core::memoria_cli::runtime_embedded_memoria_info());
    report.workspace.docker_available = container_runtime::container_runtime_available();
    let repo_root = crate::core::workspace::discover_repo_root(None).ok();
    report.config = repo_root
        .as_ref()
        .and_then(|root| crate::cli::DecapodProjectConfig::load(root).ok());

    let (version_check, latest_version) =
        if std::env::var("DECAPOD_CHECK_LATEST").as_deref() == Ok("1") {
            get_latest_version()
        } else {
            (VersionCheckStatus::Unavailable, None)
        };
    // #1533: `is_latest` is true only when the registry answered and reports
    // the running version as newest. When the registry is unreachable the
    // report says `version_check: "unavailable"` with `latest_version: null`;
    // it never falls back to the running version, which would make
    // `is_latest: true` ambiguous.
    report.is_latest = compute_is_latest(
        version_check,
        latest_version.as_deref(),
        env!("CARGO_PKG_VERSION"),
    );
    report.latest_version = latest_version;
    report.version_check = version_check;

    // #2769: Bounded, opt-in/dismissible optional capability hints.
    // Never injected when opt-in is off unless explicitly requested; strictly
    // suppressed in CI / headless / noninteractive environments.
    let project_opt_cfg = report.config.as_ref().map(|c| &c.capabilities);
    let store_root =
        crate::core::marketplace::resolve_marketplace_home(repo_root.as_deref(), None).ok();
    let ctx = crate::core::optional_capabilities::OptionalDiscoveryContext::from_env_and_config(
        project_opt_cfg,
        explicit_opt_in,
        store_root.as_deref(),
    );
    if explicit_opt_in || ctx.opt_in_enabled {
        let installed = store_root
            .and_then(|root| {
                crate::core::marketplace::MarketplaceClient::new(
                    crate::core::marketplace::MarketplaceConfig {
                        store_root: root,
                        endpoint: None,
                        allow_loopback_http: false,
                        max_artifact_bytes: crate::core::marketplace::DEFAULT_MAX_ARTIFACT_BYTES,
                        host_api: "v1".to_string(),
                        pins: None,
                    },
                )
                .ok()
            })
            .map(|c| c.load_installed_plugins())
            .unwrap_or_default();
        let signals = std::collections::BTreeSet::new();
        let candidates =
            crate::core::optional_capabilities::build_local_signal_candidates(&installed, &signals);
        report.optional_capabilities = Some(
            crate::core::optional_capabilities::evaluate_optional_capabilities(&ctx, &candidates),
        );
    }

    report
}

/// The binary's contract, before adding optional host and registry observations.
pub(crate) fn static_capabilities() -> CapabilitiesReport {
    let static_memoria = crate::core::memoria_cli::static_embedded_memoria_info();
    CapabilitiesReport {
        version: env!("CARGO_PKG_VERSION").to_string(),
        memoria_core_version: static_memoria.crate_version.clone(),
        memoria: Some(static_memoria),
        backends: vec![
            BackendCapability {
                id: "local".to_string(),
                name: "Decapod Local".to_string(),
                description: "Default free, offline Git-native sibling <repo>.decapod Memoria sidecar state, knowledge & orchestration runtime powered by memoria-core + host-local witnesses.db with zero decapod.db writes (compatible aliases: state, sidecar)".to_string(),
                default: true,
                account_required: false,
            },
            BackendCapability {
                id: "sqlite".to_string(),
                name: "Decapod Legacy SQLite".to_string(),
                description: "Explicit legacy opt-in local SQLite (.decapod/data/decapod.db) backend for pre-migration compatibility and verified decapod state rollback".to_string(),
                default: false,
                account_required: false,
            },
            BackendCapability {
                id: "cloud".to_string(),
                name: "Darkmatter".to_string(),
                description: "Pro hosted repository-bound task and coordination service via Dactyl".to_string(),
                default: false,
                account_required: true,
            },
        ],
        capabilities: vec![
            Capability {
                name: "backend.local".to_string(),
                description: "Decapod Local (local; aliases state/sidecar): default free, offline Git-native sibling <repo>.decapod Memoria sidecar operational state, knowledge, and multi-ref CAS orchestration with zero decapod.db writes".to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "backend.state".to_string(),
                description: "Compatible alias for Decapod Local (local): sibling <repo>.decapod Memoria sidecar operational state, knowledge, and multi-ref CAS orchestration".to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "backend.sqlite".to_string(),
                description: "Legacy opt-in local SQLite (.decapod/data/decapod.db) backend for pre-migration compatibility and rollback".to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "backend.cloud".to_string(),
                description: "Darkmatter (darkmatter): Pro hosted repository-bound backend via Dactyl (account required)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "daemonless".to_string(),
                description: "Decapod never runs in the background; it is invoked by agents"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "deterministic".to_string(),
                description: "Same inputs produce identical outputs given fixed repo state"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "context.resolve".to_string(),
                description: "Resolve relevant constitution/authority fragments for an operation"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "context.scope".to_string(),
                description:
                    "Return scoped, query-matched constitution fragments for just-in-time context"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "context.capsule.query".to_string(),
                description:
                    "Return deterministic context capsules scoped to core/interfaces/plugins docs"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "context.evidence.query".to_string(),
                description:
                    "Evaluate a bounded, typed, read-only evidence-query selection plan with deterministic snapshot/cursor replay"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "schema.get".to_string(),
                description: "Get authoritative JSON schemas for entities".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.inspect".to_string(),
                description: "Bounded read-only local storage inventory without startup migrations or maintenance".to_string(),
                stability: "beta".to_string(),
                cost: "bounded_scan".to_string(),
            },
            Capability {
                name: "health.inspect".to_string(),
                description: "Read-only machine-native single-claim current-evidence health inspection without refreshing cache or mutating storage".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "health.list".to_string(),
                description: "Bounded deterministic read-only claim health listing, filtering, and cursor pagination using one evaluation clock per snapshot".to_string(),
                stability: "beta".to_string(),
                cost: "bounded_scan".to_string(),
            },
            Capability {
                name: "data.compact".to_string(),
                description: "Lossless measured compaction and optional explicit page reclamation on canonical decapod.db".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "data.database.capabilities".to_string(),
                description: "Discover canonical project-opted local database maintenance capabilities and reason codes".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.maintain.inspect".to_string(),
                description: "Governed db.inspect combining Dactyl storage inventory and non-destructive lock diagnosis".to_string(),
                stability: "beta".to_string(),
                cost: "bounded_scan".to_string(),
            },
            Capability {
                name: "data.database.verify".to_string(),
                description: "Governed db.verify read-only Dactyl SQLite integrity check".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.backup".to_string(),
                description: "Governed db.backup online SQLite snapshot under .decapod/backups/".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "data.database.recover".to_string(),
                description: "Governed db.recover logical rebuild (denied without repository owner repair authority)".to_string(),
                stability: "beta".to_string(),
                cost: "high".to_string(),
            },
            Capability {
                name: "data.database.lock.diagnose".to_string(),
                description: "Governed db.lock.diagnose non-destructive sidecar lock contention probe".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.lock.retry".to_string(),
                description: "Governed db.lock.retry bounded backoff/deadline retry over authorized safe database operations".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "data.database.lock.release_own".to_string(),
                description: "Governed db.lock.release_own safe relinquish of an idle current-process lease".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.wal_checkpoint".to_string(),
                description: "Governed db.wal.checkpoint bounded non-destructive SQLite PASSIVE WAL checkpoint".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data.database.audit".to_string(),
                description: "Read recent redacted append-only database maintenance audit records".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "store.upsert".to_string(),
                description: "Deterministic storage for decisions/knowledge/todos".to_string(),
                stability: "stable".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "store.query".to_string(),
                description: "Retrieve canonical entities deterministically".to_string(),
                stability: "stable".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "specs.refresh".to_string(),
                description:
                    "Update the project specs manifest to acknowledge current codebase state"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "intent.reconcile".to_string(),
                description: "Inspect intent/spec links, freshness and optional immutable Git change impact without changing governance state".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "intent.intake".to_string(),
                description: "Validate and admit a vendor-neutral external intent URI (decapod.intent.intake.v1) with fail-closed prompt-safety evaluation and optional task binding (#2464)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "validate.run".to_string(),
                description: "Run deterministic validation gates".to_string(),
                stability: "stable".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "prompt.eval".to_string(),
                description:
                    "Evaluate untrusted agent prompts before repository reads or tool actions"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "onboarding.inspect".to_string(),
                description:
                    "Inspect repository onboarding state read-only (`decapod onboarding [--format json]`) with zero network calls or mutations, reporting initialized_resume vs uninitialized_bootstrap, instruction preservation notices, active backend, and verified next steps"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "action.matrix".to_string(),
                description:
                    "Inspect the versioned host enforcement conformance matrix across observed OCI, host-mediated, cooperative, simulated, and unmediated boundaries"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "action.status".to_string(),
                description:
                    "Inspect accepted security enforcement profile, durable flow taint, causal execution witnesses, and candidate security readiness"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "action.admit".to_string(),
                description:
                    "Evaluate harness-independent pre-action admission against kernel-derived accepted policy, custody, and durable replay/taint state"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "action.execute_confined".to_string(),
                description:
                    "Execute an admitted action through a kernel-controlled rootless OCI or atomic host-mediated boundary and persist a non-forgeable KernelExecutionWitness"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "action.reconcile".to_string(),
                description:
                    "Atomically reconcile a persisted admission decision, causal execution witness, and live kernel readback into an authoritative ActionEffectReceipt"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "action.audit".to_string(),
                description:
                    "Evaluate the four-question Intent, Custody, Trajectory, and Proof composite audit for the active candidate"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "secret.ref.list".to_string(),
                description: "List validated zero-plaintext decapod.secret.ref.v1 references (#2449)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "secret.ref.inspect".to_string(),
                description: "Inspect metadata of one validated zero-plaintext secret reference (#2449)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "secret.ref.drift".to_string(),
                description: "Classify static-vs-target secret drift across all 7 deterministic classes (#2449)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "ext.verify".to_string(),
                description: "Verify decapod.extension-manifest.v1 manifests (with optional artifact bytes) against adversarial SSRF, canary, and grants_readiness invariants (#2450, #2764)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "ext.lint".to_string(),
                description: "Run author-lint stage only against decapod.extension-manifest.v1 (grants_readiness=false, authorizes_runtime=false, #2765)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "ext.admit".to_string(),
                description: "Evaluate fail-closed marketplace runtime admission (decapod.marketplace-admission.v1) checking carrier/target match, declared permissions, policy epoch, and pinned platform roots (#2764)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.search".to_string(),
                description: "Search configured public Marketplace listings (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.inspect".to_string(),
                description: "Inspect Marketplace listing targets, manifest, and verified listing link (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.login".to_string(),
                description: "Start or complete Marketplace browser/device authentication exchange (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.library".to_string(),
                description: "List previously acquired Marketplace plugins for the active account (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.restore".to_string(),
                description: "Restore previously acquired plugins onto a device with fresh device-bound verification (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "marketplace.install".to_string(),
                description: "Stage, verify (length + SHA-256 + dual-root admission), and atomically install a Marketplace plugin outside the repository (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "marketplace.update".to_string(),
                description: "Update installed Marketplace plugins with atomic staging rollback on corrupt or unauthorized releases (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "marketplace.pin".to_string(),
                description: "Pin or unpin an installed Marketplace plugin version (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.status".to_string(),
                description: "Inspect outside-repo Marketplace store state, installed versions, pins, and receipts (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.rollback".to_string(),
                description: "Atomically roll back an installed Marketplace plugin to its prior verified version (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.remove".to_string(),
                description: "Remove an installed Marketplace plugin binary while retaining independent offline install receipts (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "marketplace.logout".to_string(),
                description: "Clear local Marketplace account session custody (#2768)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "machines.status".to_string(),
                description: "Inspect per-repository machine registration, cached Ed25519 offline lease, and site license status (#2775)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "machines.list".to_string(),
                description: "List disjoint per-machine descriptors from <project>.decapod refs/decapod/machines/* (#2775)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "machines.retire".to_string(),
                description: "Monotonically retire a registered machine slot in <project>.decapod (#2775)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "crypto.cbom".to_string(),
                description: "Run a zero-write deterministic repository CBOM inventory (decapod.cbom.v1) for PQC readiness (#2454)".to_string(),
                stability: "beta".to_string(),
                cost: "bounded_scan".to_string(),
            },
            Capability {
                name: "compliance.check".to_string(),
                description: "Evaluate declarative framework controls into a Merkle-rooted decapod.compliance_pack.v1 (#2454)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "compliance.verify_pack".to_string(),
                description: "Verify a decapod.compliance_pack.v1 bundle completely offline (#2454)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "auth.status".to_string(),
                description:
                    "Inspect enterprise workforce and non-human agent auth status read-only with zero writes, zero egress, and zero plaintext tokens (#2483)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "auth.whoami".to_string(),
                description:
                    "Inspect canonical decapod.principal.v1 identity read-only with fail-closed revocation/expiry/scope enforcement (#2483)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "config.effective".to_string(),
                description:
                    "Inspect merged, strictly read-only effective runtime configuration (decapod.effective-config.v1) with non-secret secret_refs only (#2483)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "config.external".to_string(),
                description:
                    "Resolve declared instance-owned external TOML configuration files without granting governance authority (decapod.external-config.v1, #2602)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "config.preservation".to_string(),
                description:
                    "Expose the effective instance-owned path preservation set resolved from accepted local policy (decapod.upgrade.preservation.v1, #2601)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "upgrade.plan".to_string(),
                description:
                    "Plan a governed template upgrade preserving accepted instance-owned paths without modifying the working tree (decapod.upgrade.plan.v1, #2601)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "upgrade.verify".to_string(),
                description:
                    "Verify a candidate upgrade commit against accepted local preservation policy and upstream source (decapod.upgrade.verify.v1, #2601)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "upgrade.apply".to_string(),
                description:
                    "Apply a verified upgrade candidate via fast-forward merge after re-checking base, cleanliness, and preservation invariants (decapod.upgrade.apply.v1, #2601)"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "verify.lane.capabilities".to_string(),
                description:
                    "Offline capability discovery for optional pinned deterministic verification providers (Anneal/Tear) without altering ordinary validate (#2380)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "verify.lane.run".to_string(),
                description:
                    "Adjudicate and persist a bounded deterministic verification obligation under the 6-class non-collapsing assurance taxonomy (#2380)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "verify.lane.inspect".to_string(),
                description:
                    "Inspect canonical deterministic verification-lane evidence with digest integrity and dependency invalidation checks (#2380)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "verify.lane.replay".to_string(),
                description:
                    "Verify deterministic replayability of persisted verification-lane evidence separating reproducibility from correctness (#2380)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.simulate".to_string(),
                description:
                    "Deterministic zero-write pre-merge counterfactual impact and what-if simulation kernel emitting non-authoritative estimates (#2460)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "maintenance.evaluate".to_string(),
                description:
                    "Policy-bounded autonomous maintenance program contract and candidate evaluator with circuit breakers and auto_merged=false (#2461)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "verify.lane.formal".to_string(),
                description:
                    "Formal verification and machine-checked proof artifact verifier (Kani/TLA+/Verus/Lean/property-symbolic) with 5-way outcome honesty (#2462)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "attest.verify_upstream".to_string(),
                description:
                    "Offline cryptographic verifier for federated post-quantum attestations and 30-year hash-chained archival custody seals (#2463)"
                        .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.ensure".to_string(),
                description: "Create or enter an isolated agent workspace".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.attach".to_string(),
                description:
                    "Attach an externally provisioned Git worktree into Decapod authoring custody"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.detach".to_string(),
                description:
                    "Release Decapod custody for an externally provisioned worktree without deleting it"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.status".to_string(),
                description: "Check current workspace and branch status".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.gc".to_string(),
                description: "Inspect or reclaim verified merged workspaces and expired build scratch"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.storage".to_string(),
                description:
                    "Measure physical byte accounting, storage amplification, and category breakdown"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "workspace.reconcile".to_string(),
                description:
                    "Preview or recover managed spec projection and governance conflicts against the accepted base"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "medium".to_string(),
            },
            #[cfg(feature = "legacy-bundled-plugins")]
            Capability {
                name: "eval.gate".to_string(),
                description: "Run variance-aware statistical promotion gate over eval aggregates"
                    .to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "constitution.kernel_orientation".to_string(),
                description: "Embedded offline Kernel Minimum Orientation (`core/KERNEL_ORIENTATION`) with versioned policy digest"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "none".to_string(),
            },
            Capability {
                name: "constitution.provider.status".to_string(),
                description: "Inspect versioned Constitution content provider admission, pin, and digest status (`decapod.plugin.rpc.v1`)"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "preflight.check".to_string(),
                description:
                    "Before any operation, predict what will fail and what context is needed"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "impact.predict".to_string(),
                description:
                    "Predict validation outcomes for changed files before running validate"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.manage".to_string(),
                description: "Add, claim, list, and complete todo tasks".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.add".to_string(),
                description: "Create a TODO task under authenticated RPC actor scope".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.claim".to_string(),
                description: "Attempt an authenticated exclusive TODO claim over RPC".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.done".to_string(),
                description: "Complete a TODO task under authenticated RPC actor scope".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.list".to_string(),
                description: "List TODO tasks read-only over RPC".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "session.acquire".to_string(),
                description: "Acquire a bounded agent session token (supports non-TTY password file or stdin without plaintext stdout leakage)".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "session.renew".to_string(),
                description: "Renew an active authenticated agent session TTL and optionally rotate its secret atomically".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "constitution.get".to_string(),
                description: "Return structured sections from the embedded constitution asset"
                    .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "constitution.links.query".to_string(),
                description: "Discover bidirectional links for a constitution section".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "constitution.links.navigate".to_string(),
                description: "Navigate the constitution graph based on intent".to_string(),
                stability: "alpha".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "constitution.migrate".to_string(),
                description: "Migrate constitution data between schema versions".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "agent.registry.query".to_string(),
                description: "Query active agent sessions and task claims".to_string(),
                stability: "alpha".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "state.resolve".to_string(),
                description:
                    "Resolve authoritative governed state projection from canonical sources"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "state.diff".to_string(),
                description:
                    "Compute governed-state diff between two states/state commits/revisions"
                        .to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.manifest".to_string(),
                description: "Return the built-in interop manifest".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.negotiate".to_string(),
                description: "Negotiate interop compatibility with another Decapod instance"
                    .to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.project".to_string(),
                description: "Project a manifest against the current repository's interop profile"
                    .to_string(),
                stability: "alpha".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "interop.capability_contracts".to_string(),
                description: "Inspect composed service capability contracts and detect schema, revision, policy, or consequence drift".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.cloud_parity".to_string(),
                description: "Inspect the versioned Local vs Cloud logical operation and evidence parity matrix (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.envelope.verify".to_string(),
                description: "Verify a 4-plane Governance Envelope v1 under local trust policy without importing authority (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.drift.check".to_string(),
                description: "Run two-way dispatcher-vs-manifest-vs-session-guard drift check (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.registry.query".to_string(),
                description: "Query offline capability registry entries and graph validation (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.skills.select".to_string(),
                description: "Deterministically select admissible skills and compile a bounded context bundle (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.rules.evaluate".to_string(),
                description: "Evaluate canonical coding-rule metadata, conflict precedence, and prompt-injection rejection (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.rules.taxonomy".to_string(),
                description: "Export machine-readable 8-domain coding-rule taxonomy and gap analysis matrix (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "interop.overlap.classify".to_string(),
                description: "Classify concurrent task-scope overlap across 6 semantic states (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "constitution.overlay.status".to_string(),
                description: "Inspect 4-layer constitution authority precedence and organization overlay trust/freshness status (read-only)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.specs".to_string(),
                description: "Read-only repository-bounded specs, manifest, governance state, and intent-to-receipt traversal projection".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.timeline".to_string(),
                description: "Read-only structured multi-agent activity, custody, witnessed-vs-declared path, and proof timeline projection".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.workspace".to_string(),
                description: "Read-only consistent Git + SQLite live workspace inventory, workunit activity projection, and immutable source anchors".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.validation_plan".to_string(),
                description: "Read-only validation-plan applicability, requirement coverage, joint checks, and constraint relation consistency projection".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.pr_manifest".to_string(),
                description: "Read-only prospective PR manifest and verified publication correspondence projection".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.context_provenance".to_string(),
                description: "Read-only redacted provenance for agent context consultations linked to canonical intent lineage".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.telemetry".to_string(),
                description: "Read-only deterministic time-series execution telemetry projection over governance, trajectory, and trace events".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.supervisory".to_string(),
                description: "Read-only supervisory re-entry revision-relative decision/assumption/obligation/proof delta and P0-hygienic bounded actionable human dependencies (#2053, #2054)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.evidence_ref".to_string(),
                description: "Read-only bounded logical evidence reference and historical accepted-branch revision resolution with fail-closed scope/authority checks (#2127)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.discover".to_string(),
                description: "Read-only zero-egress committed-tree repository discovery of languages, build systems, CI, IaC, migrations, API specs, secret key names, and baseline static CBOM (#2458)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.causal_graph".to_string(),
                description: "Read-only Commit-Throughline 22-entity 6-stratum Causal SDLC Evidence Graph projection (decapod.causal-graph.v1, #2446)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.ingest".to_string(),
                description: "Local-first, zero-egress ingestion of bounded, secret-redacted non-authoritative external SDLC observations keyed by (extension_id, subject_key) (#2446)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.impact".to_string(),
                description: "Zero-write bounded multi-hop blast-radius interrogation across specs, requirements, claims, proof gates, IaC, environments, and SLOs (#2447)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.coverage".to_string(),
                description: "Zero-write 6-bucket epistemic coverage matrix with exact integer denominators and zero synthetic percentages (#2447)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.root_cause".to_string(),
                description: "Zero-write domain-agnostic SDLC causal attribution correlating baseline A to failure B with competing hypotheses and CauseUnknown abstention (#2447)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.delivery_chain".to_string(),
                description: "Zero-write 8-link end-to-end custody chain grading with deterministic first_broken_link pinning (#2447)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "inquisition.handoff".to_string(),
                description: "Zero-write, zero-transcript PortableContextBundle v2 handoff composition carrying intent, anchor, claims, rejected alternatives, assumptions, delivery state, and LCM summary handles (#2447)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.group.convergence".to_string(),
                description: "Read-only local-first cross-repo contract convergence and release-train stage evaluation with independent per-repo watermarks (#2448)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.group.blast_radius".to_string(),
                description: "Read-only bounded (<= 4 hops) transitive cross-repo impact projection (#2448)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.group.lineage".to_string(),
                description: "Read-only bounded (<= 4 hops) upstream/downstream cross-repo dependency lineage projection (#2448)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "group.verify_receipt".to_string(),
                description: "Verify a CrossRepoReceiptRef enforcing grants_downstream_readiness=false non-spoofing invariants (#2448)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.supply_chain".to_string(),
                description: "Zero-egress local static SBOM and bounded supply-chain observation unit emitter (#2451)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "supply_chain.verify".to_string(),
                description: "Verify SLSA/in-toto/Sigstore provenance envelopes under non-collapsing 7-state provenance taxonomy (#2451)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "supply_chain.bind_runtime".to_string(),
                description: "Verify observed runtime workload digest against expected accepted release digest (#2451)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "fleet.capsule_drift".to_string(),
                description: "Emit a ContextCapsuleDriftReceipt detecting base-commit, living-spec, policy, and interface drift (#2455)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "fleet.handoff.verify".to_string(),
                description: "Verify bounded (<= 256 KiB) zero-transcript decapod.handoff-envelope.v2 packets with Yielded lease fencing (#2455)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "fleet.postmortem.propose".to_string(),
                description: "Generate a proposal-only decapod.postmortem.v1 linking incidents to counterexamples, spec diffs, and remediation todos (#2455)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "delivery.policy.evaluate".to_string(),
                description: "Evaluate decapod.delivery.policy.v1 effective mode (observe_only | operator_governed_execute | autonomous_hook_delivery) with kill-switch (#2457)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "delivery.executor.dispatch".to_string(),
                description: "Admit and scrub a 5-verb BYO delivery executor invocation enforcing observe_only refusal, validate proof, and action admission (#2457)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "delivery.readback.reconcile".to_string(),
                description: "Reconcile independent executor readback failing closed to unknown_outcome on transport ambiguity (#2457)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "delivery.receipt.verify".to_string(),
                description: "Verify hash-chained decapod.delivery.receipt.v1 ledgers enforcing grants_readiness=false (#2457)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "todo.delegation.revoke".to_string(),
                description: "Persist task.delegation.revoke in events::TODO and fail-close effective grants across task lineage (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.request.propose".to_string(),
                description: "Propose a bounded non-authoritative scoped peer request in events::TODO without creating custody or granting authority (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.request.withdraw".to_string(),
                description: "Withdraw an open scoped peer request so peers fail closed on revoked scope (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.request.list".to_string(),
                description: "Bounded read-only discovery of scoped peer requests persisted in events::TODO (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.gap.propose".to_string(),
                description: "Record an independent peer gap/obligation proposal in events::TODO (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.gap.reconcile".to_string(),
                description: "Deterministically reconcile concurrent peer gap proposals with provenance, deduplication, and explicit uncertainty (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.integration.evaluate".to_string(),
                description: "Evaluate peer contributions against exact composed candidate (head_sha, tree_sha) and accepted behaviors (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.impossibility.record".to_string(),
                description: "Evaluate and persist a peer impossibility claim, downgrading unsubstantiated claims and preserving unresolved explicit blocked states (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "peer.state.recover".to_string(),
                description: "Recover bounded peer collaboration state, withdrawn/revoked scopes, hypotheses, and explicit blocked obligations across cold session replacement (#2681)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "verify.envelope.evaluate".to_string(),
                description: "Read-only verification depth envelopes (flakiness, mutation/fuzz, hardware-pinned perf, 5-state chaos/DR) and AI/ML artifact lineage gates (#2452)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "data_gov.evaluate".to_string(),
                description: "Read-only deterministic schema-evolution compatibility proofs and zero-row-sampling PII/egress data governance (#2453)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.resource_accounting".to_string(),
                description: "Read-only vendor-neutral exact-integer commit-correlated resource metering and regression evaluation (#2453)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "identity.authz.evaluate".to_string(),
                description: "Read-only Human/Non-Human principal contract, compositional RBAC/ABAC/ReBAC, and bidirectional OIDC/SPIFFE federation validation (#2456)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "observe.scorecard".to_string(),
                description: "Read-only evidence-backed engineering maturity scorecards over declarative production-readiness rubrics (#2459)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "cloud.orgs".to_string(),
                description: "List verified cloud organizations, org-admin roles vs paid repository seat access (#215), and paid repo counts".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "cloud.members".to_string(),
                description: "Administer cloud organization members, seat assignments/revocations, ownership transfer, and project settings".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.invites".to_string(),
                description: "List, create, cancel, and accept cloud organization workspace invitations with secret redaction".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.identity".to_string(),
                description: "Prepare, confirm, resolve quarantine, and revoke OAuth identity provider links".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.billing".to_string(),
                description: "Mint verified HTTPS billing portal URLs and inspect live usage and spend-cap warning state via ResourceLimits".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "cloud.enroll".to_string(),
                description: "Enroll a repository project into Darkmatter via AccountOperation::RepositoryEnroll".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.admins".to_string(),
                description: "List, grant, and revoke orthogonal cloud organization administrators via AccountOperation::OrgAdmins".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.recovery".to_string(),
                description: "Inspect, initiate, approve, and cancel cloud organization custody recovery via AccountOperation::OrgRecovery".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.policies".to_string(),
                description: "List, inspect, apply, and delete cloud organization policy templates via AccountOperation::PolicyTemplates".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.upgrades".to_string(),
                description: "Inspect, request, apply, and cancel cloud organization tenant upgrades via AccountOperation::OrgUpgrades".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.projection.publish".to_string(),
                description: "Publish a bounded, schema-versioned revision-bound observation bundle through the admitted Cloud control seam with receipt persistence (#2405)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.projection.status".to_string(),
                description: "Inspect durable revision-bound observation publication obligations, observed source head, and last verified publication (#2405)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "cloud.projection.recover".to_string(),
                description: "Recover pending, failed, or unknown revision-bound observation publication obligations chronologically within configured bounds (#2405)".to_string(),
                stability: "beta".to_string(),
                cost: "medium".to_string(),
            },
            Capability {
                name: "cloud.projection.readback".to_string(),
                description: "Strictly read-only independent server readback of persisted revision-bound observations (#2405)".to_string(),
                stability: "beta".to_string(),
                cost: "low".to_string(),
            },
            Capability {
                name: "memoria.embedded".to_string(),
                description: "Embedded pure-Rust memoria-core CLI (`decapod memoria {version|discover|schema|init|status|remember|recall|search|exec}`) bundled in every Decapod binary with fail-closed standalone `memoria` handoff".to_string(),
                stability: "stable".to_string(),
                cost: "low".to_string(),
            },
        ],
        subsystems: vec![
            SubsystemInfo {
                name: "constitution".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "get".to_string(),
                    "overlay.status".to_string(),
                    "links.query".to_string(),
                    "links.navigate".to_string(),
                    "migrate".to_string(),
                ],
            },
            SubsystemInfo {
                name: "agent".to_string(),
                status: "active".to_string(),
                ops: vec!["init".to_string(), "registry.query".to_string()],
            },
            SubsystemInfo {
                name: "todo".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "add".to_string(),
                    "claim".to_string(),
                    "done".to_string(),
                    "list".to_string(),
                ],
            },
            SubsystemInfo {
                name: "knowledge".to_string(),
                status: "active".to_string(),
                ops: vec!["add".to_string(), "search".to_string()],
            },
            SubsystemInfo {
                name: "federation".to_string(),
                status: "active".to_string(),
                ops: vec!["add".to_string(), "get".to_string(), "graph".to_string()],
            },
            #[cfg(feature = "legacy-bundled-plugins")]
            SubsystemInfo {
                name: "lcm".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "ingest".to_string(),
                    "list".to_string(),
                    "show".to_string(),
                    "summarize".to_string(),
                    "summary".to_string(),
                    "schema".to_string(),
                    "rebuild".to_string(),
                ],
            },
            #[cfg(feature = "legacy-bundled-plugins")]
            SubsystemInfo {
                name: "map".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "llm".to_string(),
                    "agentic".to_string(),
                    "schema".to_string(),
                ],
            },
            #[cfg(feature = "legacy-bundled-plugins")]
            SubsystemInfo {
                name: "eval".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "plan".to_string(),
                    "ingest-run".to_string(),
                    "judge".to_string(),
                    "aggregate".to_string(),
                    "gate".to_string(),
                    "bucket-failures".to_string(),
                ],
            },
            SubsystemInfo {
                name: "infer".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "init".to_string(),
                    "orientation".to_string(),
                    "validate".to_string(),
                    "budget".to_string(),
                ],
            },
            SubsystemInfo {
                name: "state".to_string(),
                status: "active".to_string(),
                ops: vec!["resolve".to_string(), "diff".to_string()],
            },
            SubsystemInfo {
                name: "cloud".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "login".to_string(),
                    "status".to_string(),
                    "projects".to_string(),
                    "project.use".to_string(),
                    "project.create".to_string(),
                    "project.enroll".to_string(),
                    "orgs".to_string(),
                    "members".to_string(),
                    "invites".to_string(),
                    "identity".to_string(),
                    "billing".to_string(),
                    "enroll".to_string(),
                    "admins".to_string(),
                    "recovery".to_string(),
                    "policies".to_string(),
                    "upgrades".to_string(),
                ],
            },
            SubsystemInfo {
                name: "interop".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "manifest".to_string(),
                    "negotiate".to_string(),
                    "project".to_string(),
                ],
            },
            SubsystemInfo {
                name: "memoria".to_string(),
                status: "active".to_string(),
                ops: vec![
                    "version".to_string(),
                    "discover".to_string(),
                    "schema".to_string(),
                    "init".to_string(),
                    "status".to_string(),
                    "remember".to_string(),
                    "recall".to_string(),
                    "search".to_string(),
                    "exec".to_string(),
                ],
            },
        ],
        workspace: WorkspaceCapabilities {
            enforcement_available: true,
            docker_available: false,
            protected_patterns: vec![
                "main".to_string(),
                "master".to_string(),
                "production".to_string(),
                "release/*".to_string(),
            ],
        },
        interview: InterviewCapabilities {
            available: true,
            artifact_types: vec![
                "spec".to_string(),
                "architecture".to_string(),
                "security".to_string(),
                "ops".to_string(),
                "adr".to_string(),
            ],
            standards_resolution: true,
        },
        interlock_codes: vec![
            "workspace_required".to_string(),
            "verification_required".to_string(),
            "store_boundary_violation".to_string(),
            "decision_required".to_string(),
        ],
        config: None,
        is_latest: false,
        latest_version: None,
        version_check: VersionCheckStatus::Unavailable,
        optional_capabilities: None,
    }
}

/// Query crates.io for the latest published release. Returns
/// `(VersionCheckStatus::Ok, Some(version))` only when the registry answered
/// and the body parsed; any failure is `(Unavailable, None)` — never a
/// fallback to the running version (#1533).
fn get_latest_version() -> (VersionCheckStatus, Option<String>) {
    use std::process::Command;
    let url = "https://crates.io/api/v1/crates/decapod";
    if crate::core::trust_egress::validate_egress_url(url, &[]).is_err() {
        return (VersionCheckStatus::Unavailable, None);
    }
    let output = Command::new("curl")
        .args([
            "-s",
            "--connect-timeout",
            "2",
            // crates.io answers HTTP 403 without an identifying User-Agent (#1533)
            "--user-agent",
            &crate::crates_io_user_agent(),
            url,
        ])
        .output();

    if let Ok(output) = output
        && output.status.success()
        && let Some(v) = crate::parse_crates_max_version(&output.stdout)
    {
        return (VersionCheckStatus::Ok, Some(v));
    }
    (VersionCheckStatus::Unavailable, None)
}

/// Create a successful response
#[allow(clippy::too_many_arguments)]
pub fn success_response(
    request_id: String,
    op: String,
    params: serde_json::Value,
    result: Option<serde_json::Value>,
    touched_paths: Vec<String>,
    context_capsule: Option<ContextCapsule>,
    allowed_next_ops: Vec<AllowedOp>,
    mandates: Vec<Mandate>,
) -> RpcResponse {
    let timestamp = crate::core::time::now_epoch_z();

    let inputs_hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_string(&params).unwrap_or_default())
    );
    let outputs_hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_string(&result).unwrap_or_default())
    );

    RpcResponse {
        id: request_id,
        success: true,
        receipt: Receipt {
            op,
            timestamp,
            inputs_hash,
            outputs_hash,
            touched_paths,
            governing_anchors: mandates.iter().map(|m| m.fragment.r#ref.clone()).collect(),
        },
        mandates,
        context_capsule,
        result,
        allowed_next_ops,
        blocked_by: vec![],
        interlock: None,
        advisory: None,
        attestation: None,
        runtime_budget: None,
        error: None,
    }
}

/// Structured, bounded recovery context derived from an RPC failure and its
/// governing state (#1948). Advice never grants authority or skips gates.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FailureRecovery {
    pub failure_class: &'static str,
    pub recovery_mode: &'static str,
    pub retry_safe: bool,
    pub authority_required: bool,
    pub readback_required: bool,
    pub blocker: Blocker,
    pub allowed_next_ops: Vec<AllowedOp>,
    pub context_capsule: ContextCapsule,
    pub details: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureClass {
    ResourceLimit,
    AuthorityRequired,
    UnknownOutcome,
    StaleState,
    TaskClaimConflict,
    WorkspaceCustody,
    SessionCustody,
    FailedProof,
    RetryablePreflight,
    InvalidInput,
    Unsupported,
}

impl FailureClass {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ResourceLimit => "resource_limit",
            Self::AuthorityRequired => "authority_required",
            Self::UnknownOutcome => "unknown_outcome_readback_required",
            Self::StaleState => "stale_state_reread_required",
            Self::TaskClaimConflict => "task_claim_conflict",
            Self::WorkspaceCustody => "workspace_custody_required",
            Self::SessionCustody => "session_custody_required",
            Self::FailedProof => "failed_proof_repair_required",
            Self::RetryablePreflight => "retryable_preflight_fault",
            Self::InvalidInput => "invalid_input",
            Self::Unsupported => "unsupported_no_recovery",
        }
    }

    const fn recovery_mode(self) -> &'static str {
        match self {
            Self::ResourceLimit => "review_capacity_or_account_limits",
            Self::AuthorityRequired => "principal_authority_required",
            Self::UnknownOutcome => "readback_before_retry",
            Self::StaleState => "reread_and_reconcile",
            Self::TaskClaimConflict => "inspect_canonical_claim",
            Self::WorkspaceCustody => "acquire_isolated_worktree",
            Self::SessionCustody => "acquire_session_or_awareness",
            Self::FailedProof => "repair_and_revalidate",
            Self::RetryablePreflight => "safe_read_retry",
            Self::InvalidInput => "fix_request_parameters",
            Self::Unsupported => "no_supported_recovery",
        }
    }
}

fn bounded_redacted_text(raw: &str, max_chars: usize) -> String {
    let redacted = crate::core::trace::redact_string(raw);
    let mut out = String::new();
    for (idx, ch) in redacted.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn contains_any(haystack_lc: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack_lc.contains(needle))
}

fn classify_failure(code: &str, message: &str, existing_blocker: Option<&Blocker>) -> FailureClass {
    let code_lc = code.to_ascii_lowercase();
    let msg_lc = message.to_ascii_lowercase();

    if code_lc == "task_claim_conflict" {
        return FailureClass::TaskClaimConflict;
    }

    // Unknown-after-send outcomes must never recommend blind mutation replay.
    if contains_any(
        &code_lc,
        &[
            "outcome_unknown",
            "cloud_outcome_unknown",
            "unknown_mutation_outcome",
            "restart_required",
            "unknown_outcome",
            "timeout_unknown_outcome",
            "cancelled_unknown_outcome",
            "idempotency_in_progress",
            "idempotency_conflict",
            "proof_observation_unrecorded",
            "proof_evidence_unreconciled",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "outcome is unknown",
            "uncertain write",
            "proof_observation_unrecorded",
            "cloud_outcome_unknown",
        ],
    ) {
        return FailureClass::UnknownOutcome;
    }

    // Usage and capacity limits must not be blindly retried or confused with
    // temporary service outages.
    if contains_any(
        &code_lc,
        &[
            "resource_limit",
            "quota_exceeded",
            "overage_cap_exhausted",
            "seat_capacity_exceeded",
            "repository_capacity_exhausted",
            "repository_reservation_exhausted",
        ],
    ) {
        return FailureClass::ResourceLimit;
    }

    // Principal/controller-only refusals must never suggest agent.init, validate loops,
    // or permission/bypass flags. Checked before FailedProof because validation reports
    // may embed these policy transition/controller blockers in their JSON message.
    if matches!(
        existing_blocker.map(|b| b.kind),
        Some(BlockerKind::Unauthorized)
    ) || contains_any(
        &code_lc,
        &[
            "unauthorized",
            "authorization_denied",
            "authentication_required",
            "auth_required",
            "revoked",
            "device_revoked",
            "expired_credential",
            "refresh_reuse_detected",
            "policy_denied",
            "human_authorization_required",
            "controller_contract_unsupported",
            "required_profile_downgrade",
            "policy_self_authorization_rejected",
            "admin_required",
            "owner_required",
            "admin_approval_required",
            "paid_seat_required",
            "mfa_step_up_required",
            "mfa_required",
            "repo_access_denied",
            "repository_denied",
            "repository_not_approved",
            "repository_access_denied",
            "seat_available_for_assignment",
            "provider_quarantined",
            "quarantined_provider_link",
            "scope_denied",
            "grant_revoked",
            "grant_expired",
            "payment_required",
            "signup_required",
            "entitlement_denied",
            "read_only_session_denied",
            "health_inspection_scope_denied",
            "cursor_scope_mismatch",
            "reference_redacted",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "controller_contract_unsupported",
            "required_profile_downgrade",
            "policy_self_authorization_rejected",
            "\"human_authorization_required\":true",
            "\"next_action\":\"request_human_authorization\"",
            "\"next_action\":\"obtain_supported_controller\"",
        ],
    ) {
        return FailureClass::AuthorityRequired;
    }

    if matches!(
        existing_blocker.map(|b| b.kind),
        Some(BlockerKind::ProtectedBranch | BlockerKind::WorkspaceRequired)
    ) || contains_any(
        &code_lc,
        &[
            "protected_branch",
            "worktree_isolation_required",
            "workspace_required",
            "scope_violation",
            "custody_required",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "protected branch",
            "isolated git worktree",
            "decapod-managed worktree",
            "outside an isolated .decapod/workspaces",
        ],
    ) {
        return FailureClass::WorkspaceCustody;
    }

    if contains_any(
        &code_lc,
        &[
            "stale",
            "state_conflict",
            "conflict",
            "revision_conflict",
            "version_conflict",
            "custody_conflict",
            "policy_template_conflict",
            "task_advanced_during_validation",
            "publication_material_base_changed",
            "policy_snapshot_stale",
            "validation_history_task_stale",
            "constitutional_awareness_stale",
            "stale_cursor",
            "cursor_expired",
            "cursor_version_mismatch",
            "snapshot_changed",
            "snapshot_stale",
            "generation_mismatch",
            "receipt_cursor_mismatch",
            "reference_expired",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "policy_snapshot_stale",
            "validation_history_task_stale",
            "task_advanced_during_validation",
            "publication_material_base_changed",
            "stale receipt",
            "stale epoch",
        ],
    ) {
        return FailureClass::StaleState;
    }

    if contains_any(
        &code_lc,
        &[
            "session_required",
            "session_invalid",
            "session_expired",
            "constitutional_awareness_required",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "session required",
            "session is missing",
            "session expired",
            "constitutional awareness",
        ],
    ) {
        return FailureClass::SessionCustody;
    }

    if matches!(
        existing_blocker.map(|b| b.kind),
        Some(BlockerKind::MissingProof)
    ) || contains_any(
        &code_lc,
        &[
            "validation_failed",
            "ci_local_validation_failed",
            "publication_not_ready",
            "proof_hook_failed",
            "missing_proof",
            "mandate_violation",
            "reference_digest_mismatch",
        ],
    ) {
        return FailureClass::FailedProof;
    }

    if contains_any(
        &code_lc,
        &[
            "inventory_unavailable",
            "health_store_unavailable",
            "health_store_uninitialized",
            "health_store_invalid",
            "observe_error",
            "offline",
            "provider_unavailable",
            "service_unavailable",
            "maintenance",
            "rate_limited",
            "retryable_read",
            "storage_contention",
            "storage_io",
            "database_busy",
            "storage_lock_timeout",
        ],
    ) || contains_any(
        &msg_lc,
        &[
            "database is locked",
            "storage_lock_timeout",
            "disk i/o error",
        ],
    ) {
        return FailureClass::RetryablePreflight;
    }

    if contains_any(
        &code_lc,
        &[
            "unknown_op",
            "capability_unsupported",
            "data_compact_cloud_unsupported",
            "health_inspection_cloud_unsupported",
            "context_budget_exceeded",
            "not_implemented",
            "rpc_request_budget",
        ],
    ) {
        return FailureClass::Unsupported;
    }

    if contains_any(
        &code_lc,
        &[
            "invalid_params",
            "invalid_entity",
            "unknown_section",
            "unknown_subsection",
            "negotiation_refused",
            "invalid_request",
            "inventory_parameters",
            "inventory_scope",
            "inventory_budget",
            "health_inspection_parameters",
            "health_inspection_invalid_limit",
            "health_inspection_invalid_state",
            "health_claim_ambiguous",
            "health_claim_not_found",
            "db_maintenance_parameters",
            "not_found",
        ],
    ) {
        return FailureClass::InvalidInput;
    }

    FailureClass::FailedProof
}

fn is_read_only_rpc_op(op: &str) -> bool {
    (op.starts_with("observe.") && op != "observe.ingest")
        || op.starts_with("inquisition.")
        || matches!(
            op,
            "workspace.status"
                | "workspace.storage"
                | "context.resolve"
                | "context.scope"
                | "context.capsule.query"
                | "context.evidence.query"
                | "context.bindings"
                | "constitution.get"
                | "constitution.links.query"
                | "constitution.links.navigate"
                | "constitution.overlay.status"
                | "constitution.provider.status"
                | "schema.get"
                | "store.query"
                | "data.database.inspect"
                | "health.inspect"
                | "health.list"
                | "interop.manifest"
                | "interop.negotiate"
                | "interop.project"
                | "interop.capability_contracts"
                | "interop.cloud_parity"
                | "interop.envelope.verify"
                | "interop.drift.check"
                | "interop.registry.query"
                | "interop.skills.select"
                | "interop.rules.evaluate"
                | "interop.rules.taxonomy"
                | "interop.overlap.classify"
                | "policy.grant.explain"
                | "recovery.plan"
                | "counterexample.evaluate"
                | "action.matrix"
                | "action.status"
                | "action.audit"
                | "secret.ref.list"
                | "secret.ref.inspect"
                | "secret.ref.drift"
                | "ext.verify"
                | "ext.lint"
                | "ext.admit"
                | "marketplace.search"
                | "marketplace.inspect"
                | "marketplace.library"
                | "marketplace.status"
                | "machines.status"
                | "machines.list"
                | "crypto.cbom"
                | "compliance.check"
                | "compliance.verify_pack"
                | "verify.lane.capabilities"
                | "verify.lane.inspect"
                | "verify.lane.replay"
                | "verify.envelope.evaluate"
                | "data_gov.evaluate"
                | "identity.authz.evaluate"
                | "verify.lane.formal"
                | "inquisition.simulate"
                | "maintenance.evaluate"
                | "attest.verify_upstream"
                | "cloud.orgs"
                | "cloud.projection.status"
                | "cloud.projection.readback"
                | "group.verify_receipt"
                | "supply_chain.verify"
                | "supply_chain.bind_runtime"
                | "fleet.capsule_drift"
                | "fleet.handoff.verify"
                | "fleet.postmortem.propose"
                | "delivery.policy.evaluate"
                | "delivery.executor.dispatch"
                | "delivery.readback.reconcile"
                | "delivery.receipt.verify"
                | "auth.status"
                | "auth.whoami"
                | "config.effective"
                | "peer.request.list"
                | "peer.gap.reconcile"
                | "peer.integration.evaluate"
                | "peer.state.recover"
        )
}

/// Derive accurate, bounded failure classification, blockers, governing context,
/// and lawful next operations from an RPC refusal or error (#1948).
pub fn derive_failure_recovery(
    op: &str,
    code: &str,
    message: &str,
    existing_blocker: Option<&Blocker>,
    mandates: &[Mandate],
) -> FailureRecovery {
    let class = classify_failure(code, message, existing_blocker);
    let code_lc = code.to_ascii_lowercase();
    let msg_lc = message.to_ascii_lowercase();
    let safe_msg = bounded_redacted_text(message, 400);

    let (derived_kind, default_hint, allowed_next_ops, evidence_required) = match class {
        FailureClass::ResourceLimit => (
            BlockerKind::ValidationFailed,
            "Usage or capacity limit reached; do not blindly retry. Review capacity or account management settings before retrying.",
            Vec::new(),
            "Updated capacity or account limit allocation outside automated retry",
        ),
        FailureClass::AuthorityRequired => {
            let hint = if contains_any(&msg_lc, &["controller_contract_unsupported"]) {
                "An independently supported validation controller is required for this repository contract; do not rerun or substitute manual builds."
            } else {
                "An externally enforced access, repository, seat, or credential boundary blocked this request outside automated agent retry."
            };
            (
                BlockerKind::Unauthorized,
                hint,
                Vec::new(),
                "External access authorization or supported controller",
            )
        }
        FailureClass::UnknownOutcome => {
            let readback = if op.starts_with("cloud.") {
                AllowedOp {
                    op: "cloud.orgs".to_string(),
                    reason: "Read back authoritative Darkmatter organization/repository state before any retry; do not blindly replay an uncertain write".to_string(),
                    required_params: vec![],
                }
            } else if op.starts_with("store.") {
                AllowedOp {
                    op: "store.query".to_string(),
                    reason: "Read back persisted store records to reconcile whether the mutation committed; do not blindly replay".to_string(),
                    required_params: vec!["entity".to_string()],
                }
            } else {
                AllowedOp {
                    op: "observe.timeline".to_string(),
                    reason: "Inspect recorded trajectory and event timeline to reconcile the uncertain outcome before retrying".to_string(),
                    required_params: vec![],
                }
            };
            (
                BlockerKind::Conflict,
                "Write or subprocess outcome is unknown after send; read back persisted state before any retry and never blind-replay.",
                vec![readback],
                "Authoritative readback confirming whether the prior operation committed or rolled back",
            )
        }
        FailureClass::StaleState => {
            let mut next_ops = vec![if op.starts_with("store.") {
                AllowedOp {
                    op: "store.query".to_string(),
                    reason: "Read fresh store state after revision or custody drift".to_string(),
                    required_params: vec!["entity".to_string()],
                }
            } else if op.starts_with("todo.") {
                AllowedOp {
                    op: "todo.list".to_string(),
                    reason: "Re-read current task revision and state before retrying conditional mutation".to_string(),
                    required_params: vec![],
                }
            } else if op == "state.resolve" || op == "state.diff" {
                AllowedOp {
                    op: "state.resolve".to_string(),
                    reason: "Re-resolve current repository state against the moved base"
                        .to_string(),
                    required_params: vec![],
                }
            } else {
                AllowedOp {
                    op: "observe.workspace".to_string(),
                    reason: "Read current worktree, commit, and custody state after drift"
                        .to_string(),
                    required_params: vec![],
                }
            }];
            if code_lc == "constitutional_awareness_stale" {
                next_ops = vec![
                    AllowedOp {
                        op: "agent.init".to_string(),
                        reason: "Re-initialize agent awareness for the active session token"
                            .to_string(),
                        required_params: vec![],
                    },
                    AllowedOp {
                        op: "context.resolve".to_string(),
                        reason: "Resolve applicable context for the refreshed awareness state"
                            .to_string(),
                        required_params: vec![],
                    },
                ];
            } else if !op.starts_with("store.") && !op.starts_with("cloud.") {
                next_ops.push(AllowedOp {
                    op: "validate.run".to_string(),
                    reason: "Re-run validation against the exact current candidate commit and accepted target".to_string(),
                    required_params: vec![],
                });
            }
            (
                BlockerKind::MissingProof,
                "Referenced proof, receipt, lease, or base commit is stale; read fresh state and revalidate the exact current candidate.",
                next_ops,
                "Fresh state read and new exact-commit validation receipt (old proof never carries forward)",
            )
        }
        FailureClass::TaskClaimConflict => (
            BlockerKind::Conflict,
            "Inspect the canonical claim refusal and current TODO state before attempting another claim.",
            Vec::new(),
            "Current TODO ownership, scope, and dependency evidence",
        ),
        FailureClass::WorkspaceCustody => {
            let kind = if code_lc.contains("protected") || msg_lc.contains("protected branch") {
                BlockerKind::ProtectedBranch
            } else {
                BlockerKind::WorkspaceRequired
            };
            (
                kind,
                "Mutations and worktree-scoped RPCs require an active claimed todo and an isolated worktree under .decapod/workspaces/*.",
                vec![
                    AllowedOp {
                        op: "workspace.status".to_string(),
                        reason: "Inspect current branch protection and worktree custody blockers".to_string(),
                        required_params: vec![],
                    },
                    AllowedOp {
                        op: "workspace.ensure".to_string(),
                        reason: "Create or enter an isolated todo-scoped worktree branch before retrying".to_string(),
                        required_params: vec!["branch".to_string()],
                    },
                ],
                "Claimed todo plus clean isolated worktree under .decapod/workspaces/*",
            )
        }
        FailureClass::SessionCustody => {
            let next_ops = if msg_lc.contains("constitution.get") && !msg_lc.contains("agent.init")
            {
                vec![
                    AllowedOp {
                        op: "constitution.get".to_string(),
                        reason: "Ingest core/KERNEL_ORIENTATION (or pinned Constitution provider) before mutating operations"
                            .to_string(),
                        required_params: vec!["section".to_string()],
                    },
                    AllowedOp {
                        op: "context.resolve".to_string(),
                        reason:
                            "Resolve applicable repository context after ingesting constitution"
                                .to_string(),
                        required_params: vec![],
                    },
                ]
            } else if msg_lc.contains("context.resolve") && !msg_lc.contains("agent.init") {
                vec![AllowedOp {
                    op: "context.resolve".to_string(),
                    reason: "Resolve applicable context before mutating operations".to_string(),
                    required_params: vec![],
                }]
            } else if msg_lc.contains("decapod validate")
                && msg_lc.contains("constitutional awareness")
            {
                vec![
                    AllowedOp {
                        op: "validate.run".to_string(),
                        reason:
                            "Run baseline validation before completing constitutional awareness"
                                .to_string(),
                        required_params: vec![],
                    },
                    AllowedOp {
                        op: "agent.init".to_string(),
                        reason: "Initialize agent awareness after acquiring session".to_string(),
                        required_params: vec![],
                    },
                ]
            } else {
                vec![AllowedOp {
                    op: "agent.init".to_string(),
                    reason: "Acquire an active Decapod session (`decapod session acquire`) and initialize agent context".to_string(),
                    required_params: vec![],
                }]
            };
            (
                BlockerKind::Unauthorized,
                "Active authenticated session and constitutional awareness are required before mutating operations.",
                next_ops,
                "Valid session token and completed constitutional awareness handshake",
            )
        }
        FailureClass::FailedProof => {
            let next_ops = vec![
                AllowedOp {
                    op: "observe.validation_plan".to_string(),
                    reason: "Inspect applicable validation gates and failed check details"
                        .to_string(),
                    required_params: vec![],
                },
                AllowedOp {
                    op: "specs.refresh".to_string(),
                    reason: "Refresh managed spec manifests after repairing source or living specs"
                        .to_string(),
                    required_params: vec![],
                },
                AllowedOp {
                    op: "validate.run".to_string(),
                    reason: "Re-run validation on the exact revised commit after repair"
                        .to_string(),
                    required_params: vec![],
                },
            ];
            (
                BlockerKind::ValidationFailed,
                "Validation or proof gate failed; inspect the failed checks, repair the root cause, checkpoint, and revalidate.",
                next_ops,
                "Passing validation run bound to the repaired candidate commit",
            )
        }
        FailureClass::RetryablePreflight => {
            let next_ops = if is_read_only_rpc_op(op) {
                vec![AllowedOp {
                    op: op.to_string(),
                    reason: "Temporary service or preflight interruption; safe to retry read-only operation after bounded retry window"
                        .to_string(),
                    required_params: vec![],
                }]
            } else {
                vec![AllowedOp {
                    op: "workspace.status".to_string(),
                    reason:
                        "Verify repository and service health before re-attempting the operation; existing Cloud binding and session are preserved"
                            .to_string(),
                    required_params: vec![],
                }]
            };
            (
                BlockerKind::ValidationFailed,
                "Temporary service unavailability, maintenance, or lock contention; committed backend and valid session are preserved. Wait for the bounded retry hint before retrying and never fall back to local SQLite or re-enroll.",
                next_ops,
                "Healthy read/preflight check after temporary service interruption or contention clears",
            )
        }
        FailureClass::InvalidInput => {
            let next_ops = if code_lc == "invalid_entity"
                && matches!(op, "store.upsert" | "store.query")
            {
                vec![AllowedOp {
                    op: "schema.get".to_string(),
                    reason: "Inspect supported entity schemas (todo, knowledge, decision) before retrying".to_string(),
                    required_params: vec!["entity".to_string()],
                }]
            } else if code_lc == "negotiation_refused" {
                vec![AllowedOp {
                    op: "interop.manifest".to_string(),
                    reason:
                        "Inspect supported operations and profile versions before renegotiating"
                            .to_string(),
                    required_params: vec![],
                }]
            } else if code_lc == "unknown_section" {
                vec![AllowedOp {
                    op: "context.resolve".to_string(),
                    reason: "Resolve valid constitution sections applicable to the current task"
                        .to_string(),
                    required_params: vec![],
                }]
            } else {
                Vec::new()
            };
            (
                BlockerKind::MissingAnswer,
                "Request parameters or target identifier are invalid; correct the request against the schema before retrying.",
                next_ops,
                "Valid request parameters matching the target schema",
            )
        }
        FailureClass::Unsupported => (
            BlockerKind::ValidationFailed,
            "Requested operation or capability is unsupported in this context; no automated recovery applies.",
            Vec::new(),
            "Supported operation or alternate non-unsupported workflow",
        ),
    };

    let blocker = existing_blocker.cloned().unwrap_or_else(|| Blocker {
        kind: derived_kind,
        message: safe_msg.clone(),
        resolve_hint: default_hint.to_string(),
    });

    let fragments: Vec<DocFragment> = mandates
        .iter()
        .take(3)
        .map(|m| m.fragment.clone())
        .collect();

    let mut standards = HashMap::new();
    standards.insert(
        "failure_class".to_string(),
        serde_json::json!(class.as_str()),
    );
    standards.insert(
        "recovery_mode".to_string(),
        serde_json::json!(class.recovery_mode()),
    );
    standards.insert(
        "retry_safe".to_string(),
        serde_json::json!(class == FailureClass::RetryablePreflight && is_read_only_rpc_op(op)),
    );
    standards.insert(
        "authority_required".to_string(),
        serde_json::json!(class == FailureClass::AuthorityRequired),
    );
    standards.insert(
        "readback_required".to_string(),
        serde_json::json!(class == FailureClass::UnknownOutcome),
    );
    standards.insert(
        "evidence_required".to_string(),
        serde_json::json!(evidence_required),
    );

    let spec_summary = bounded_redacted_text(
        &format!(
            "op={op}; code={code}; class={}; hint={}",
            class.as_str(),
            blocker.resolve_hint
        ),
        512,
    );

    let context_capsule = ContextCapsule {
        fragments,
        resolved_authority: vec![],
        authority_chain: None,
        spec: Some(spec_summary),
        architecture: None,
        security: None,
        standards: Some(standards),
    };

    let recovery_plan = (class != FailureClass::TaskClaimConflict).then(|| {
        let symptom = crate::core::recovery_plan::RefusalSymptom {
            code: code.to_string(),
            message: safe_msg.clone(),
            source: Some(format!("rpc.{op}")),
            current_revision: None,
            blocker: Some(blocker.clone()),
        };
        let input = crate::core::recovery_plan::build_recovery_input_from_symptoms(
            op,
            &[symptom],
            crate::core::recovery_plan::RecoveryBinding::default(),
        );
        crate::core::recovery_plan::solve_minimal_recovery_plan(&input)
    });

    let details = serde_json::json!({
        "failure_class": class.as_str(),
        "recovery_mode": class.recovery_mode(),
        "retry_safe": class == FailureClass::RetryablePreflight && is_read_only_rpc_op(op),
        "authority_required": class == FailureClass::AuthorityRequired,
        "readback_required": class == FailureClass::UnknownOutcome,
        "evidence_required": evidence_required,
        "recovery_plan": recovery_plan,
    });

    FailureRecovery {
        failure_class: class.as_str(),
        recovery_mode: class.recovery_mode(),
        retry_safe: class == FailureClass::RetryablePreflight && is_read_only_rpc_op(op),
        authority_required: class == FailureClass::AuthorityRequired,
        readback_required: class == FailureClass::UnknownOutcome,
        blocker,
        allowed_next_ops,
        context_capsule,
        details,
    }
}

/// Create a compound refusal RPC response carrying all observed blockers and a
/// deterministic minimal lawful recovery plan under existing authority (`#2011`).
///
/// Never grants authority, bypasses gates, or recommends blind write replay ahead
/// of unknown-effect readback reconciliation.
#[allow(clippy::too_many_arguments)]
pub fn compound_error_response(
    request_id: String,
    op: String,
    params: serde_json::Value,
    code: String,
    message: String,
    symptoms: Vec<crate::core::recovery_plan::RefusalSymptom>,
    binding: crate::core::recovery_plan::RecoveryBinding,
    mandates: Vec<Mandate>,
) -> RpcResponse {
    let timestamp = crate::core::time::now_epoch_z();
    let redacted_params = crate::core::cloud_admin::redact_json_value(&params);
    let inputs_hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_string(&redacted_params).unwrap_or_default())
    );
    let outputs_hash = format!("{:x}", sha2::Sha256::digest("error"));
    let safe_message = bounded_redacted_text(&message, 4096);

    let sanitized_symptoms: Vec<crate::core::recovery_plan::RefusalSymptom> = symptoms
        .into_iter()
        .map(|mut s| {
            s.message = bounded_redacted_text(&s.message, 400);
            s
        })
        .collect();

    let recovery_input = crate::core::recovery_plan::build_recovery_input_from_symptoms(
        &op,
        &sanitized_symptoms,
        binding,
    );
    let plan = crate::core::recovery_plan::solve_minimal_recovery_plan(&recovery_input);

    let blocked_by: Vec<Blocker> = sanitized_symptoms
        .iter()
        .map(|s| {
            let single = derive_failure_recovery(&op, &s.code, &s.message, s.blocker.as_ref(), &[]);
            single.blocker
        })
        .collect();

    let allowed_next_ops = plan.to_allowed_next_ops();

    let mut standards = HashMap::new();
    standards.insert(
        "recovery_disposition".to_string(),
        serde_json::json!(plan.disposition),
    );
    standards.insert(
        "grants_authority".to_string(),
        serde_json::json!(plan.grants_authority),
    );
    standards.insert(
        "authorizes_mutation".to_string(),
        serde_json::json!(plan.authorizes_mutation),
    );
    standards.insert(
        "complete_recovery_available".to_string(),
        serde_json::json!(plan.complete_recovery_available),
    );
    standards.insert(
        "human_authority_required".to_string(),
        serde_json::json!(plan.human_authority_required),
    );
    standards.insert(
        "irreducible_unknown".to_string(),
        serde_json::json!(plan.irreducible_unknown),
    );
    standards.insert("denied".to_string(), serde_json::json!(plan.denied));
    standards.insert(
        "reconcile_uncertain_effect".to_string(),
        serde_json::json!(plan.reconcile_uncertain_effect),
    );

    let fragments: Vec<DocFragment> = mandates
        .iter()
        .take(3)
        .map(|m| m.fragment.clone())
        .collect();

    let spec_summary = bounded_redacted_text(
        &format!(
            "op={op}; code={code}; compound_predicates={}; disposition={:?}",
            plan.blocking_predicates.len(),
            plan.disposition
        ),
        512,
    );

    let context_capsule = ContextCapsule {
        fragments,
        resolved_authority: vec![],
        authority_chain: None,
        spec: Some(spec_summary),
        architecture: None,
        security: None,
        standards: Some(standards),
    };

    let details = serde_json::json!({
        "compound_refusal": true,
        "disposition": plan.disposition,
        "grants_authority": plan.grants_authority,
        "authorizes_mutation": plan.authorizes_mutation,
        "complete_recovery_available": plan.complete_recovery_available,
        "human_authority_required": plan.human_authority_required,
        "irreducible_unknown": plan.irreducible_unknown,
        "denied": plan.denied,
        "reconcile_uncertain_effect": plan.reconcile_uncertain_effect,
        "recovery_plan": plan,
    });

    RpcResponse {
        id: request_id,
        success: false,
        receipt: Receipt {
            op,
            timestamp,
            inputs_hash,
            outputs_hash,
            touched_paths: vec![],
            governing_anchors: mandates.iter().map(|m| m.fragment.r#ref.clone()).collect(),
        },
        mandates,
        context_capsule: Some(context_capsule),
        result: None,
        allowed_next_ops,
        blocked_by,
        interlock: None,
        advisory: None,
        attestation: None,
        runtime_budget: None,
        error: Some(RpcError {
            code,
            message: safe_message,
            details: Some(details),
        }),
    }
}

/// Create an error response with derived governing context, blockers, and lawful next ops.
pub fn error_response(
    request_id: String,
    op: String,
    params: serde_json::Value,
    code: String,
    message: String,
    blocker: Option<Blocker>,
    mandates: Vec<Mandate>,
) -> RpcResponse {
    let timestamp = crate::core::time::now_epoch_z();
    let redacted_params = crate::core::cloud_admin::redact_json_value(&params);
    let inputs_hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_string(&redacted_params).unwrap_or_default())
    );
    let outputs_hash = format!("{:x}", sha2::Sha256::digest("error"));

    let recovery = derive_failure_recovery(&op, &code, &message, blocker.as_ref(), &mandates);
    let safe_message = bounded_redacted_text(&message, 4096);

    RpcResponse {
        id: request_id,
        success: false,
        receipt: Receipt {
            op,
            timestamp,
            inputs_hash,
            outputs_hash,
            touched_paths: vec![],
            governing_anchors: mandates.iter().map(|m| m.fragment.r#ref.clone()).collect(),
        },
        mandates,
        context_capsule: Some(recovery.context_capsule),
        result: None,
        allowed_next_ops: recovery.allowed_next_ops,
        blocked_by: vec![recovery.blocker],
        interlock: None,
        advisory: None,
        attestation: None,
        runtime_budget: None,
        error: Some(RpcError {
            code,
            message: safe_message,
            details: Some(recovery.details),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_response_distinguishes_failure_classes_without_speculative_agent_init() {
        let stale = error_response(
            "req-stale".into(),
            "validate.run".into(),
            serde_json::json!({}),
            "POLICY_SNAPSHOT_STALE".into(),
            "POLICY_SNAPSHOT_STALE: accepted base moved".into(),
            None,
            vec![],
        );
        assert_eq!(stale.blocked_by[0].kind, BlockerKind::MissingProof);
        assert!(
            stale.allowed_next_ops.iter().all(|a| a.op != "agent.init"),
            "stale proof must never suggest agent.init: {:?}",
            stale.allowed_next_ops
        );
        assert!(
            stale
                .allowed_next_ops
                .iter()
                .any(|a| a.op == "observe.workspace")
                && stale
                    .allowed_next_ops
                    .iter()
                    .any(|a| a.op == "validate.run")
        );
        let capsule = stale.context_capsule.expect("context_capsule present");
        assert_eq!(
            capsule.standards.unwrap()["failure_class"],
            serde_json::json!("stale_state_reread_required")
        );

        let failed_proof = error_response(
            "req-proof".into(),
            "validate.run".into(),
            serde_json::json!({}),
            "validation_failed".into(),
            "2 validation gate(s) failed".into(),
            None,
            vec![],
        );
        assert_eq!(
            failed_proof.blocked_by[0].kind,
            BlockerKind::ValidationFailed
        );
        assert!(
            failed_proof
                .allowed_next_ops
                .iter()
                .any(|a| a.op == "validate.run")
        );
        assert!(
            failed_proof
                .allowed_next_ops
                .iter()
                .all(|a| a.op != "agent.init")
        );

        let workspace = error_response(
            "req-ws".into(),
            "store.upsert".into(),
            serde_json::json!({}),
            "protected_branch".into(),
            "RPC op 'store.upsert' requires isolated git worktree; current checkout branch='master'".into(),
            None,
            vec![],
        );
        assert_eq!(workspace.blocked_by[0].kind, BlockerKind::ProtectedBranch);
        assert_eq!(
            workspace
                .allowed_next_ops
                .iter()
                .map(|a| a.op.as_str())
                .collect::<Vec<_>>(),
            vec!["workspace.status", "workspace.ensure"]
        );

        let authority = error_response(
            "req-auth".into(),
            "validate.run".into(),
            serde_json::json!({}),
            "publication_not_ready".into(),
            r#"{"blockers":[{"code":"POLICY_DENIED"}],"human_authorization_required":true}"#.into(),
            None,
            vec![],
        );
        assert_eq!(authority.blocked_by[0].kind, BlockerKind::Unauthorized);
        assert!(
            authority.allowed_next_ops.is_empty(),
            "principal-only refusal must have empty allowed_next_ops: {:?}",
            authority.allowed_next_ops
        );
        assert_eq!(
            authority.error.as_ref().unwrap().details.as_ref().unwrap()["authority_required"],
            serde_json::json!(true)
        );

        let contract_repair = error_response(
            "req-contract-repair".into(),
            "validate.run".into(),
            serde_json::json!({}),
            "accepted_repository_contract_changed".into(),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED: candidate weakened accepted required command"
                .into(),
            None,
            vec![],
        );
        assert_ne!(
            contract_repair.blocked_by[0].kind,
            BlockerKind::Unauthorized,
            "repository contract repair must not classify as human-authorization block"
        );

        let unknown_outcome = error_response(
            "req-uncertain".into(),
            "cloud.invites".into(),
            serde_json::json!({}),
            "outcome_unknown".into(),
            "Mutation failed after send; outcome is unknown".into(),
            None,
            vec![],
        );
        assert_eq!(unknown_outcome.blocked_by[0].kind, BlockerKind::Conflict);
        assert_eq!(
            unknown_outcome
                .allowed_next_ops
                .iter()
                .map(|a| a.op.as_str())
                .collect::<Vec<_>>(),
            vec!["cloud.orgs"]
        );
        assert_eq!(
            unknown_outcome
                .error
                .as_ref()
                .unwrap()
                .details
                .as_ref()
                .unwrap()["readback_required"],
            serde_json::json!(true)
        );

        let unsupported = error_response(
            "req-unsup".into(),
            "bogus.op".into(),
            serde_json::json!({}),
            "unknown_op".into(),
            "Unknown operation: bogus.op".into(),
            None,
            vec![],
        );
        assert!(unsupported.allowed_next_ops.is_empty());
        assert!(unsupported.context_capsule.is_some());

        let invalid_entity = error_response(
            "req-ent".into(),
            "store.upsert".into(),
            serde_json::json!({}),
            "invalid_entity".into(),
            "Invalid or missing entity: Some(\"bogus\")".into(),
            None,
            vec![],
        );
        assert_eq!(
            invalid_entity
                .allowed_next_ops
                .iter()
                .map(|a| a.op.as_str())
                .collect::<Vec<_>>(),
            vec!["schema.get"]
        );

        let retry_read = error_response(
            "req-retry".into(),
            "observe.workspace".into(),
            serde_json::json!({}),
            "observe_error".into(),
            "database is locked".into(),
            None,
            vec![],
        );
        assert_eq!(
            retry_read.error.as_ref().unwrap().details.as_ref().unwrap()["retry_safe"],
            serde_json::json!(true)
        );
        assert_eq!(retry_read.allowed_next_ops[0].op, "observe.workspace");
    }

    #[test]
    fn error_response_redacts_secret_tokens_in_message_and_capsule() {
        let resp = error_response(
            "req-secret".into(),
            "store.upsert".into(),
            serde_json::json!({ "token": "ghp_1234567890abcdef1234567890abcdef1234" }),
            "validation_failed".into(),
            "failed with bearer ghp_1234567890abcdef1234567890abcdef1234".into(),
            None,
            vec![],
        );
        let serialized = serde_json::to_string(&resp).unwrap();
        assert!(!serialized.contains("ghp_1234567890abcdef1234567890abcdef1234"));
    }
}
