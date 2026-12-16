//! Human & Non-Human (Agent/Workload) principal identity contract,
//! compositional RBAC + ABAC + ReBAC authorization evaluator, and bidirectional
//! OIDC/SAML/SPIFFE/X.509 federation descriptor validation (#2456).
//!
//! Architectural invariants:
//! - **Distinct principal classes**: differentiates `Human` (federated IdP/SCIM,
//!   local developer, external auditor) vs `NonHumanAgent` (`agent_nhi`) vs
//!   `Workload` (`workload_nhi` / service relay).
//! - **Zero static keys for non-human principals**: `NonHumanAgent` and
//!   `Workload` principals MUST enforce `zero_static_keys == true`, reject
//!   static API keys / long-lived secrets, and operate strictly on short-lived
//!   time-bounded leases.
//! - **Instant monotonic revocation epoch fencing**: revoking a principal OR
//!   the human delegator immediately fences all delegated agent leases and
//!   authorizations fail-closed.
//! - **Fail-closed default-deny compositional RBAC + ABAC + ReBAC**: evaluates
//!   explicit role separation across `Org -> Unit -> Team -> RepoGroup -> Repo
//!   -> Environment -> Resource`, ABAC attribute constraints, ReBAC relation
//!   tuples (bounded traversal depth <= 4), and peer-approved JIT/break-glass
//!   tokens into `Allow | Deny | AbstainRequiresAuthority`.
//! - **Zero-secret bidirectional federation**: validates inbound OIDC/SAML/SCIM
//!   claims and outbound OIDC JWT / SPIFFE SVID claim bundles purely over
//!   metadata/digests — raw secrets, private keys, and static client secrets
//!   are strictly refused.

use crate::core::compositional_authority::ActorGrant;
use crate::core::model_assets;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Canonical principal contract schema (#2456).
pub const PRINCIPAL_CONTRACT_SCHEMA: &str = "decapod.principal.v1";
/// Alternate canonical identity principal schema alias (#2456).
pub const IDENTITY_PRINCIPAL_SCHEMA: &str = "decapod.identity.principal.v1";
/// Compositional RBAC/ABAC/ReBAC policy schema (#2456).
pub const AUTHZ_POLICY_SCHEMA: &str = "decapod.authz.policy.v1";
/// Bidirectional OIDC/SAML/SPIFFE/X.509 federation claims schema (#2456).
pub const FEDERATION_CLAIMS_SCHEMA: &str = "decapod.federation.claims.v1";

const MAX_REBAC_TRAVERSAL_DEPTH: usize = 4;

const ALLOWED_CRYPTO_ALGORITHMS: &[&str] = &[
    "ed25519",
    "ecdsa-p256",
    "ecdsa-p384",
    "rsa-pss-2048",
    "rsa-pss-3072",
    "ml-dsa-44",
    "ml-dsa-65",
    "ml-dsa-87",
    "slh-dsa-sha2-128s",
    "slh-dsa-sha2-256s",
    "hybrid-ed25519-ml-dsa-65",
];

/// Machine-readable violation emitted by principal, authz, or federation checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityViolation {
    pub code: String,
    pub subject: String,
    pub message: String,
}

/// Primary principal taxonomy (#2456).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalClass {
    Human,
    NonHumanAgent,
    Workload,
}

impl PrincipalClass {
    pub fn is_non_human(self) -> bool {
        matches!(self, Self::NonHumanAgent | Self::Workload)
    }
}

/// Origin classification for [`PrincipalClass::Human`] principals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanOrigin {
    FederatedIdpScim,
    LocalDeveloper,
    ExternalAuditor,
}

/// Credential mechanism backing a principal lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    OidcJwt,
    SpiffeSvid,
    X509Mtls,
    EphemeralSessionLease,
    /// Refused fail-closed for all non-human principals (`NonHumanAgent`/`Workload`).
    StaticApiKey,
}

/// Time-bounded short-lived lease bound to a principal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortLivedLease {
    pub lease_id: String,
    pub issued_at_unix: u64,
    pub expires_at_unix: u64,
    pub max_ttl_seconds: u64,
}

/// Explicit delegation chain from human principal to acting agent/workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationChain {
    pub delegated_by_human_principal: String,
    pub acting_agent_principal: String,
    pub task_id: String,
    pub commit_sha: String,
    pub delegator_revocation_epoch: u64,
    #[serde(default)]
    pub delegated_scopes: BTreeSet<String>,
}

/// Canonical principal descriptor (`decapod.principal.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalDescriptor {
    #[serde(default = "default_principal_schema")]
    pub schema_version: String,
    pub principal_id: String,
    pub class: PrincipalClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_origin: Option<HumanOrigin>,
    pub issuer: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spiffe_id: Option<String>,
    pub crypto_algorithm: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key_fingerprint: Option<String>,
    /// Mandatory `true` for `NonHumanAgent` and `Workload` principals.
    pub zero_static_keys: bool,
    pub credential_kind: CredentialKind,
    pub lease: ShortLivedLease,
    pub revocation_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_chain: Option<DelegationChain>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

fn default_principal_schema() -> String {
    PRINCIPAL_CONTRACT_SCHEMA.to_string()
}

/// Validation result for a [`PrincipalDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalValidationResult {
    pub schema_version: String,
    pub principal_id: String,
    pub class: PrincipalClass,
    pub valid: bool,
    pub zero_static_keys_enforced: bool,
    pub lease_active: bool,
    pub revocation_fenced: bool,
    pub violations: Vec<IdentityViolation>,
    pub principal_digest: String,
}

fn looks_like_raw_secret(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.contains("-----BEGIN")
        || trimmed.contains("PRIVATE KEY")
        || trimmed.starts_with("ghp_")
        || trimmed.starts_with("gho_")
        || trimmed.starts_with("github_pat_")
        || trimmed.starts_with("sk-")
        || trimmed.starts_with("AKIA")
        || trimmed.starts_with("xoxb-")
        || trimmed.to_ascii_lowercase().contains("client_secret=")
        || trimmed.to_ascii_lowercase().contains("bearer ")
}

