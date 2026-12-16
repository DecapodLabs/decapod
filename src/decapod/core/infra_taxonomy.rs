//! Provider-Neutral Target Infrastructure Taxonomy (`decapod.infra.graph.v1`),
//! Infrastructure Drift Deltas (`decapod.infra.delta.v1`), Runtime Delivery
//! Attribution (`decapod.delivery-state.v1`), Release Trains
//! (`decapod.release-train.v1`), Governed Delivery Actions
//! (`decapod.delivery.action.v1`), and Reference Read-Only Provider Fixtures
//! (`DecapodLabs/decapod#2450`).
//!
//! All primitives enforce zero-secret metadata custody (`INV-ZERO-PLAINTEXT-SECRETS`),
//! explicit revision anchoring `(repo_id, commit_sha, hash_alg, branch, tag)`,
//! truthful `ObservationCoverage`, and strict `Enforced`-mode commit-anchored
//! validation proof gating before any non-observe delivery action.

use crate::core::action_admission::{ActionClass, EnforcementMode};
use crate::core::crypto_agility::{
    DualGitCommitAnchor, GitHashAlgorithm, encode_hex_lower, validate_git_oid,
};
use crate::core::secret_registry::detect_plaintext_secret_violation;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const INFRA_GRAPH_SCHEMA: &str = "decapod.infra.graph.v1";
pub const INFRA_DELTA_SCHEMA: &str = "decapod.infra.delta.v1";
pub const DELIVERY_STATE_SCHEMA: &str = "decapod.delivery-state.v1";
pub const RELEASE_TRAIN_SCHEMA: &str = "decapod.release-train.v1";
pub const DELIVERY_ACTION_SCHEMA: &str = "decapod.delivery.action.v1";

pub const MAX_ROLLOUT_WEIGHT_BPS: u16 = 10_000;

/// Truthful observation coverage state reported by any infrastructure provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationCoverage {
    Observed,
    Partial,
    Degraded,
    AuthExpired,
    PermissionDenied,
    Unconfigured,
}

impl ObservationCoverage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Partial => "partial",
            Self::Degraded => "degraded",
            Self::AuthExpired => "auth_expired",
            Self::PermissionDenied => "permission_denied",
            Self::Unconfigured => "unconfigured",
        }
    }

    pub const fn is_complete(self) -> bool {
        matches!(self, Self::Observed)
    }
}

/// Canonical 8 zero-secret target infrastructure primitives (`#2450`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfraPrimitiveKind {
    ProviderAccount,
    Environment,
    Workload,
    DataStore,
    EdgeRoute,
    DeploymentRevision,
    /// Stores key NAMES and opaque `secret_ref_id`s only — never plaintext values.
    SecretBinding,
    OperationalSignal,
}

/// Cross-cutting provider-neutral infrastructure taxonomy category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfraCategory {
    Compute,
    Datastore,
    Queue,
    EdgeCdn,
    Network,
    Identity,
    SecretStore,
    Observability,
    CiCd,
}

/// Single node in `decapod.infra.graph.v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfraNode {
    pub node_id: String,
    pub primitive: InfraPrimitiveKind,
    pub category: InfraCategory,
    pub provider: String,
    pub environment: String,
    pub display_name: String,
    #[serde(default)]
    pub secret_key_names: Vec<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

