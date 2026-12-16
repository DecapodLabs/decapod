//! Evidence-backed engineering maturity scorecards & declarative
//! production-readiness rubrics (`decapod scorecard`, `observe.scorecard`,
//! #2459).
//!
//! Architectural invariants:
//! - **Zero false-positive promotion**: unobserved, missing, or stale checks
//!   NEVER score as passed; a `Passed` verdict requires a valid cryptographic
//!   `sha256:<64-hex>` evidence digest.
//! - **Exact-integer denominators, zero synthetic percentages**: compiles exact
//!   `pass/total` ratios and renders empty denominators honestly as
//!   `"unobserved (0/0)"` with `basis_points: None` (zero floats).
//! - **Strict min-tier group ceiling**: tier ordering is strictly
//!   `Failing < Unobserved < Bronze < Silver < Gold < Platinum`. Overall
//!   maturity tier equals the minimum tier across all evaluated groups.
//! - **Advisory boundary**: scorecard summaries ALWAYS emit
//!   `grants_readiness: false`; publication and release readiness remain
//!   exclusively owned by `decapod validate`.
//! - **Zero-write inspection**: reading repository evidence and evaluating
//!   rubrics never mutates repository files, `.decapod/data/`, or sessions.

use crate::core::data_metering;
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Canonical maturity scorecard report schema (#2459).
pub const SCORECARD_SCHEMA_VERSION: &str = "decapod.scorecard.v1";
/// Declarative maturity rubric schema (#2459).
pub const SCORECARD_RUBRIC_SCHEMA_VERSION: &str = "decapod.scorecard-rubric.v1";

const BPS_SCALE: u128 = 10_000;

/// Strict ordered maturity tiers: `Failing < Unobserved < Bronze < Silver < Gold < Platinum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaturityTier {
    Failing,
    Unobserved,
    Bronze,
    Silver,
    Gold,
    Platinum,
}

impl MaturityTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failing => "failing",
            Self::Unobserved => "unobserved",
            Self::Bronze => "bronze",
            Self::Silver => "silver",
            Self::Gold => "gold",
            Self::Platinum => "platinum",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "failing" => Ok(Self::Failing),
            "unobserved" => Ok(Self::Unobserved),
            "bronze" => Ok(Self::Bronze),
            "silver" => Ok(Self::Silver),
            "gold" => Ok(Self::Gold),
            "platinum" => Ok(Self::Platinum),
            other => Err(DecapodError::ValidationError(format!(
                "SCORECARD_TIER_INVALID: unknown maturity tier '{other}' (expected failing|unobserved|bronze|silver|gold|platinum)"
            ))),
        }
    }
}

/// Seven canonical scorecard domains (#2459).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScorecardDomain {
    Verification,
    SupplyChain,
    DrChaosFreshness,
    DataSchemaSafety,
    SecretIdentityHygiene,
    PostQuantumCbom,
    LivingSpecFreshness,
}

impl ScorecardDomain {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verification => "verification",
            Self::SupplyChain => "supply_chain",
            Self::DrChaosFreshness => "dr_chaos_freshness",
            Self::DataSchemaSafety => "data_schema_safety",
            Self::SecretIdentityHygiene => "secret_identity_hygiene",
            Self::PostQuantumCbom => "post_quantum_cbom",
            Self::LivingSpecFreshness => "living_spec_freshness",
        }
    }
}

/// Non-collapsing per-rule verdict status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleVerdictStatus {
    Passed,
    Failed,
    Stale,
    Unobserved,
    NotApplicable,
}

/// Exact integer denominator representation (`pass/total` or `unobserved (0/0)`).
///
/// Never produces synthetic percentages or floating-point approximations on
/// empty denominators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExactRatio {
    pub passed: u64,
    pub total: u64,
    pub display: String,
    /// Exact integer basis points (`0..=10_000`) computed ONLY when `total > 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis_points: Option<u32>,
}

impl ExactRatio {
    pub fn new(passed: u64, total: u64) -> Self {
        if total == 0 {
            Self {
                passed: 0,
                total: 0,
                display: "unobserved (0/0)".to_string(),
                basis_points: None,
            }
        } else {
            let capped = passed.min(total);
            let bps = ((capped as u128 * BPS_SCALE) / (total as u128)) as u32;
            Self {
                passed: capped,
                total,
                display: format!("{capped}/{total}"),
                basis_points: Some(bps),
            }
        }
    }
}

/// Declarative rule definition in a production-readiness rubric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardRuleSpec {
    pub rule_id: String,
    pub domain: ScorecardDomain,
    pub required_tier: MaturityTier,
    pub title: String,
    pub description: String,
    pub remediation_hint: String,
}