/// Validate a SPIFFE URI (`spiffe://<trust-domain>/<workload-path>`).
pub fn is_valid_spiffe_id(uri: &str) -> bool {
    let Some(rest) = uri.strip_prefix("spiffe://") else {
        return false;
    };
    if rest.is_empty()
        || rest.contains('?')
        || rest.contains('#')
        || rest.chars().any(char::is_whitespace)
    {
        return false;
    }
    let mut parts = rest.split('/');
    let Some(trust_domain) = parts.next() else {
        return false;
    };
    if trust_domain.is_empty()
        || !trust_domain.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        })
    {
        return false;
    }
    let mut has_path_segment = false;
    for seg in parts {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
        {
            return false;
        }
        has_path_segment = true;
    }
    has_path_segment
}

fn sha256_prefixed_json<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(&bytes))
}

/// Validate a [`PrincipalDescriptor`] against current authoritative time,
/// monotonic revocation epoch floor, and revoked principal set.
pub fn validate_principal(
    principal: &PrincipalDescriptor,
    now_unix: u64,
    min_valid_revocation_epoch: u64,
    revoked_principals: &BTreeSet<String>,
) -> PrincipalValidationResult {
    let mut violations = Vec::new();
    let mut lease_active = true;
    let mut revocation_fenced = false;
    let mut zero_static_keys_enforced = true;

    if principal.schema_version != PRINCIPAL_CONTRACT_SCHEMA
        && principal.schema_version != IDENTITY_PRINCIPAL_SCHEMA
    {
        violations.push(IdentityViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            subject: principal.principal_id.clone(),
            message: format!(
                "expected '{}' or '{}', got '{}'",
                PRINCIPAL_CONTRACT_SCHEMA, IDENTITY_PRINCIPAL_SCHEMA, principal.schema_version
            ),
        });
    }

    if principal.principal_id.trim().is_empty()
        || principal.issuer.trim().is_empty()
        || principal.subject.trim().is_empty()
    {
        violations.push(IdentityViolation {
            code: "INCOMPLETE_PRINCIPAL_BINDING".to_string(),
            subject: principal.principal_id.clone(),
            message: "principal_id, issuer, and subject must all be non-empty".to_string(),
        });
    }

    if let Some(spiffe) = &principal.spiffe_id
        && !is_valid_spiffe_id(spiffe)
    {
        violations.push(IdentityViolation {
            code: "INVALID_SPIFFE_ID".to_string(),
            subject: principal.principal_id.clone(),
            message: format!("invalid SPIFFE URI '{}'", spiffe),
        });
    }

    let algo_lower = principal.crypto_algorithm.trim().to_ascii_lowercase();
    if !ALLOWED_CRYPTO_ALGORITHMS.contains(&algo_lower.as_str()) {
        violations.push(IdentityViolation {
            code: "UNSUPPORTED_OR_WEAK_CRYPTO_ALGORITHM".to_string(),
            subject: principal.principal_id.clone(),
            message: format!(
                "crypto_algorithm '{}' is not in the algorithm-agile allowlist",
                principal.crypto_algorithm
            ),
        });
    }

    if let Some(fp) = &principal.public_key_fingerprint
        && looks_like_raw_secret(fp)
    {
        violations.push(IdentityViolation {
            code: "RAW_SECRET_MATERIAL_FORBIDDEN".to_string(),
            subject: principal.principal_id.clone(),
            message: "public_key_fingerprint must contain metadata/thumbprint only, never private keys or secrets".to_string(),
        });
    }
    for (k, v) in &principal.attributes {
        if looks_like_raw_secret(v) || k.to_ascii_lowercase().contains("secret") {
            violations.push(IdentityViolation {
                code: "RAW_SECRET_MATERIAL_FORBIDDEN".to_string(),
                subject: format!("{}:{k}", principal.principal_id),
                message: format!(
                    "principal attribute '{k}' carries forbidden static secret material"
                ),
            });
        }
    }

    // Zero-static-keys mandate for NonHumanAgent and Workload principals.
    if principal.class.is_non_human()
        && (!principal.zero_static_keys
            || principal.credential_kind == CredentialKind::StaticApiKey)
    {
        zero_static_keys_enforced = false;
        violations.push(IdentityViolation {
            code: "STATIC_KEY_FORBIDDEN_FOR_NON_HUMAN".to_string(),
            subject: principal.principal_id.clone(),
            message: format!(
                "non-human principal '{}' ({:?}) MUST enforce zero_static_keys=true and refuse static API keys",
                principal.principal_id, principal.class
            ),
        });
    }

    // Short-lived time-bounded lease check.
    if principal.lease.lease_id.trim().is_empty()
        || principal.lease.max_ttl_seconds == 0
        || principal.lease.expires_at_unix <= principal.lease.issued_at_unix
    {
        lease_active = false;
        violations.push(IdentityViolation {
            code: "INVALID_LEASE_WINDOW".to_string(),
            subject: principal.principal_id.clone(),
            message: "principal lease must have non-empty lease_id, positive max_ttl_seconds, and expires_at_unix > issued_at_unix".to_string(),
        });
    } else {
        let ttl = principal
            .lease
            .expires_at_unix
            .saturating_sub(principal.lease.issued_at_unix);
        if ttl > principal.lease.max_ttl_seconds {
            lease_active = false;
            violations.push(IdentityViolation {
                code: "LEASE_TTL_EXCEEDS_MAX".to_string(),
                subject: principal.principal_id.clone(),
                message: format!(
                    "lease TTL {}s exceeds max_ttl_seconds {}s",
                    ttl, principal.lease.max_ttl_seconds
                ),
            });
        }
        if now_unix < principal.lease.issued_at_unix || now_unix >= principal.lease.expires_at_unix
        {
            lease_active = false;
            violations.push(IdentityViolation {
                code: "LEASE_EXPIRED_OR_NOT_YET_VALID".to_string(),
                subject: principal.principal_id.clone(),
                message: format!(
                    "authoritative now={} outside lease window [{}..{})",
                    now_unix, principal.lease.issued_at_unix, principal.lease.expires_at_unix
                ),
            });
        }
    }

    // Instant monotonic revocation epoch fencing.
    if principal.revocation_epoch < min_valid_revocation_epoch {
        revocation_fenced = true;
        violations.push(IdentityViolation {
            code: "REVOCATION_EPOCH_FENCED".to_string(),
            subject: principal.principal_id.clone(),
            message: format!(
                "principal revocation_epoch {} < min_valid_revocation_epoch {}",
                principal.revocation_epoch, min_valid_revocation_epoch
            ),
        });
    }
    if revoked_principals.contains(&principal.principal_id) {
        revocation_fenced = true;
        violations.push(IdentityViolation {
            code: "PRINCIPAL_REVOKED".to_string(),
            subject: principal.principal_id.clone(),
            message: format!(
                "principal '{}' is explicitly revoked",
                principal.principal_id
            ),
        });
    }

    // Explicit delegation chain checks (mandatory continuity + instant delegator revocation).
    if let Some(chain) = &principal.delegation_chain {
        if chain.delegated_by_human_principal.trim().is_empty()
            || chain.acting_agent_principal != principal.principal_id
            || chain.task_id.trim().is_empty()
            || !model_assets::valid_revision(&chain.commit_sha)
        {
            violations.push(IdentityViolation {
                code: "INVALID_DELEGATION_CHAIN".to_string(),
                subject: principal.principal_id.clone(),
                message: "delegation chain must bind non-empty human delegator, matching acting_agent_principal, task_id, and 40-char commit_sha".to_string(),
            });
        }
        if chain.delegator_revocation_epoch < min_valid_revocation_epoch
            || revoked_principals.contains(&chain.delegated_by_human_principal)
        {
            revocation_fenced = true;
            violations.push(IdentityViolation {
                code: "DELEGATOR_REVOKED_OR_FENCED".to_string(),
                subject: chain.delegated_by_human_principal.clone(),
                message: format!(
                    "delegating human principal '{}' is revoked or below revocation epoch {}",
                    chain.delegated_by_human_principal, min_valid_revocation_epoch
                ),
            });
        }
    } else if principal.class == PrincipalClass::NonHumanAgent {
        violations.push(IdentityViolation {
            code: "AGENT_DELEGATION_CHAIN_REQUIRED".to_string(),
            subject: principal.principal_id.clone(),
            message: "NonHumanAgent principals must present an explicit human delegation_chain"
                .to_string(),
        });
    }

    let valid = violations.is_empty();
    let principal_digest = sha256_prefixed_json(principal);

    PrincipalValidationResult {
        schema_version: PRINCIPAL_CONTRACT_SCHEMA.to_string(),
        principal_id: principal.principal_id.clone(),
        class: principal.class,
        valid,
        zero_static_keys_enforced,
        lease_active,
        revocation_fenced,
        violations,
        principal_digest,
    }
}