impl InfraNode {
    pub fn validate(&self) -> Result<(), String> {
        if self.node_id.trim().is_empty() || self.node_id.len() > 256 {
            return Err("INFRA_NODE_INVALID_ID: node_id must be 1..=256 chars".to_string());
        }
        if self.provider.trim().is_empty() || self.environment.trim().is_empty() {
            return Err(
                "INFRA_NODE_MISSING_CONTEXT: provider and environment required".to_string(),
            );
        }
        detect_plaintext_secret_violation("infra_node.node_id", &self.node_id)
            .map_err(|e| e.to_string())?;
        detect_plaintext_secret_violation("infra_node.display_name", &self.display_name)
            .map_err(|e| e.to_string())?;

        for key in &self.secret_key_names {
            if key.is_empty()
                || key.contains('=')
                || !key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err(format!(
                    "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION: SecretBinding key `{key}` must be a key name only"
                ));
            }
            detect_plaintext_secret_violation("infra_node.secret_key_names", key)
                .map_err(|e| e.to_string())?;
        }
        for (k, v) in &self.attributes {
            let kl = k.to_ascii_lowercase();
            if matches!(
                kl.as_str(),
                "value" | "secret_value" | "password" | "private_key" | "api_key" | "token" | "dsn"
            ) {
                return Err(format!(
                    "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION: forbidden secret attribute `{k}` in InfraNode `{}`",
                    self.node_id
                ));
            }
            detect_plaintext_secret_violation(&format!("infra_node.attributes.{k}"), v)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Typed directed edge between two infrastructure nodes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfraEdge {
    pub from_node_id: String,
    pub to_node_id: String,
    pub relation: String,
}

/// Provider-neutral target infrastructure graph (`decapod.infra.graph.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfraGraph {
    pub schema: String,
    pub provider_id: String,
    pub revision_anchor: DualGitCommitAnchor,
    pub coverage: ObservationCoverage,
    pub observed_at_epoch: u64,
    pub nodes: Vec<InfraNode>,
    pub edges: Vec<InfraEdge>,
    pub graph_digest_sha256: String,
}

impl InfraGraph {
    pub fn build(
        provider_id: impl Into<String>,
        revision_anchor: DualGitCommitAnchor,
        coverage: ObservationCoverage,
        observed_at_epoch: u64,
        mut nodes: Vec<InfraNode>,
        mut edges: Vec<InfraEdge>,
    ) -> Result<Self, String> {
        let provider_id = provider_id.into();
        if provider_id.trim().is_empty() {
            return Err("INFRA_GRAPH_EMPTY_PROVIDER: provider_id required".to_string());
        }
        revision_anchor.validate()?;
        for node in &nodes {
            node.validate()?;
        }
        nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        edges.sort();

        let node_ids: BTreeSet<&str> = nodes.iter().map(|n| n.node_id.as_str()).collect();
        if node_ids.len() != nodes.len() {
            return Err("INFRA_GRAPH_DUPLICATE_NODE_ID".to_string());
        }
        for edge in &edges {
            if !node_ids.contains(edge.from_node_id.as_str())
                || !node_ids.contains(edge.to_node_id.as_str())
            {
                return Err(format!(
                    "INFRA_GRAPH_DANGLING_EDGE: {} -> {}",
                    edge.from_node_id, edge.to_node_id
                ));
            }
        }

        let digest_payload = serde_json::json!({
            "schema": INFRA_GRAPH_SCHEMA,
            "provider_id": &provider_id,
            "revision_anchor": &revision_anchor,
            "coverage": coverage,
            "nodes": &nodes,
            "edges": &edges,
        });
        let graph_digest_sha256 = encode_hex_lower(&Sha256::digest(
            serde_json::to_vec(&digest_payload)
                .map_err(|e| format!("INFRA_GRAPH_SERIALIZE: {e}"))?,
        ));

        Ok(Self {
            schema: INFRA_GRAPH_SCHEMA.to_string(),
            provider_id,
            revision_anchor,
            coverage,
            observed_at_epoch,
            nodes,
            edges,
            graph_digest_sha256,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != INFRA_GRAPH_SCHEMA {
            return Err(format!(
                "INFRA_GRAPH_INVALID_SCHEMA: expected `{INFRA_GRAPH_SCHEMA}`, got `{}`",
                self.schema
            ));
        }
        let rebuilt = Self::build(
            self.provider_id.clone(),
            self.revision_anchor.clone(),
            self.coverage,
            self.observed_at_epoch,
            self.nodes.clone(),
            self.edges.clone(),
        )?;
        if rebuilt.graph_digest_sha256 != self.graph_digest_sha256 {
            return Err("INFRA_GRAPH_DIGEST_MISMATCH: graph_digest_sha256 tampered".to_string());
        }
        Ok(())
    }
}

/// Classification of an infrastructure drift event (`decapod.infra.delta.v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfraDriftKind {
    AddedInTarget,
    MissingFromTarget,
    AttributeDrifted,
    SecretBindingDrifted,
    CoverageIncomplete,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InfraDeltaEvent {
    pub node_id: String,
    pub drift_kind: InfraDriftKind,
    pub detail: String,
}

/// Deterministic infrastructure delta (`decapod.infra.delta.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfraDelta {
    pub schema: String,
    pub provider_id: String,
    pub expected_graph_digest: String,
    pub observed_graph_digest: String,
    pub observed_coverage: ObservationCoverage,
    pub clean: bool,
    pub events: Vec<InfraDeltaEvent>,
    pub delta_digest_sha256: String,
}

pub fn compute_infra_delta(
    expected: &InfraGraph,
    observed: &InfraGraph,
) -> Result<InfraDelta, String> {
    expected.validate()?;
    observed.validate()?;

    let mut events = Vec::new();
    if !observed.coverage.is_complete() {
        events.push(InfraDeltaEvent {
            node_id: "*".to_string(),
            drift_kind: InfraDriftKind::CoverageIncomplete,
            detail: format!(
                "target observation coverage is `{}`; clean parity cannot be asserted",
                observed.coverage.as_str()
            ),
        });
    }

    let exp_map: BTreeMap<&str, &InfraNode> = expected
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();
    let obs_map: BTreeMap<&str, &InfraNode> = observed
        .nodes
        .iter()
        .map(|n| (n.node_id.as_str(), n))
        .collect();

    for (id, exp_node) in &exp_map {
        match obs_map.get(id) {
            None => events.push(InfraDeltaEvent {
                node_id: (*id).to_string(),
                drift_kind: InfraDriftKind::MissingFromTarget,
                detail: format!(
                    "expected {:?} node `{id}` is absent from observed infrastructure",
                    exp_node.primitive
                ),
            }),
            Some(obs_node) => {
                if exp_node.secret_key_names != obs_node.secret_key_names {
                    events.push(InfraDeltaEvent {
                        node_id: (*id).to_string(),
                        drift_kind: InfraDriftKind::SecretBindingDrifted,
                        detail: format!(
                            "secret key binding drift on `{id}`: expected {:?}, observed {:?}",
                            exp_node.secret_key_names, obs_node.secret_key_names
                        ),
                    });
                }
                if exp_node.attributes != obs_node.attributes
                    || exp_node.primitive != obs_node.primitive
                    || exp_node.category != obs_node.category
                {
                    events.push(InfraDeltaEvent {
                        node_id: (*id).to_string(),
                        drift_kind: InfraDriftKind::AttributeDrifted,
                        detail: format!("node attributes or taxonomy drifted on `{id}`"),
                    });
                }
            }
        }
    }
    for id in obs_map.keys() {
        if !exp_map.contains_key(id) {
            events.push(InfraDeltaEvent {
                node_id: (*id).to_string(),
                drift_kind: InfraDriftKind::AddedInTarget,
                detail: format!("undeclared target node `{id}` observed outside desired graph"),
            });
        }
    }

    events.sort();
    let clean = events.is_empty();
    let delta_digest_sha256 = encode_hex_lower(&Sha256::digest(
        serde_json::to_vec(&(
            &expected.graph_digest_sha256,
            &observed.graph_digest_sha256,
            &events,
        ))
        .map_err(|e| format!("INFRA_DELTA_SERIALIZE: {e}"))?,
    ));

    Ok(InfraDelta {
        schema: INFRA_DELTA_SCHEMA.to_string(),
        provider_id: observed.provider_id.clone(),
        expected_graph_digest: expected.graph_digest_sha256.clone(),
        observed_graph_digest: observed.graph_digest_sha256.clone(),
        observed_coverage: observed.coverage,
        clean,
        events,
        delta_digest_sha256,
    })
}

/// Runtime attribution state (`decapod.delivery-state.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryState {
    pub schema: String,
    pub environment: String,
    pub revision_anchor: DualGitCommitAnchor,
    pub iac_rev: String,
    pub flag_state_digest: String,
    pub rollout_weight_bps: u16,
}

impl DeliveryState {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != DELIVERY_STATE_SCHEMA {
            return Err(format!(
                "DELIVERY_STATE_INVALID_SCHEMA: expected `{DELIVERY_STATE_SCHEMA}`"
            ));
        }
        if self.environment.trim().is_empty() || self.iac_rev.trim().is_empty() {
            return Err(
                "DELIVERY_STATE_MISSING_FIELDS: environment and iac_rev required".to_string(),
            );
        }
        self.revision_anchor.validate()?;
        if !self.flag_state_digest.starts_with("sha256:") || self.flag_state_digest.len() != 7 + 64
        {
            return Err(
                "DELIVERY_STATE_INVALID_FLAG_DIGEST: expected `sha256:<64 hex>`".to_string(),
            );
        }
        if self.rollout_weight_bps > MAX_ROLLOUT_WEIGHT_BPS {
            return Err(format!(
                "DELIVERY_STATE_INVALID_WEIGHT: rollout_weight_bps {} > {MAX_ROLLOUT_WEIGHT_BPS}",
                self.rollout_weight_bps
            ));
        }
        Ok(())
    }
}