/// Declarative production-readiness rubric (`decapod.scorecard-rubric.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardRubric {
    #[serde(default = "default_rubric_schema")]
    pub schema_version: String,
    pub rubric_id: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_source: Option<String>,
    pub rules: Vec<ScorecardRuleSpec>,
}

fn default_rubric_schema() -> String {
    SCORECARD_RUBRIC_SCHEMA_VERSION.to_string()
}

/// Observed cryptographically digested evidence for a single rubric rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEvidenceInput {
    pub rule_id: String,
    pub status: RuleVerdictStatus,
    /// Required `sha256:<64-hex>` digest for any `Passed` verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Evaluated per-rule scorecard verdict with evidence digest & remediation hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEvaluation {
    pub rule_id: String,
    pub domain: ScorecardDomain,
    pub required_tier: MaturityTier,
    pub title: String,
    pub status: RuleVerdictStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation_hint: Option<String>,
}

/// Per-domain group summary with exact integer ratio & strict group tier ceiling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardGroupSummary {
    pub domain: ScorecardDomain,
    pub tier: MaturityTier,
    pub ratio: ExactRatio,
    pub failed_count: u64,
    pub stale_count: u64,
    pub unobserved_count: u64,
    pub not_applicable_count: u64,
    pub rule_ids: Vec<String>,
}

/// Optional policy evaluation gating promotion/release tags on a minimum tier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardPolicyDecision {
    pub required_min_tier: MaturityTier,
    pub observed_tier: MaturityTier,
    pub meets_minimum_tier: bool,
    pub blocking_rule_ids: Vec<String>,
    /// Always `false`: scorecard minimum-tier policy never substitutes for `decapod validate`.
    pub grants_readiness: bool,
}

/// Evidence-backed engineering maturity scorecard report (`decapod.scorecard.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardReport {
    pub schema_version: String,
    pub rubric_id: String,
    pub rubric_version: String,
    pub overall_tier: MaturityTier,
    pub overall_ratio: ExactRatio,
    pub groups: Vec<ScorecardGroupSummary>,
    pub rules: Vec<RuleEvaluation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_decision: Option<ScorecardPolicyDecision>,
    /// Always `false` on advisory scorecard summaries.
    pub grants_readiness: bool,
    /// Always `false`: scorecards are read-only evidence summaries.
    pub authoritative_for_publication: bool,
    pub scorecard_digest: String,
}