/// Hierarchical scope level (`Org -> Unit -> Team -> RepoGroup -> Repo -> Environment -> Resource`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeLevel {
    Org,
    Unit,
    Team,
    RepoGroup,
    Repo,
    Environment,
    Resource,
}

/// Hierarchical resource coordinate evaluated by RBAC/ABAC/ReBAC rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HierarchicalScope {
    pub org: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
}

impl HierarchicalScope {
    /// Returns `true` if `self` is an ancestor or exact match of `target`.
    pub fn covers(&self, target: &HierarchicalScope) -> bool {
        if self.org != "*" && self.org != target.org {
            return false;
        }
        let pairs = [
            (&self.unit, &target.unit),
            (&self.team, &target.team),
            (&self.repo_group, &target.repo_group),
            (&self.repo, &target.repo),
            (&self.environment, &target.environment),
            (&self.resource, &target.resource),
        ];
        for (rule_seg, target_seg) in pairs {
            if let Some(expected) = rule_seg
                && expected != "*"
                && target_seg.as_deref() != Some(expected.as_str())
            {
                return false;
            }
        }
        true
    }
}

/// Explicit separated roles across enterprise engineering custody (#2456).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalRole {
    Contributor,
    ReadOnlyOverseer,
    EnvironmentSreOperator,
    SecurityCbomReviewer,
    ExternalAuditor,
    ZeroDataDirectoryAdmin,
    Custom(String),
}

impl CanonicalRole {
    /// Separation-of-duties prohibition matrix.
    pub fn prohibits_action(&self, action: &str) -> Option<&'static str> {
        let lower = action.trim().to_ascii_lowercase();
        match self {
            Self::ReadOnlyOverseer | Self::ExternalAuditor => {
                if lower.contains("write")
                    || lower.contains("mutate")
                    || lower.contains("deploy")
                    || lower.contains("promote")
                    || lower.contains("delete")
                    || lower.contains("approve")
                {
                    return Some(
                        "read-only overseer/external auditor roles cannot perform mutating or approval actions",
                    );
                }
                None
            }
            Self::ZeroDataDirectoryAdmin => {
                if lower.starts_with("source.")
                    || lower.contains("repo.read")
                    || lower.contains("code.read")
                    || lower.contains("artifact.read")
                {
                    return Some(
                        "zero-data directory admin cannot access repository source or artifact payloads",
                    );
                }
                None
            }
            _ => None,
        }
    }
}