/// Ordered release train across environments (`decapod.release-train.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseTrain {
    pub schema: String,
    pub train_id: String,
    pub stages: Vec<DeliveryState>,
}

impl ReleaseTrain {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != RELEASE_TRAIN_SCHEMA {
            return Err(format!(
                "RELEASE_TRAIN_INVALID_SCHEMA: expected `{RELEASE_TRAIN_SCHEMA}`"
            ));
        }
        if self.train_id.trim().is_empty() || self.stages.is_empty() {
            return Err(
                "RELEASE_TRAIN_EMPTY: train_id and at least one stage required".to_string(),
            );
        }
        for stage in &self.stages {
            stage.validate()?;
        }
        Ok(())
    }
}

/// Commit-anchored `decapod validate` proof receipt required before ANY
/// non-observe governed delivery action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitValidationProofReceipt {
    pub repo_id: String,
    pub commit_sha: String,
    pub hash_alg: GitHashAlgorithm,
    pub publication_ready: bool,
    pub receipt_digest_sha256: String,
    pub validated_at_epoch: u64,
}

/// Explicit policy/human approval reference bound to an exact governed delivery
/// action, target commit, and environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryApprovalRef {
    pub approval_id: String,
    pub approver_principal: String,
    pub action_class: ActionClass,
    pub target_commit_sha: String,
    pub target_environment: String,
    pub expires_at_epoch: u64,
}