fn is_valid_sha256_prefixed(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn sha256_prefixed_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Built-in declarative production-readiness rubric spanning all 7 domains
/// across `Bronze | Silver | Gold | Platinum` (#2459).
pub fn default_production_readiness_rubric() -> ScorecardRubric {
    ScorecardRubric {
        schema_version: SCORECARD_RUBRIC_SCHEMA_VERSION.to_string(),
        rubric_id: "decapod.production-readiness.default".to_string(),
        version: "1.0.0".to_string(),
        overlay_source: None,
        rules: vec![
            // 1. Verification
            ScorecardRuleSpec {
                rule_id: "verify.bronze.required_profile".to_string(),
                domain: ScorecardDomain::Verification,
                required_tier: MaturityTier::Bronze,
                title: "Declarative required proof profile configured".to_string(),
                description: "Repository pins a deterministic required proof profile in .decapod/config.toml.".to_string(),
                remediation_hint: "Configure [proof.required_profile] in .decapod/config.toml and run `decapod validate`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "verify.silver.flakiness_budget".to_string(),
                domain: ScorecardDomain::Verification,
                required_tier: MaturityTier::Silver,
                title: "Flakiness & retry anti-masking envelope verified".to_string(),
                description: "Observed verify_envelope.flakiness.v1 receipt within budget with zero masked retry passes.".to_string(),
                remediation_hint: "Attach a verified `verify_envelope.flakiness.v1` receipt via `decapod verify-envelope evaluate`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "verify.gold.mutation_and_perf".to_string(),
                domain: ScorecardDomain::Verification,
                required_tier: MaturityTier::Gold,
                title: "Mutation/fuzz depth and hardware-pinned perf envelope verified".to_string(),
                description: "Observed mutation/fuzz and hardware-pinned performance receipts within budget.".to_string(),
                remediation_hint: "Generate `verify_envelope.mutation_fuzz.v1` and `verify_envelope.perf.v1` receipts anchored to the exact commit.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "verify.platinum.ai_lineage_deterministic".to_string(),
                domain: ScorecardDomain::Verification,
                required_tier: MaturityTier::Platinum,
                title: "Content-addressed AI/ML lineage and deterministic eval gates verified".to_string(),
                description: "All AI/ML artifacts pinned with zero silent routing/auto-promotion and deterministic eval coverage.".to_string(),
                remediation_hint: "Run `decapod verify-envelope ai-lineage` and pin all model/prompt/dataset/vector digests.".to_string(),
            },
            // 2. Supply Chain
            ScorecardRuleSpec {
                rule_id: "supply_chain.bronze.sbom_and_lockfile".to_string(),
                domain: ScorecardDomain::SupplyChain,
                required_tier: MaturityTier::Bronze,
                title: "Deterministic lockfile & dependency provenance attested".to_string(),
                description: "Committed lockfile and build provenance digest verified for candidate commit.".to_string(),
                remediation_hint: "Produce a commit-bound provenance/SBOM digest for the exact candidate.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "supply_chain.gold.slsa_attestation".to_string(),
                domain: ScorecardDomain::SupplyChain,
                required_tier: MaturityTier::Gold,
                title: "Cryptographic build & dependency attestation verified".to_string(),
                description: "Independent signed provenance bundle verified against immutable commit SHA.".to_string(),
                remediation_hint: "Attach a verified cryptographic provenance attestation digest.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "supply_chain.platinum.reproducible_signed_artifacts".to_string(),
                domain: ScorecardDomain::SupplyChain,
                required_tier: MaturityTier::Platinum,
                title: "Reproducible multi-target signed release provenance verified".to_string(),
                description: "Reproducible build digests and independent supply-chain attestations verified for exact commit.".to_string(),
                remediation_hint: "Record reproducible build and signed release provenance digests.".to_string(),
            },
            // 3. DR / Chaos Freshness
            ScorecardRuleSpec {
                rule_id: "dr_chaos.bronze.dr_drill_fresh".to_string(),
                domain: ScorecardDomain::DrChaosFreshness,
                required_tier: MaturityTier::Bronze,
                title: "Chaos/DR failover drill verified current within TTL".to_string(),
                description: "Observed verify_envelope.chaos_dr.v1 receipt in verified_current state meeting RPO/RTO.".to_string(),
                remediation_hint: "Execute a chaos/DR recovery drill against the current revision and record restored_state_digest.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "dr_chaos.platinum.continuous_chaos".to_string(),
                domain: ScorecardDomain::DrChaosFreshness,
                required_tier: MaturityTier::Platinum,
                title: "Zero-counterexample multi-fault chaos freshness verified".to_string(),
                description: "Recent multi-fault chaos suite verified current with restored-state digest parity.".to_string(),
                remediation_hint: "Run continuous fault-injection verification against the current revision.".to_string(),
            },
            // 4. Data / Schema Safety
            ScorecardRuleSpec {
                rule_id: "data_safety.bronze.catalog_and_zero_sampling".to_string(),
                domain: ScorecardDomain::DataSchemaSafety,
                required_tier: MaturityTier::Bronze,
                title: "Declarative data governance catalog with zero row sampling".to_string(),
                description: "Repository declares .decapod/data-catalog.toml metadata policy with zero_row_sampling=true.".to_string(),
                remediation_hint: "Author .decapod/data-catalog.toml and verify with `decapod data-gov classify` and `decapod data-gov egress-audit`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "data_safety.silver.schema_compat_proof".to_string(),
                domain: ScorecardDomain::DataSchemaSafety,
                required_tier: MaturityTier::Silver,
                title: "Schema evolution compatibility diff verified fail-closed".to_string(),
                description: "Observed data_lineage.schema_graph.v1 receipt admitting schema diff without unapproved destructive changes.".to_string(),
                remediation_hint: "Run `decapod data-gov schema-diff` against base and candidate schemas.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "data_safety.platinum.zero_unapproved_egress_and_schema_lineage".to_string(),
                domain: ScorecardDomain::DataSchemaSafety,
                required_tier: MaturityTier::Platinum,
                title: "Full PII/egress allowlist and neutral resource metering verified".to_string(),
                description: "Observed data_lineage.privacy_map.v1 (zero row sampling) and decapod.resource-metering.v1 regression proofs.".to_string(),
                remediation_hint: "Run `decapod data-gov egress-audit` and `decapod meter regression-check`.".to_string(),
            },
            // 5. Secret & Identity Hygiene
            ScorecardRuleSpec {
                rule_id: "identity.bronze.zero_static_nhi_keys".to_string(),
                domain: ScorecardDomain::SecretIdentityHygiene,
                required_tier: MaturityTier::Bronze,
                title: "Non-human principals enforce zero static keys and short-lived leases".to_string(),
                description: "Observed decapod.principal.v1 validation proving zero_static_keys=true and active revocation fencing.".to_string(),
                remediation_hint: "Validate principal descriptors with `decapod identity principal` and replace any static keys with OIDC/SPIFFE leases.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "identity.gold.compositional_authz_federation".to_string(),
                domain: ScorecardDomain::SecretIdentityHygiene,
                required_tier: MaturityTier::Gold,
                title: "Compositional RBAC/ABAC/ReBAC & zero-secret federation verified".to_string(),
                description: "Observed fail-closed default-deny authz policy and bidirectional OIDC/SPIFFE federation validation.".to_string(),
                remediation_hint: "Verify policy and federation claims with `decapod identity authz` and `decapod identity federation`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "identity.platinum.short_lived_federated_workload_svid".to_string(),
                domain: ScorecardDomain::SecretIdentityHygiene,
                required_tier: MaturityTier::Platinum,
                title: "End-to-end SPIFFE/OIDC workload federation & monotonic revocation fencing".to_string(),
                description: "All human and non-human principals use short-lived federated assertions with verified revocation fencing.".to_string(),
                remediation_hint: "Bind SPIFFE/OIDC outbound claims and monotonic revocation epochs across all workloads.".to_string(),
            },
            // 6. Post-Quantum CBOM
            ScorecardRuleSpec {
                rule_id: "pq_cbom.silver.algorithm_agility_inventory".to_string(),
                domain: ScorecardDomain::PostQuantumCbom,
                required_tier: MaturityTier::Silver,
                title: "Cryptographic Bill of Materials (CBOM) & algorithm agility attested".to_string(),
                description: "Observed CBOM digest with zero deprecated primitives (MD5/SHA-1/RSA-1024).".to_string(),
                remediation_hint: "Generate and verify a CBOM inventory digest with post-quantum migration metadata.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "pq_cbom.platinum.pq_hybrid_verified".to_string(),
                domain: ScorecardDomain::PostQuantumCbom,
                required_tier: MaturityTier::Platinum,
                title: "Post-quantum / hybrid signature suite verified".to_string(),
                description: "Observed ML-DSA / SLH-DSA or hybrid signature verification digest.".to_string(),
                remediation_hint: "Enable ML-DSA / hybrid cryptographic algorithm agility across principal and attestation boundaries.".to_string(),
            },
            // 7. Living Spec Freshness
            ScorecardRuleSpec {
                rule_id: "specs.bronze.canonical_living_specs_present".to_string(),
                domain: ScorecardDomain::LivingSpecFreshness,
                required_tier: MaturityTier::Bronze,
                title: "Canonical living specs & manifest present and digested".to_string(),
                description: "Canonical .decapod/managed/specs/{INTENT,ARCHITECTURE,INTERFACES,SECURITY}.md and manifest present.".to_string(),
                remediation_hint: "Author canonical living specs under .decapod/managed/specs/ and refresh via `decapod rpc --op specs.refresh`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "specs.gold.material_review_bound".to_string(),
                domain: ScorecardDomain::LivingSpecFreshness,
                required_tier: MaturityTier::Gold,
                title: "Living specs materially reviewed and bound to current commit".to_string(),
                description: "Observed spec review digest matching current living specification hashes.".to_string(),
                remediation_hint: "Record current-content-bound spec reviews with `decapod govern plan review-spec`.".to_string(),
            },
            ScorecardRuleSpec {
                rule_id: "specs.platinum.full_intent_to_proof_traceability".to_string(),
                domain: ScorecardDomain::LivingSpecFreshness,
                required_tier: MaturityTier::Platinum,
                title: "Complete intent-to-spec-to-proof trajectory lineage verified".to_string(),
                description: "All canonical living specs, falsifiable claims, and commit checkpoints verified current.".to_string(),
                remediation_hint: "Verify complete checkpoint and spec lineage via `decapod govern artifacts verify-checkpoints`.".to_string(),
            },
        ],
    }
}

/// Load a declarative rubric from TOML or JSON file, or return the default rubric.
pub fn load_rubric_from_path(path: &Path) -> Result<ScorecardRubric, DecapodError> {
    let raw = fs::read_to_string(path).map_err(DecapodError::IoError)?;
    let rubric: ScorecardRubric = if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
    {
        toml::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "SCORECARD_RUBRIC_TOML_INVALID ({}): {e}",
                path.display()
            ))
        })?
    } else {
        serde_json::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "SCORECARD_RUBRIC_JSON_INVALID ({}): {e}",
                path.display()
            ))
        })?
    };
    if rubric.schema_version != SCORECARD_RUBRIC_SCHEMA_VERSION {
        return Err(DecapodError::ValidationError(format!(
            "SCORECARD_RUBRIC_SCHEMA_MISMATCH: expected '{}', got '{}'",
            SCORECARD_RUBRIC_SCHEMA_VERSION, rubric.schema_version
        )));
    }
    Ok(rubric)
}