/// Policy rule effect for compositional RBAC/ABAC/ReBAC evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEffect {
    Allow,
    Deny,
    RequiresHumanAuthority,
}

/// RBAC role binding scoped to a hierarchical coordinate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RbacBinding {
    pub binding_id: String,
    pub principal_id: String,
    pub role: CanonicalRole,
    pub scope: HierarchicalScope,
    pub actions: BTreeSet<String>,
    pub effect: PolicyEffect,
}

/// Attribute comparison operator for ABAC constraints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbacOperator {
    Equals,
    NotEquals,
    InSet,
    NotInSet,
    GteU64,
    LteU64,
}

/// ABAC attribute constraint evaluated over principal + context attributes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbacRule {
    pub rule_id: String,
    pub attribute_key: String,
    pub operator: AbacOperator,
    pub expected_values: Vec<String>,
    /// Effect when constraint is NOT satisfied (`Deny` or `RequiresHumanAuthority`).
    pub on_mismatch: PolicyEffect,
}

/// ReBAC directed relationship tuple `(subject, relation, object)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RebacTuple {
    pub subject: String,
    pub relation: String,
    pub object: String,
}

/// ReBAC requirement checked for a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebacRequirement {
    pub relation: String,
    pub object: String,
}

/// Time-boxed, peer-approved Just-In-Time (JIT) / Break-Glass elevation token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JitElevationToken {
    pub token_id: String,
    pub principal_id: String,
    pub elevated_role: CanonicalRole,
    pub target_scope: HierarchicalScope,
    pub reason: String,
    pub peer_approver_principal_id: String,
    pub issued_at_unix: u64,
    pub expires_at_unix: u64,
    pub max_ttl_seconds: u64,
    pub post_action_audit_receipt_required: bool,
}

/// Compositional RBAC + ABAC + ReBAC authorization policy (`decapod.authz.policy.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalAuthzPolicy {
    #[serde(default = "default_authz_schema")]
    pub schema_version: String,
    pub min_valid_revocation_epoch: u64,
    #[serde(default)]
    pub revoked_principals: BTreeSet<String>,
    #[serde(default)]
    pub rbac_bindings: Vec<RbacBinding>,
    #[serde(default)]
    pub abac_rules: Vec<AbacRule>,
    #[serde(default)]
    pub rebac_tuples: Vec<RebacTuple>,
    #[serde(default)]
    pub required_rebac: Vec<RebacRequirement>,
}

fn default_authz_schema() -> String {
    AUTHZ_POLICY_SCHEMA.to_string()
}

/// Authorization request evaluated against [`CompositionalAuthzPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalAuthzRequest {
    pub principal: PrincipalDescriptor,
    pub action: String,
    pub target_scope: HierarchicalScope,
    pub now_unix: u64,
    #[serde(default)]
    pub request_attributes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jit_elevation: Option<JitElevationToken>,
    pub policy: CompositionalAuthzPolicy,
}

/// Fail-closed 3-state compositional authorization verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthzDecision {
    Allow,
    Deny,
    AbstainRequiresAuthority,
}

/// Deterministic evaluation verdict for [`CompositionalAuthzRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionalAuthzVerdict {
    pub schema_version: String,
    pub decision: AuthzDecision,
    pub principal_id: String,
    pub action: String,
    pub matched_rbac_bindings: Vec<String>,
    pub rbac_satisfied: bool,
    pub abac_satisfied: bool,
    pub rebac_satisfied: bool,
    pub jit_elevation_applied: bool,
    pub post_action_audit_required: bool,
    pub violations: Vec<IdentityViolation>,
    pub verdict_digest: String,
}

fn evaluate_abac_rule(rule: &AbacRule, attrs: &BTreeMap<String, String>) -> bool {
    let observed = attrs.get(&rule.attribute_key).map(String::as_str);
    match rule.operator {
        AbacOperator::Equals => {
            matches!((observed, rule.expected_values.first()), (Some(obs), Some(exp)) if obs == exp)
        }
        AbacOperator::NotEquals => {
            matches!((observed, rule.expected_values.first()), (Some(obs), Some(exp)) if obs != exp)
        }
        AbacOperator::InSet => {
            observed.is_some_and(|obs| rule.expected_values.iter().any(|v| v == obs))
        }
        AbacOperator::NotInSet => {
            observed.is_some_and(|obs| !rule.expected_values.iter().any(|v| v == obs))
        }
        AbacOperator::GteU64 => {
            match (
                observed.and_then(|s| s.parse::<u64>().ok()),
                rule.expected_values
                    .first()
                    .and_then(|s| s.parse::<u64>().ok()),
            ) {
                (Some(obs), Some(exp)) => obs >= exp,
                _ => false,
            }
        }
        AbacOperator::LteU64 => {
            match (
                observed.and_then(|s| s.parse::<u64>().ok()),
                rule.expected_values
                    .first()
                    .and_then(|s| s.parse::<u64>().ok()),
            ) {
                (Some(obs), Some(exp)) => obs <= exp,
                _ => false,
            }
        }
    }
}

/// Bounded BFS over ReBAC relation tuples (max depth 4, cycle-safe) checking
/// whether `subject` holds `relation` directly or transitively via `"member_of"`
/// to `object`.
fn rebac_holds(tuples: &[RebacTuple], subject: &str, relation: &str, object: &str) -> bool {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((subject.to_string(), 0usize));
    visited.insert(subject.to_string());

    while let Some((current, depth)) = queue.pop_front() {
        for tuple in tuples {
            if tuple.subject == current && tuple.relation == relation && tuple.object == object {
                return true;
            }
            if depth < MAX_REBAC_TRAVERSAL_DEPTH
                && tuple.subject == current
                && tuple.relation == "member_of"
                && visited.insert(tuple.object.clone())
            {
                queue.push_back((tuple.object.clone(), depth + 1));
            }
        }
    }
    false
}