/// Independent post-action readback receipt reconciling observed infrastructure
/// state after a governed delivery action executes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndependentReadbackReceipt {
    pub observer_id: String,
    pub observed_commit_sha: String,
    pub observed_hash_alg: GitHashAlgorithm,
    pub observed_environment: String,
    pub coverage: ObservationCoverage,
    pub matches_expected_state: bool,
    pub observed_at_epoch: u64,
}

/// Governed delivery action envelope (`decapod.delivery.action.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryActionEnvelope {
    pub schema: String,
    pub action_id: String,
    pub action_class: ActionClass,
    pub target_environment: String,
    pub target_anchor: DualGitCommitAnchor,
    pub enforcement_mode: EnforcementMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_proof: Option<CommitValidationProofReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_ref: Option<DeliveryApprovalRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_action_readback: Option<IndependentReadbackReceipt>,
    pub evaluated_at_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryActionVerdict {
    pub admitted: bool,
    pub reconciled: bool,
    pub reason_codes: Vec<String>,
    pub action_class: ActionClass,
    pub grants_readiness: bool,
}

/// Evaluate a `DeliveryActionEnvelope` fail-closed:
/// - `ReadOnly` observation needs no mutation proof or approval.
/// - Governed delivery action classes (`DeliveryRollback`,
///   `FeatureFlagKillSwitch`, `SecretRotationTrigger`, `ReleaseTrainPromote`)
///   strictly require:
///   1. `enforcement_mode == EnforcementMode::Enforced`
///   2. Commit-anchored `decapod validate` proof (`publication_ready == true`,
///      matching `repo_id` and exact `commit_sha`/`hash_alg`)
///   3. Non-expired explicit `DeliveryApprovalRef` bound to exact
///      `(action_class, target_commit_sha, target_environment)`
/// - `reconciled == true` ONLY when an `IndependentReadbackReceipt` proves
///   `coverage == Observed`, `matches_expected_state == true`, and exact
///   target commit + environment parity.
pub fn evaluate_delivery_action(envelope: &DeliveryActionEnvelope) -> DeliveryActionVerdict {
    let mut reasons = Vec::new();
    if envelope.schema != DELIVERY_ACTION_SCHEMA {
        reasons.push("DELIVERY_ACTION_INVALID_SCHEMA".to_string());
    }
    if envelope.action_id.trim().is_empty() || envelope.target_environment.trim().is_empty() {
        reasons.push("DELIVERY_ACTION_MISSING_IDENTITY".to_string());
    }
    if envelope.target_anchor.validate().is_err() {
        reasons.push("DELIVERY_ACTION_INVALID_GIT_ANCHOR".to_string());
    }

    if envelope.action_class == ActionClass::ReadOnly {
        return DeliveryActionVerdict {
            admitted: reasons.is_empty(),
            reconciled: reasons.is_empty(),
            reason_codes: reasons,
            action_class: envelope.action_class,
            grants_readiness: false,
        };
    }

    if !envelope.action_class.is_governed_delivery_action() {
        reasons.push("DELIVERY_ACTION_CLASS_UNSUPPORTED".to_string());
    }

    if envelope.enforcement_mode != EnforcementMode::Enforced {
        reasons.push("DELIVERY_ACTION_ENFORCED_MODE_REQUIRED".to_string());
    }

    match &envelope.validation_proof {
        None => reasons.push("DELIVERY_ACTION_VALIDATION_PROOF_REQUIRED".to_string()),
        Some(proof) => {
            if validate_git_oid(&proof.commit_sha, proof.hash_alg).is_err() {
                reasons.push("DELIVERY_ACTION_PROOF_INVALID_OID".to_string());
            }
            if !proof.publication_ready {
                reasons.push("DELIVERY_ACTION_PROOF_NOT_PUBLICATION_READY".to_string());
            }
            if proof.repo_id != envelope.target_anchor.repo_id
                || !envelope
                    .target_anchor
                    .matches_commit(&proof.commit_sha, proof.hash_alg)
            {
                reasons.push("DELIVERY_ACTION_PROOF_COMMIT_MISMATCH".to_string());
            }
            if proof.receipt_digest_sha256.len() != 64 {
                reasons.push("DELIVERY_ACTION_PROOF_DIGEST_INVALID".to_string());
            }
        }
    }

    match &envelope.approval_ref {
        None => reasons.push("DELIVERY_ACTION_APPROVAL_REQUIRED".to_string()),
        Some(approval) => {
            if approval.action_class != envelope.action_class
                || approval.target_environment != envelope.target_environment
            {
                reasons.push("DELIVERY_ACTION_APPROVAL_SCOPE_MISMATCH".to_string());
            }
            let commit_matches = envelope
                .target_anchor
                .matches_commit(&approval.target_commit_sha, GitHashAlgorithm::Sha1)
                || envelope
                    .target_anchor
                    .matches_commit(&approval.target_commit_sha, GitHashAlgorithm::Sha256);
            if !commit_matches {
                reasons.push("DELIVERY_ACTION_APPROVAL_COMMIT_MISMATCH".to_string());
            }
            if approval.expires_at_epoch <= envelope.evaluated_at_epoch {
                reasons.push("DELIVERY_ACTION_APPROVAL_EXPIRED".to_string());
            }
        }
    }

    let admitted = reasons.is_empty();
    let reconciled = admitted
        && match &envelope.post_action_readback {
            Some(rb) => {
                rb.coverage == ObservationCoverage::Observed
                    && rb.matches_expected_state
                    && rb.observed_environment == envelope.target_environment
                    && envelope
                        .target_anchor
                        .matches_commit(&rb.observed_commit_sha, rb.observed_hash_alg)
            }
            None => false,
        };

    DeliveryActionVerdict {
        admitted,
        reconciled,
        reason_codes: reasons,
        action_class: envelope.action_class,
        grants_readiness: false,
    }
}