/// Discover a repo-local declarative rubric (`.decapod/scorecard-rubric.toml`
/// or `.decapod/scorecard-rubric.json`) read-only, falling back to default.
pub fn resolve_repo_rubric_read_only(
    repo_root: &Path,
    explicit_path: Option<&Path>,
) -> Result<ScorecardRubric, DecapodError> {
    if let Some(p) = explicit_path {
        return load_rubric_from_path(p);
    }
    for rel in [
        ".decapod/scorecard-rubric.toml",
        ".decapod/scorecard-rubric.json",
    ] {
        let candidate = repo_root.join(rel);
        if candidate.is_file() {
            return load_rubric_from_path(&candidate);
        }
    }
    Ok(default_production_readiness_rubric())
}

/// Collect strictly read-only repository evidence without creating, touching,
/// or locking `.decapod/data/` or any repository file.
///
/// Any unexecuted or absent evidence remains honestly `Unobserved`.
pub fn collect_repo_evidence_read_only(repo_root: &Path) -> Vec<RuleEvidenceInput> {
    let mut evidence = Vec::new();

    // 1. Check .decapod/config.toml required proof profile (verify.bronze.required_profile).
    let config_path = repo_root.join(".decapod/config.toml");
    if let Ok(raw) = fs::read_to_string(&config_path) {
        let digest = sha256_prefixed_bytes(raw.as_bytes());
        let has_profile = raw.contains("[proof.required_profile]") && raw.contains("id =");
        evidence.push(RuleEvidenceInput {
            rule_id: "verify.bronze.required_profile".to_string(),
            status: if has_profile {
                RuleVerdictStatus::Passed
            } else {
                RuleVerdictStatus::Unobserved
            },
            evidence_digest: if has_profile { Some(digest) } else { None },
            evidence_ref: Some(".decapod/config.toml".to_string()),
            detail: Some(if has_profile {
                "Detected [proof.required_profile] in .decapod/config.toml".to_string()
            } else {
                "No [proof.required_profile] configured in .decapod/config.toml".to_string()
            }),
        });
    }

    // 2. Check .decapod/data-catalog.toml (data_safety.bronze.catalog_and_zero_sampling).
    let catalog_path = repo_root.join(".decapod/data-catalog.toml");
    if let Ok(raw) = fs::read_to_string(&catalog_path) {
        let digest = sha256_prefixed_bytes(raw.as_bytes());
        match data_metering::parse_data_governance_toml(&raw) {
            Ok(policy) if policy.zero_row_sampling => {
                evidence.push(RuleEvidenceInput {
                    rule_id: "data_safety.bronze.catalog_and_zero_sampling".to_string(),
                    status: RuleVerdictStatus::Passed,
                    evidence_digest: Some(digest),
                    evidence_ref: Some(".decapod/data-catalog.toml".to_string()),
                    detail: Some(
                        "Declarative .decapod/data-catalog.toml parsed with zero_row_sampling=true"
                            .to_string(),
                    ),
                });
            }
            Ok(_) => {
                evidence.push(RuleEvidenceInput {
                    rule_id: "data_safety.bronze.catalog_and_zero_sampling".to_string(),
                    status: RuleVerdictStatus::Failed,
                    evidence_digest: Some(digest),
                    evidence_ref: Some(".decapod/data-catalog.toml".to_string()),
                    detail: Some(
                        "data-catalog.toml disables zero_row_sampling; row sampling is forbidden"
                            .to_string(),
                    ),
                });
            }
            Err(err) => {
                evidence.push(RuleEvidenceInput {
                    rule_id: "data_safety.bronze.catalog_and_zero_sampling".to_string(),
                    status: RuleVerdictStatus::Failed,
                    evidence_digest: Some(digest),
                    evidence_ref: Some(".decapod/data-catalog.toml".to_string()),
                    detail: Some(format!("Invalid .decapod/data-catalog.toml: {err}")),
                });
            }
        }
    }

    // 3. Check canonical living specs presence & non-empty digest (specs.bronze.canonical_living_specs_present).
    let required_specs = [
        ".decapod/managed/specs/INTENT.md",
        ".decapod/managed/specs/ARCHITECTURE.md",
        ".decapod/managed/specs/INTERFACES.md",
        ".decapod/managed/specs/SECURITY.md",
        ".decapod/managed/.manifest.json",
    ];
    let mut hasher = Sha256::new();
    let mut all_present = true;
    for rel in required_specs {
        let p = repo_root.join(rel);
        match fs::read(&p) {
            Ok(bytes) if !bytes.is_empty() => {
                hasher.update(rel.as_bytes());
                hasher.update(b":");
                hasher.update(&bytes);
            }
            _ => {
                all_present = false;
            }
        }
    }
    if all_present {
        let digest = format!("sha256:{:x}", hasher.finalize());
        evidence.push(RuleEvidenceInput {
            rule_id: "specs.bronze.canonical_living_specs_present".to_string(),
            status: RuleVerdictStatus::Passed,
            evidence_digest: Some(digest),
            evidence_ref: Some(".decapod/managed/specs/".to_string()),
            detail: Some(
                "Canonical INTENT/ARCHITECTURE/INTERFACES/SECURITY specs and manifest present"
                    .to_string(),
            ),
        });
    }

    evidence
}