/// Evaluate a compositional RBAC + ABAC + ReBAC authorization request
/// fail-closed (default-deny when no explicit allow matches).
pub fn evaluate_compositional_authz(req: &CompositionalAuthzRequest) -> CompositionalAuthzVerdict {
    let mut violations = Vec::new();

    // 1. Validate principal contract (zero static keys on NHI, lease expiry, revocation epoch, delegation).
    let principal_res = validate_principal(
        &req.principal,
        req.now_unix,
        req.policy.min_valid_revocation_epoch,
        &req.policy.revoked_principals,
    );
    violations.extend(principal_res.violations.clone());

    // 2. Delegation narrowing: NonHumanAgent cannot act outside delegated_scopes.
    if let Some(chain) = &req.principal.delegation_chain
        && !chain.delegated_scopes.contains(&req.action)
        && !chain.delegated_scopes.contains("*")
    {
        violations.push(IdentityViolation {
            code: "DELEGATION_SCOPE_ESCALATION".to_string(),
            subject: req.principal.principal_id.clone(),
            message: format!(
                "action '{}' is outside delegated_scopes for acting agent '{}'",
                req.action, req.principal.principal_id
            ),
        });
    }

    // 3. Validate optional JIT / Break-Glass elevation token.
    let mut jit_elevation_applied = false;
    let mut post_action_audit_required = false;
    let mut effective_jit_role: Option<&CanonicalRole> = None;

    if let Some(jit) = &req.jit_elevation {
        let mut jit_ok = true;
        if jit.principal_id != req.principal.principal_id {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_PRINCIPAL_MISMATCH".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT elevation token principal_id does not match acting principal"
                    .to_string(),
            });
        }
        if jit.peer_approver_principal_id.trim().is_empty()
            || jit.peer_approver_principal_id == req.principal.principal_id
        {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_SELF_APPROVAL_FORBIDDEN".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT/break-glass elevation requires an independent peer approver"
                    .to_string(),
            });
        }
        if req
            .policy
            .revoked_principals
            .contains(&jit.peer_approver_principal_id)
        {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_APPROVER_REVOKED".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT peer approver is revoked".to_string(),
            });
        }
        if jit.reason.trim().is_empty() {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_REASON_REQUIRED".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT elevation token must include a non-empty reason".to_string(),
            });
        }
        if !jit.post_action_audit_receipt_required {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_AUDIT_RECEIPT_REQUIRED".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT elevation must mandate post_action_audit_receipt_required = true"
                    .to_string(),
            });
        }
        let ttl = jit.expires_at_unix.saturating_sub(jit.issued_at_unix);
        if jit.expires_at_unix <= jit.issued_at_unix
            || ttl > jit.max_ttl_seconds
            || req.now_unix < jit.issued_at_unix
            || req.now_unix >= jit.expires_at_unix
        {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_TOKEN_EXPIRED_OR_INVALID_TTL".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT elevation token is expired or exceeds max_ttl_seconds".to_string(),
            });
        }
        if !jit.target_scope.covers(&req.target_scope) {
            jit_ok = false;
            violations.push(IdentityViolation {
                code: "JIT_SCOPE_MISMATCH".to_string(),
                subject: jit.token_id.clone(),
                message: "JIT elevation token target_scope does not cover requested scope"
                    .to_string(),
            });
        }
        if jit_ok {
            jit_elevation_applied = true;
            post_action_audit_required = true;
            effective_jit_role = Some(&jit.elevated_role);
        }
    }

    // 4. Evaluate RBAC layer (deny overrides, separation of duties, explicit allow required).
    let mut matched_rbac_bindings = Vec::new();
    let mut rbac_explicit_deny = false;
    let mut rbac_requires_authority = false;
    let mut rbac_allowed = false;

    for binding in &req.policy.rbac_bindings {
        if binding.principal_id != req.principal.principal_id {
            continue;
        }
        if !binding.scope.covers(&req.target_scope) {
            continue;
        }
        if !binding.actions.contains(&req.action) && !binding.actions.contains("*") {
            continue;
        }
        matched_rbac_bindings.push(binding.binding_id.clone());

        if let Some(reason) = binding.role.prohibits_action(&req.action) {
            rbac_explicit_deny = true;
            violations.push(IdentityViolation {
                code: "ROLE_SEPARATION_VIOLATION".to_string(),
                subject: binding.binding_id.clone(),
                message: reason.to_string(),
            });
            continue;
        }

        match binding.effect {
            PolicyEffect::Deny => {
                rbac_explicit_deny = true;
                violations.push(IdentityViolation {
                    code: "RBAC_EXPLICIT_DENY".to_string(),
                    subject: binding.binding_id.clone(),
                    message: format!("explicit RBAC deny binding '{}'", binding.binding_id),
                });
            }
            PolicyEffect::RequiresHumanAuthority => {
                rbac_requires_authority = true;
            }
            PolicyEffect::Allow => {
                rbac_allowed = true;
            }
        }
    }

    // Valid JIT break-glass role can satisfy a role/authority gate if it does not violate separation of duties.
    if let Some(jit_role) = effective_jit_role {
        if let Some(reason) = jit_role.prohibits_action(&req.action) {
            rbac_explicit_deny = true;
            violations.push(IdentityViolation {
                code: "ROLE_SEPARATION_VIOLATION".to_string(),
                subject: "jit_elevation".to_string(),
                message: reason.to_string(),
            });
        } else {
            rbac_allowed = true;
            rbac_requires_authority = false;
        }
    }

    let rbac_satisfied = rbac_allowed && !rbac_explicit_deny;

    // 5. Evaluate ABAC constraints over combined principal + request attributes.
    let mut merged_attrs = req.principal.attributes.clone();
    for (k, v) in &req.request_attributes {
        merged_attrs.insert(k.clone(), v.clone());
    }
    let mut abac_denied = false;
    let mut abac_requires_authority = false;

    for rule in &req.policy.abac_rules {
        if !evaluate_abac_rule(rule, &merged_attrs) {
            match rule.on_mismatch {
                PolicyEffect::RequiresHumanAuthority => {
                    abac_requires_authority = true;
                }
                PolicyEffect::Deny | PolicyEffect::Allow => {
                    abac_denied = true;
                    violations.push(IdentityViolation {
                        code: "ABAC_CONDITION_UNMET".to_string(),
                        subject: rule.rule_id.clone(),
                        message: format!(
                            "ABAC rule '{}' failed for attribute '{}'",
                            rule.rule_id, rule.attribute_key
                        ),
                    });
                }
            }
        }
    }
    let abac_satisfied = !abac_denied && !abac_requires_authority;

    // 6. Evaluate ReBAC required relation tuples.
    let mut rebac_satisfied = true;
    for req_rel in &req.policy.required_rebac {
        if !rebac_holds(
            &req.policy.rebac_tuples,
            &req.principal.principal_id,
            &req_rel.relation,
            &req_rel.object,
        ) {
            rebac_satisfied = false;
            violations.push(IdentityViolation {
                code: "REBAC_RELATION_UNMET".to_string(),
                subject: req.principal.principal_id.clone(),
                message: format!(
                    "principal '{}' lacks ReBAC relation '{}' on '{}'",
                    req.principal.principal_id, req_rel.relation, req_rel.object
                ),
            });
        }
    }

    // 7. Compositional fail-closed decision (Deny > AbstainRequiresAuthority > Allow; Default-Deny).
    let decision =
        if !violations.is_empty() || rbac_explicit_deny || abac_denied || !rebac_satisfied {
            AuthzDecision::Deny
        } else if rbac_requires_authority || abac_requires_authority {
            AuthzDecision::AbstainRequiresAuthority
        } else if rbac_satisfied && abac_satisfied && rebac_satisfied {
            AuthzDecision::Allow
        } else {
            violations.push(IdentityViolation {
                code: "DEFAULT_DENY_NO_MATCHING_ALLOW".to_string(),
                subject: req.principal.principal_id.clone(),
                message: format!(
                    "fail-closed default-deny: no RBAC allow binding matched action '{}' for '{}'",
                    req.action, req.principal.principal_id
                ),
            });
            AuthzDecision::Deny
        };

    let verdict_digest = sha256_prefixed_json(&(
        &req.principal.principal_id,
        &req.action,
        &req.target_scope,
        decision,
        &violations,
    ));

    CompositionalAuthzVerdict {
        schema_version: AUTHZ_POLICY_SCHEMA.to_string(),
        decision,
        principal_id: req.principal.principal_id.clone(),
        action: req.action.clone(),
        matched_rbac_bindings,
        rbac_satisfied,
        abac_satisfied,
        rebac_satisfied,
        jit_elevation_applied,
        post_action_audit_required,
        violations,
        verdict_digest,
    }
}