/// Reference catalog entry for open-source read-only infrastructure adapters
/// with deterministic offline replay fixtures (`#2450`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceInfraProviderDescriptor {
    pub provider_id: String,
    pub tier: u8,
    pub display_name: String,
    pub categories: Vec<InfraCategory>,
    pub default_execution_mode: String,
    pub grants_readiness: bool,
    pub replay_fixture_available: bool,
}

/// Open-source Tier-1 and Tier-2 read-only infrastructure provider catalog.
pub fn reference_infra_provider_catalog() -> Vec<ReferenceInfraProviderDescriptor> {
    let entries: &[(&str, u8, &str, &[InfraCategory])] = &[
        (
            "aws",
            1,
            "Amazon Web Services",
            &[
                InfraCategory::Compute,
                InfraCategory::Datastore,
                InfraCategory::Queue,
                InfraCategory::Network,
                InfraCategory::Identity,
                InfraCategory::SecretStore,
            ],
        ),
        (
            "gcp",
            1,
            "Google Cloud Platform",
            &[
                InfraCategory::Compute,
                InfraCategory::Datastore,
                InfraCategory::Network,
                InfraCategory::Identity,
                InfraCategory::SecretStore,
            ],
        ),
        (
            "azure",
            1,
            "Microsoft Azure",
            &[
                InfraCategory::Compute,
                InfraCategory::Datastore,
                InfraCategory::Identity,
                InfraCategory::SecretStore,
            ],
        ),
        (
            "kubernetes",
            1,
            "Kubernetes / Helm / ArgoCD",
            &[
                InfraCategory::Compute,
                InfraCategory::Network,
                InfraCategory::CiCd,
            ],
        ),
        (
            "iac-hcl-pulumi",
            1,
            "Terraform / OpenTofu / Pulumi",
            &[
                InfraCategory::Compute,
                InfraCategory::Datastore,
                InfraCategory::Network,
            ],
        ),
        (
            "ci-runners",
            1,
            "GitHub Actions / Buildkite",
            &[InfraCategory::CiCd],
        ),
        (
            "cloudflare",
            2,
            "Cloudflare Workers & Edge",
            &[
                InfraCategory::EdgeCdn,
                InfraCategory::Compute,
                InfraCategory::Network,
            ],
        ),
        (
            "vercel",
            2,
            "Vercel Edge & Preview Deployments",
            &[InfraCategory::EdgeCdn, InfraCategory::Compute],
        ),
        (
            "supabase-paas",
            2,
            "Supabase Managed Postgres & Edge",
            &[InfraCategory::Datastore, InfraCategory::Compute],
        ),
        (
            "heroku",
            2,
            "Heroku Dynos & Add-ons",
            &[InfraCategory::Compute, InfraCategory::Datastore],
        ),
        (
            "fly-io",
            2,
            "Fly.io Machines & Anycast",
            &[InfraCategory::Compute, InfraCategory::EdgeCdn],
        ),
        (
            "observability",
            2,
            "Prometheus / Grafana / Datadog / OpenTelemetry",
            &[InfraCategory::Observability],
        ),
    ];

    entries
        .iter()
        .map(|(id, tier, name, cats)| ReferenceInfraProviderDescriptor {
            provider_id: (*id).to_string(),
            tier: *tier,
            display_name: (*name).to_string(),
            categories: cats.to_vec(),
            default_execution_mode: "read_only_observation".to_string(),
            grants_readiness: false,
            replay_fixture_available: true,
        })
        .collect()
}