/// Evaluate a declarative [`ScorecardRubric`] against cryptographically
/// digested [`RuleEvidenceInput`] observations.
///
/// Invariants:
/// - Missing evidence or `Passed` lacking a valid `sha256:<64-hex>` digest
///   ALWAYS resolves to `Unobserved` (zero false-positive promotion).
/// - Empty denominators report `"unobserved (0/0)"` with `basis_points: None`.
/// - Group tier follows strict ordered ceiling
///   (`Failing < Unobserved < Bronze < Silver < Gold < Platinum`).
/// - Overall tier equals strict minimum across all evaluated groups.
/// - `grants_readiness` is ALWAYS `false`.
pub fn evaluate_scorecard(
    rubric: &ScorecardRubric,
    evidence_inputs: &[RuleEvidenceInput],
    required_min_tier: Option<MaturityTier>,
) -> ScorecardReport {
    let mut evidence_by_id: BTreeMap<&str, &RuleEvidenceInput> = BTreeMap::new();
    for ev in evidence_inputs {
        evidence_by_id.insert(ev.rule_id.as_str(), ev);
    }

    let mut evaluated_rules = Vec::with_capacity(rubric.rules.len());
    let mut by_domain: BTreeMap<ScorecardDomain, Vec<&RuleEvaluation>> = BTreeMap::new();

    for spec in &rubric.rules {
        let (status, evidence_digest, evidence_ref, detail, remediation_hint) = match evidence_by_id
            .get(spec.rule_id.as_str())
        {
            None => (
                RuleVerdictStatus::Unobserved,
                None,
                None,
                Some("No verified evidence observed for this rule".to_string()),
                Some(spec.remediation_hint.clone()),
            ),
            Some(ev) => match ev.status {
                RuleVerdictStatus::Passed => {
                    if ev
                        .evidence_digest
                        .as_deref()
                        .is_some_and(is_valid_sha256_prefixed)
                    {
                        (
                            RuleVerdictStatus::Passed,
                            ev.evidence_digest.clone(),
                            ev.evidence_ref.clone(),
                            ev.detail.clone(),
                            None,
                        )
                    } else {
                        // Refuse un-digested self-reported passes: downgrade to Unobserved.
                        (
                                RuleVerdictStatus::Unobserved,
                                None,
                                ev.evidence_ref.clone(),
                                Some(
                                    "Self-reported pass without a valid sha256:<64-hex> evidence_digest downgraded to unobserved"
                                        .to_string(),
                                ),
                                Some(spec.remediation_hint.clone()),
                            )
                    }
                }
                RuleVerdictStatus::NotApplicable => (
                    RuleVerdictStatus::NotApplicable,
                    ev.evidence_digest.clone(),
                    ev.evidence_ref.clone(),
                    ev.detail.clone(),
                    None,
                ),
                other @ (RuleVerdictStatus::Failed
                | RuleVerdictStatus::Stale
                | RuleVerdictStatus::Unobserved) => (
                    other,
                    ev.evidence_digest.clone(),
                    ev.evidence_ref.clone(),
                    ev.detail.clone(),
                    Some(spec.remediation_hint.clone()),
                ),
            },
        };

        evaluated_rules.push(RuleEvaluation {
            rule_id: spec.rule_id.clone(),
            domain: spec.domain,
            required_tier: spec.required_tier,
            title: spec.title.clone(),
            status,
            evidence_digest,
            evidence_ref,
            detail,
            remediation_hint,
        });
    }

    for rule in &evaluated_rules {
        by_domain.entry(rule.domain).or_default().push(rule);
    }

    let mut groups = Vec::new();
    let mut total_passed = 0u64;
    let mut total_applicable = 0u64;

    for (domain, rules) in by_domain {
        let mut passed = 0u64;
        let mut failed = 0u64;
        let mut stale = 0u64;
        let mut unobserved = 0u64;
        let mut not_applicable = 0u64;
        let mut applicable: Vec<&RuleEvaluation> = Vec::new();
        let mut rule_ids = Vec::with_capacity(rules.len());

        for r in rules {
            rule_ids.push(r.rule_id.clone());
            match r.status {
                RuleVerdictStatus::Passed => {
                    passed += 1;
                    applicable.push(r);
                }
                RuleVerdictStatus::Failed => {
                    failed += 1;
                    applicable.push(r);
                }
                RuleVerdictStatus::Stale => {
                    stale += 1;
                    applicable.push(r);
                }
                RuleVerdictStatus::Unobserved => {
                    unobserved += 1;
                    applicable.push(r);
                }
                RuleVerdictStatus::NotApplicable => {
                    not_applicable += 1;
                }
            }
        }

        let applicable_total = applicable.len() as u64;
        total_passed += passed;
        total_applicable += applicable_total;

        let group_tier = compute_group_tier(&applicable);

        groups.push(ScorecardGroupSummary {
            domain,
            tier: group_tier,
            ratio: ExactRatio::new(passed, applicable_total),
            failed_count: failed,
            stale_count: stale,
            unobserved_count: unobserved,
            not_applicable_count: not_applicable,
            rule_ids,
        });
    }

    let overall_ratio = ExactRatio::new(total_passed, total_applicable);
    // Strict min-tier group ceiling across all evaluated groups.
    let overall_tier = if total_applicable == 0 || groups.is_empty() {
        MaturityTier::Unobserved
    } else {
        groups
            .iter()
            .filter(|g| g.ratio.total > 0)
            .map(|g| g.tier)
            .min()
            .unwrap_or(MaturityTier::Unobserved)
    };

    let policy_decision = required_min_tier.map(|min_tier| {
        let blocking_rule_ids: Vec<String> = evaluated_rules
            .iter()
            .filter(|r| {
                r.required_tier <= min_tier
                    && !matches!(
                        r.status,
                        RuleVerdictStatus::Passed | RuleVerdictStatus::NotApplicable
                    )
            })
            .map(|r| r.rule_id.clone())
            .collect();
        ScorecardPolicyDecision {
            required_min_tier: min_tier,
            observed_tier: overall_tier,
            meets_minimum_tier: overall_tier >= min_tier && blocking_rule_ids.is_empty(),
            blocking_rule_ids,
            grants_readiness: false,
        }
    });

    let digest_payload = serde_json::to_vec(&(
        &rubric.rubric_id,
        &overall_tier,
        &overall_ratio,
        &evaluated_rules,
    ))
    .unwrap_or_default();
    let scorecard_digest = sha256_prefixed_bytes(&digest_payload);

    ScorecardReport {
        schema_version: SCORECARD_SCHEMA_VERSION.to_string(),
        rubric_id: rubric.rubric_id.clone(),
        rubric_version: rubric.version.clone(),
        overall_tier,
        overall_ratio,
        groups,
        rules: evaluated_rules,
        policy_decision,
        grants_readiness: false,
        authoritative_for_publication: false,
        scorecard_digest,
    }
}