/// Scope projection inputs for [`principal_to_actor_grant`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActorGrantScope {
    pub repo_id: String,
    pub tenant_id: String,
    pub allowed_ops: BTreeSet<String>,
    pub allowed_paths: BTreeSet<String>,
    pub allowed_tools: BTreeSet<String>,
    pub org_restricted_paths: BTreeSet<String>,
}

/// Bridge helper converting a validated [`PrincipalDescriptor`] + scope into
/// Decapod's existing [`ActorGrant`] without mutating `compositional_authority.rs`.
pub fn principal_to_actor_grant(
    principal: &PrincipalDescriptor,
    validation: &PrincipalValidationResult,
    scope: ActorGrantScope,
) -> ActorGrant {
    ActorGrant {
        principal_id: principal.principal_id.clone(),
        repo_id: scope.repo_id,
        tenant_id: scope.tenant_id,
        allowed_ops: scope.allowed_ops,
        allowed_paths: scope.allowed_paths,
        allowed_tools: scope.allowed_tools,
        org_restricted_paths: scope.org_restricted_paths,
        revoked: !validation.valid || validation.revocation_fenced || !validation.lease_active,
    }
}

/// Supported bidirectional federation protocols (#2456).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FederationProtocol {
    Oidc,
    Saml,
    Spiffe,
    X509,
}

/// Direction of federation claim exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FederationDirection {
    Inbound,
    Outbound,
}

/// Inbound external IdP / SCIM / SPIFFE / X.509 claims metadata descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundFederationDescriptor {
    pub protocol: FederationProtocol,
    pub issuer: String,
    pub audience: String,
    pub subject: String,
    #[serde(default)]
    pub groups: BTreeSet<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    pub issued_at_unix: u64,
    pub expires_at_unix: u64,
    pub trust_anchor_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_directory_id: Option<String>,
}

/// Outbound short-lived OIDC JWT / SPIFFE SVID claim bundle binding every
/// human or agent action to immutable repository & task provenance (#2456).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundFederationClaims {
    pub protocol: FederationProtocol,
    pub principal_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegating_human_id: Option<String>,
    pub decapod_task_id: String,
    pub repo_id: String,
    pub commit_sha: String,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spiffe_id: Option<String>,
    pub audience: String,
    pub issued_at_unix: u64,
    pub expires_at_unix: u64,
    pub max_ttl_seconds: u64,
}

/// Bidirectional federation descriptor envelope (`decapod.federation.claims.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "direction", rename_all = "snake_case")]
pub enum FederationDescriptor {
    Inbound(InboundFederationDescriptor),
    Outbound(OutboundFederationClaims),
}

/// Validation verdict for a [`FederationDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FederationValidationResult {
    pub schema_version: String,
    pub direction: FederationDirection,
    pub protocol: FederationProtocol,
    pub valid: bool,
    pub zero_static_secrets_verified: bool,
    pub normalized_subject: String,
    pub violations: Vec<IdentityViolation>,
    pub claims_digest: String,
}