/// Deterministic zero-secret offline replay fixture graph for any reference
/// provider in `reference_infra_provider_catalog()`.
pub fn build_reference_replay_fixture(
    provider_id: &str,
    anchor: DualGitCommitAnchor,
    observed_at_epoch: u64,
) -> Result<InfraGraph, String> {
    let catalog = reference_infra_provider_catalog();
    let Some(entry) = catalog.iter().find(|p| p.provider_id == provider_id) else {
        return Err(format!(
            "INFRA_PROVIDER_UNKNOWN: `{provider_id}` is not in the open reference catalog"
        ));
    };
    let primary_cat = entry
        .categories
        .first()
        .copied()
        .unwrap_or(InfraCategory::Compute);

    let nodes = vec![
        InfraNode {
            node_id: format!("{provider_id}:acct:primary"),
            primitive: InfraPrimitiveKind::ProviderAccount,
            category: InfraCategory::Identity,
            provider: provider_id.to_string(),
            environment: "global".to_string(),
            display_name: format!("{} Account", entry.display_name),
            secret_key_names: vec![],
            attributes: BTreeMap::from([("fixture".to_string(), "deterministic".to_string())]),
        },
        InfraNode {
            node_id: format!("{provider_id}:env:prod"),
            primitive: InfraPrimitiveKind::Environment,
            category: primary_cat,
            provider: provider_id.to_string(),
            environment: "prod".to_string(),
            display_name: "prod".to_string(),
            secret_key_names: vec![],
            attributes: BTreeMap::new(),
        },
        InfraNode {
            node_id: format!("{provider_id}:workload:api"),
            primitive: InfraPrimitiveKind::Workload,
            category: InfraCategory::Compute,
            provider: provider_id.to_string(),
            environment: "prod".to_string(),
            display_name: "api-service".to_string(),
            secret_key_names: vec![],
            attributes: BTreeMap::from([("replicas".to_string(), "2".to_string())]),
        },
        InfraNode {
            node_id: format!("{provider_id}:secret-binding:api"),
            primitive: InfraPrimitiveKind::SecretBinding,
            category: InfraCategory::SecretStore,
            provider: provider_id.to_string(),
            environment: "prod".to_string(),
            display_name: "api-secrets".to_string(),
            secret_key_names: vec!["DATABASE_URL".to_string(), "SIGNING_KEY_ID".to_string()],
            attributes: BTreeMap::from([(
                "secret_ref_id".to_string(),
                format!("sec_ref:{provider_id}/prod/api"),
            )]),
        },
        InfraNode {
            node_id: format!("{provider_id}:deploy:current"),
            primitive: InfraPrimitiveKind::DeploymentRevision,
            category: InfraCategory::CiCd,
            provider: provider_id.to_string(),
            environment: "prod".to_string(),
            display_name: "current-release".to_string(),
            secret_key_names: vec![],
            attributes: BTreeMap::from([(
                "commit".to_string(),
                anchor
                    .primary_oid()
                    .map(|(_, s)| s.to_string())
                    .unwrap_or_default(),
            )]),
        },
    ];

    let edges = vec![
        InfraEdge {
            from_node_id: format!("{provider_id}:acct:primary"),
            to_node_id: format!("{provider_id}:env:prod"),
            relation: "owns_environment".to_string(),
        },
        InfraEdge {
            from_node_id: format!("{provider_id}:env:prod"),
            to_node_id: format!("{provider_id}:workload:api"),
            relation: "hosts_workload".to_string(),
        },
        InfraEdge {
            from_node_id: format!("{provider_id}:workload:api"),
            to_node_id: format!("{provider_id}:secret-binding:api"),
            relation: "binds_secret_names".to_string(),
        },
        InfraEdge {
            from_node_id: format!("{provider_id}:deploy:current"),
            to_node_id: format!("{provider_id}:workload:api"),
            relation: "deployed_to".to_string(),
        },
    ];

    InfraGraph::build(
        provider_id,
        anchor,
        ObservationCoverage::Observed,
        observed_at_epoch,
        nodes,
        edges,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_anchor() -> DualGitCommitAnchor {
        DualGitCommitAnchor::dual(
            "DecapodLabs/decapod",
            "a".repeat(40),
            "b".repeat(64),
            Some("master".to_string()),
            Some("v0.193.0".to_string()),
        )
        .unwrap()
    }

    #[test]
    fn infra_graph_enforces_zero_plaintext_and_deterministic_deltas() {
        let g1 = build_reference_replay_fixture("aws", sample_anchor(), 1_700_000_000).unwrap();
        let g2 = build_reference_replay_fixture("aws", sample_anchor(), 1_700_000_000).unwrap();
        assert_eq!(g1.graph_digest_sha256, g2.graph_digest_sha256);

        let clean_delta = compute_infra_delta(&g1, &g2).unwrap();
        assert!(clean_delta.clean);

        // Mutate observed secret key names -> SecretBindingDrifted
        let mut drifted_nodes = g2.nodes.clone();
        drifted_nodes
            .iter_mut()
            .find(|n| n.primitive == InfraPrimitiveKind::SecretBinding)
            .unwrap()
            .secret_key_names
            .push("EXTRA_UNDECLARED_KEY".to_string());
        let g3 = InfraGraph::build(
            "aws",
            sample_anchor(),
            ObservationCoverage::Observed,
            1_700_000_010,
            drifted_nodes,
            g2.edges.clone(),
        )
        .unwrap();
        let drift = compute_infra_delta(&g1, &g3).unwrap();
        assert!(!drift.clean);
        assert!(
            drift
                .events
                .iter()
                .any(|e| e.drift_kind == InfraDriftKind::SecretBindingDrifted)
        );
    }

    #[test]
    fn delivery_action_requires_enforced_mode_validation_proof_and_approval() {
        let anchor = sample_anchor();
        let unverified = DeliveryActionEnvelope {
            schema: DELIVERY_ACTION_SCHEMA.to_string(),
            action_id: "act-1".to_string(),
            action_class: ActionClass::DeliveryRollback,
            target_environment: "prod".to_string(),
            target_anchor: anchor.clone(),
            enforcement_mode: EnforcementMode::Cooperative,
            validation_proof: None,
            approval_ref: None,
            post_action_readback: None,
            evaluated_at_epoch: 1_700_000_000,
        };
        let verdict = evaluate_delivery_action(&unverified);
        assert!(!verdict.admitted);
        assert!(!verdict.reconciled);
        assert!(!verdict.grants_readiness);
        assert!(
            verdict
                .reason_codes
                .contains(&"DELIVERY_ACTION_ENFORCED_MODE_REQUIRED".to_string())
        );
        assert!(
            verdict
                .reason_codes
                .contains(&"DELIVERY_ACTION_VALIDATION_PROOF_REQUIRED".to_string())
        );
        assert!(
            verdict
                .reason_codes
                .contains(&"DELIVERY_ACTION_APPROVAL_REQUIRED".to_string())
        );

        let admitted = DeliveryActionEnvelope {
            schema: DELIVERY_ACTION_SCHEMA.to_string(),
            action_id: "act-2".to_string(),
            action_class: ActionClass::ReleaseTrainPromote,
            target_environment: "prod".to_string(),
            target_anchor: anchor,
            enforcement_mode: EnforcementMode::Enforced,
            validation_proof: Some(CommitValidationProofReceipt {
                repo_id: "DecapodLabs/decapod".to_string(),
                commit_sha: "b".repeat(64),
                hash_alg: GitHashAlgorithm::Sha256,
                publication_ready: true,
                receipt_digest_sha256: "c".repeat(64),
                validated_at_epoch: 1_700_000_000,
            }),
            approval_ref: Some(DeliveryApprovalRef {
                approval_id: "appr-1".to_string(),
                approver_principal: "release-owner".to_string(),
                action_class: ActionClass::ReleaseTrainPromote,
                target_commit_sha: "b".repeat(64),
                target_environment: "prod".to_string(),
                expires_at_epoch: 1_700_003_600,
            }),
            post_action_readback: Some(IndependentReadbackReceipt {
                observer_id: "aws-readonly-observer".to_string(),
                observed_commit_sha: "b".repeat(64),
                observed_hash_alg: GitHashAlgorithm::Sha256,
                observed_environment: "prod".to_string(),
                coverage: ObservationCoverage::Observed,
                matches_expected_state: true,
                observed_at_epoch: 1_700_000_020,
            }),
            evaluated_at_epoch: 1_700_000_010,
        };
        let ok = evaluate_delivery_action(&admitted);
        assert!(ok.admitted);
        assert!(ok.reconciled);
        assert!(!ok.grants_readiness);
    }
}