/// Compute strict group ceiling tier over applicable rules.
fn compute_group_tier(applicable: &[&RuleEvaluation]) -> MaturityTier {
    if applicable.is_empty() {
        return MaturityTier::Unobserved;
    }
    if applicable
        .iter()
        .any(|r| r.status == RuleVerdictStatus::Failed)
    {
        return MaturityTier::Failing;
    }

    let mut achieved = MaturityTier::Unobserved;
    for candidate_tier in [
        MaturityTier::Bronze,
        MaturityTier::Silver,
        MaturityTier::Gold,
        MaturityTier::Platinum,
    ] {
        let at_tier: Vec<&&RuleEvaluation> = applicable
            .iter()
            .filter(|r| r.required_tier == candidate_tier)
            .collect();
        if at_tier.is_empty() {
            continue;
        }
        if at_tier
            .iter()
            .all(|r| r.status == RuleVerdictStatus::Passed)
        {
            achieved = candidate_tier;
        } else {
            break;
        }
    }
    achieved
}

/// Evaluate a repository read-only, optionally merging external digested
/// evidence inputs (external entries override repo-discovered entries by rule_id).
pub fn evaluate_repo_scorecard_read_only(
    repo_root: &Path,
    explicit_rubric: Option<&Path>,
    extra_evidence: &[RuleEvidenceInput],
    required_min_tier: Option<MaturityTier>,
) -> Result<ScorecardReport, DecapodError> {
    let rubric = resolve_repo_rubric_read_only(repo_root, explicit_rubric)?;
    let mut merged = collect_repo_evidence_read_only(repo_root);
    let override_ids: BTreeSet<&str> = extra_evidence.iter().map(|e| e.rule_id.as_str()).collect();
    merged.retain(|e| !override_ids.contains(e.rule_id.as_str()));
    merged.extend(extra_evidence.iter().cloned());
    Ok(evaluate_scorecard(&rubric, &merged, required_min_tier))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST_OK: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn empty_rubric_reports_unobserved_zero_over_zero_without_synthetic_percentage() {
        let rubric = ScorecardRubric {
            schema_version: SCORECARD_RUBRIC_SCHEMA_VERSION.to_string(),
            rubric_id: "empty".to_string(),
            version: "1.0.0".to_string(),
            overlay_source: None,
            rules: vec![],
        };
        let report = evaluate_scorecard(&rubric, &[], None);
        assert_eq!(report.overall_tier, MaturityTier::Unobserved);
        assert_eq!(report.overall_ratio.display, "unobserved (0/0)");
        assert_eq!(report.overall_ratio.basis_points, None);
        assert!(!report.grants_readiness);
    }

    #[test]
    fn self_reported_pass_without_digest_downgrades_to_unobserved() {
        let rubric = default_production_readiness_rubric();
        let evidence = vec![RuleEvidenceInput {
            rule_id: "verify.bronze.required_profile".to_string(),
            status: RuleVerdictStatus::Passed,
            evidence_digest: None,
            evidence_ref: Some("manual-claim".to_string()),
            detail: None,
        }];
        let report = evaluate_scorecard(&rubric, &evidence, None);
        let rule = report
            .rules
            .iter()
            .find(|r| r.rule_id == "verify.bronze.required_profile")
            .unwrap();
        assert_eq!(rule.status, RuleVerdictStatus::Unobserved);
        assert_eq!(report.overall_tier, MaturityTier::Unobserved);
        assert!(!report.grants_readiness);
    }

    #[test]
    fn strict_min_tier_group_ceiling_caps_overall_tier() {
        let rubric = ScorecardRubric {
            schema_version: SCORECARD_RUBRIC_SCHEMA_VERSION.to_string(),
            rubric_id: "two-group".to_string(),
            version: "1.0.0".to_string(),
            overlay_source: None,
            rules: vec![
                ScorecardRuleSpec {
                    rule_id: "g1.plat".to_string(),
                    domain: ScorecardDomain::Verification,
                    required_tier: MaturityTier::Platinum,
                    title: "G1 Platinum".to_string(),
                    description: "d".to_string(),
                    remediation_hint: "h".to_string(),
                },
                ScorecardRuleSpec {
                    rule_id: "g2.bronze".to_string(),
                    domain: ScorecardDomain::DrChaosFreshness,
                    required_tier: MaturityTier::Bronze,
                    title: "G2 Bronze".to_string(),
                    description: "d".to_string(),
                    remediation_hint: "h".to_string(),
                },
            ],
        };
        // G1 is Platinum, G2 is Bronze -> overall must be Bronze.
        let r1 = evaluate_scorecard(
            &rubric,
            &[
                RuleEvidenceInput {
                    rule_id: "g1.plat".to_string(),
                    status: RuleVerdictStatus::Passed,
                    evidence_digest: Some(DIGEST_OK.to_string()),
                    evidence_ref: None,
                    detail: None,
                },
                RuleEvidenceInput {
                    rule_id: "g2.bronze".to_string(),
                    status: RuleVerdictStatus::Passed,
                    evidence_digest: Some(DIGEST_OK.to_string()),
                    evidence_ref: None,
                    detail: None,
                },
            ],
            Some(MaturityTier::Silver),
        );
        assert_eq!(r1.overall_tier, MaturityTier::Bronze);
        assert_eq!(r1.overall_ratio.display, "2/2");
        assert!(!r1.policy_decision.as_ref().unwrap().meets_minimum_tier);
        assert!(!r1.grants_readiness);

        // If G2 fails -> overall must be Failing (< Unobserved < Bronze).
        let r2 = evaluate_scorecard(
            &rubric,
            &[
                RuleEvidenceInput {
                    rule_id: "g1.plat".to_string(),
                    status: RuleVerdictStatus::Passed,
                    evidence_digest: Some(DIGEST_OK.to_string()),
                    evidence_ref: None,
                    detail: None,
                },
                RuleEvidenceInput {
                    rule_id: "g2.bronze".to_string(),
                    status: RuleVerdictStatus::Failed,
                    evidence_digest: Some(DIGEST_OK.to_string()),
                    evidence_ref: None,
                    detail: None,
                },
            ],
            None,
        );
        assert_eq!(r2.overall_tier, MaturityTier::Failing);
        assert!(MaturityTier::Failing < MaturityTier::Unobserved);
        assert!(MaturityTier::Unobserved < MaturityTier::Bronze);
        assert!(MaturityTier::Bronze < MaturityTier::Silver);
        assert!(MaturityTier::Silver < MaturityTier::Gold);
        assert!(MaturityTier::Gold < MaturityTier::Platinum);
    }
}