fn is_valid_sha256_prefixed(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Validate an inbound or outbound OIDC/SAML/SPIFFE/X.509 federation descriptor
/// purely over metadata & claims — zero static secrets permitted.
pub fn validate_federation_descriptor(
    descriptor: &FederationDescriptor,
    now_unix: u64,
) -> FederationValidationResult {
    let mut violations = Vec::new();
    let mut zero_static_secrets_verified = true;

    match descriptor {
        FederationDescriptor::Inbound(inb) => {
            match inb.protocol {
                FederationProtocol::Oidc | FederationProtocol::Saml => {
                    if !inb.issuer.starts_with("https://") {
                        violations.push(IdentityViolation {
                            code: "INSECURE_FEDERATION_ISSUER".to_string(),
                            subject: inb.subject.clone(),
                            message: format!(
                                "{:?} issuer '{}' must use https://",
                                inb.protocol, inb.issuer
                            ),
                        });
                    }
                }
                FederationProtocol::Spiffe => {
                    if !inb.issuer.starts_with("spiffe://") {
                        violations.push(IdentityViolation {
                            code: "INVALID_SPIFFE_TRUST_DOMAIN".to_string(),
                            subject: inb.subject.clone(),
                            message: format!(
                                "SPIFFE issuer '{}' must begin with spiffe://",
                                inb.issuer
                            ),
                        });
                    }
                }
                FederationProtocol::X509 => {
                    if inb.issuer.trim().is_empty() {
                        violations.push(IdentityViolation {
                            code: "EMPTY_X509_ISSUER".to_string(),
                            subject: inb.subject.clone(),
                            message: "X.509 issuer DN must be non-empty".to_string(),
                        });
                    }
                }
            }
            if inb.audience.trim().is_empty() || inb.subject.trim().is_empty() {
                violations.push(IdentityViolation {
                    code: "INCOMPLETE_FEDERATION_CLAIMS".to_string(),
                    subject: inb.subject.clone(),
                    message:
                        "inbound federation descriptor requires non-empty audience and subject"
                            .to_string(),
                });
            }
            if !is_valid_sha256_prefixed(&inb.trust_anchor_digest) {
                violations.push(IdentityViolation {
                    code: "INVALID_TRUST_ANCHOR_DIGEST".to_string(),
                    subject: inb.subject.clone(),
                    message: "trust_anchor_digest must be sha256:<64-hex>".to_string(),
                });
            }
            if inb.expires_at_unix <= inb.issued_at_unix
                || now_unix < inb.issued_at_unix
                || now_unix >= inb.expires_at_unix
            {
                violations.push(IdentityViolation {
                    code: "FEDERATION_TOKEN_EXPIRED".to_string(),
                    subject: inb.subject.clone(),
                    message: format!(
                        "authoritative now={} outside inbound claim window [{}..{})",
                        now_unix, inb.issued_at_unix, inb.expires_at_unix
                    ),
                });
            }
            if looks_like_raw_secret(&inb.issuer)
                || looks_like_raw_secret(&inb.subject)
                || looks_like_raw_secret(&inb.audience)
            {
                zero_static_secrets_verified = false;
                violations.push(IdentityViolation {
                    code: "STATIC_SECRET_IN_FEDERATION_FORBIDDEN".to_string(),
                    subject: inb.subject.clone(),
                    message: "federation descriptor must contain metadata/claims only; raw secrets forbidden".to_string(),
                });
            }
            for (k, v) in &inb.attributes {
                let kl = k.to_ascii_lowercase();
                if kl.contains("secret")
                    || kl.contains("password")
                    || kl.contains("private_key")
                    || looks_like_raw_secret(v)
                {
                    zero_static_secrets_verified = false;
                    violations.push(IdentityViolation {
                        code: "STATIC_SECRET_IN_FEDERATION_FORBIDDEN".to_string(),
                        subject: format!("{}:{k}", inb.subject),
                        message: format!(
                            "inbound federation attribute '{k}' carries forbidden secret material"
                        ),
                    });
                }
            }

            let normalized_subject = format!("{}|{}", inb.issuer.trim(), inb.subject.trim());
            let claims_digest = sha256_prefixed_json(inb);
            FederationValidationResult {
                schema_version: FEDERATION_CLAIMS_SCHEMA.to_string(),
                direction: FederationDirection::Inbound,
                protocol: inb.protocol,
                valid: violations.is_empty(),
                zero_static_secrets_verified,
                normalized_subject,
                violations,
                claims_digest,
            }
        }
        FederationDescriptor::Outbound(out) => {
            if out.principal_id.trim().is_empty()
                || out.decapod_task_id.trim().is_empty()
                || out.repo_id.trim().is_empty()
                || out.branch.trim().is_empty()
                || out.audience.trim().is_empty()
            {
                violations.push(IdentityViolation {
                    code: "INCOMPLETE_OUTBOUND_CLAIMS".to_string(),
                    subject: out.principal_id.clone(),
                    message: "outbound claims require principal_id, decapod_task_id, repo_id, branch, and audience".to_string(),
                });
            }
            if !model_assets::valid_revision(&out.commit_sha) {
                violations.push(IdentityViolation {
                    code: "INVALID_COMMIT_ANCHOR".to_string(),
                    subject: out.principal_id.clone(),
                    message: format!(
                        "outbound commit_sha '{}' must be a 40-char lowercase hex SHA",
                        out.commit_sha
                    ),
                });
            }
            if let Some(digest) = &out.approval_digest
                && !is_valid_sha256_prefixed(digest)
            {
                violations.push(IdentityViolation {
                    code: "INVALID_APPROVAL_DIGEST".to_string(),
                    subject: out.principal_id.clone(),
                    message: "approval_digest must be sha256:<64-hex>".to_string(),
                });
            }
            if let Some(spiffe) = &out.spiffe_id
                && !is_valid_spiffe_id(spiffe)
            {
                violations.push(IdentityViolation {
                    code: "INVALID_SPIFFE_ID".to_string(),
                    subject: out.principal_id.clone(),
                    message: format!("invalid outbound SPIFFE ID '{}'", spiffe),
                });
            }
            let ttl = out.expires_at_unix.saturating_sub(out.issued_at_unix);
            if out.max_ttl_seconds == 0
                || out.expires_at_unix <= out.issued_at_unix
                || ttl > out.max_ttl_seconds
                || now_unix < out.issued_at_unix
                || now_unix >= out.expires_at_unix
            {
                violations.push(IdentityViolation {
                    code: "OUTBOUND_CLAIM_TTL_INVALID_OR_EXPIRED".to_string(),
                    subject: out.principal_id.clone(),
                    message: "outbound assertion must be unexpired and within max_ttl_seconds"
                        .to_string(),
                });
            }
            if looks_like_raw_secret(&out.principal_id) || looks_like_raw_secret(&out.audience) {
                zero_static_secrets_verified = false;
                violations.push(IdentityViolation {
                    code: "STATIC_SECRET_IN_FEDERATION_FORBIDDEN".to_string(),
                    subject: out.principal_id.clone(),
                    message: "outbound claims must not embed raw static secrets".to_string(),
                });
            }

            let normalized_subject = out
                .spiffe_id
                .clone()
                .unwrap_or_else(|| format!("decapod:principal:{}", out.principal_id));
            let claims_digest = sha256_prefixed_json(out);
            FederationValidationResult {
                schema_version: FEDERATION_CLAIMS_SCHEMA.to_string(),
                direction: FederationDirection::Outbound,
                protocol: out.protocol,
                valid: violations.is_empty(),
                zero_static_secrets_verified,
                normalized_subject,
                violations,
                claims_digest,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SHA: &str = "7b806557b89a26ab274cddb01d6ccef0ca4f9630";

    fn sample_agent_principal() -> PrincipalDescriptor {
        PrincipalDescriptor {
            schema_version: PRINCIPAL_CONTRACT_SCHEMA.to_string(),
            principal_id: "agent:ci-builder-1".to_string(),
            class: PrincipalClass::NonHumanAgent,
            human_origin: None,
            issuer: "spiffe://decapod.example.org".to_string(),
            subject: "agent/ci-builder-1".to_string(),
            spiffe_id: Some(
                "spiffe://decapod.example.org/org/acme/repo/decapod/agent/1".to_string(),
            ),
            crypto_algorithm: "ml-dsa-65".to_string(),
            public_key_fingerprint: Some("sha256:abcd".to_string()),
            zero_static_keys: true,
            credential_kind: CredentialKind::SpiffeSvid,
            lease: ShortLivedLease {
                lease_id: "lease-01".to_string(),
                issued_at_unix: 1_800_000_000,
                expires_at_unix: 1_800_003_600,
                max_ttl_seconds: 3_600,
            },
            revocation_epoch: 5,
            delegation_chain: Some(DelegationChain {
                delegated_by_human_principal: "human:alice@example.org".to_string(),
                acting_agent_principal: "agent:ci-builder-1".to_string(),
                task_id: "cicd_01m9y8yksqs2krf7".to_string(),
                commit_sha: SAMPLE_SHA.to_string(),
                delegator_revocation_epoch: 5,
                delegated_scopes: BTreeSet::from(["repo.write".to_string()]),
            }),
            attributes: BTreeMap::from([("env".to_string(), "staging".to_string())]),
        }
    }

    #[test]
    fn static_api_key_on_non_human_principal_is_refused() {
        let mut agent = sample_agent_principal();
        agent.zero_static_keys = false;
        agent.credential_kind = CredentialKind::StaticApiKey;
        let res = validate_principal(&agent, 1_800_000_100, 5, &BTreeSet::new());
        assert!(!res.valid);
        assert!(!res.zero_static_keys_enforced);
        assert!(
            res.violations
                .iter()
                .any(|v| v.code == "STATIC_KEY_FORBIDDEN_FOR_NON_HUMAN")
        );
    }

    #[test]
    fn revoking_human_delegator_immediately_fences_agent() {
        let agent = sample_agent_principal();
        let revoked = BTreeSet::from(["human:alice@example.org".to_string()]);
        let res = validate_principal(&agent, 1_800_000_100, 5, &revoked);
        assert!(!res.valid);
        assert!(res.revocation_fenced);
        assert!(
            res.violations
                .iter()
                .any(|v| v.code == "DELEGATOR_REVOKED_OR_FENCED")
        );
    }

    #[test]
    fn compositional_authz_defaults_to_deny_when_no_rule_matches() {
        let req = CompositionalAuthzRequest {
            principal: sample_agent_principal(),
            action: "repo.write".to_string(),
            target_scope: HierarchicalScope {
                org: "acme".to_string(),
                repo: Some("decapod".to_string()),
                ..Default::default()
            },
            now_unix: 1_800_000_100,
            request_attributes: BTreeMap::new(),
            jit_elevation: None,
            policy: CompositionalAuthzPolicy {
                schema_version: AUTHZ_POLICY_SCHEMA.to_string(),
                min_valid_revocation_epoch: 5,
                revoked_principals: BTreeSet::new(),
                rbac_bindings: vec![],
                abac_rules: vec![],
                rebac_tuples: vec![],
                required_rebac: vec![],
            },
        };
        let verdict = evaluate_compositional_authz(&req);
        assert_eq!(verdict.decision, AuthzDecision::Deny);
        assert!(
            verdict
                .violations
                .iter()
                .any(|v| v.code == "DEFAULT_DENY_NO_MATCHING_ALLOW")
        );
    }
}
