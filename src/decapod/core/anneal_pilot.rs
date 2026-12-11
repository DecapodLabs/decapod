//! Opt-in Google Anneal implementation-level formal verification pilot &
//! qualification suite (`DecapodLabs/decapod#2381`, companion pilot #1 under `#2380`).
//!
//! Design invariants:
//! - Opt-in, advisory/experimental only: zero new required dependencies, zero
//!   changes to `decapod validate`, and zero auto-download or unpinned script
//!   execution.
//! - Grounded in pinned upstream `google/anneal` commit
//!   `f0489d845663878455604fc70e83fcebf484de7a` (`0.2.0-alpha`, Receipt Schema v3,
//!   `SPECIFICATION_MANIFEST_VERSION = 2`, `x86_64-unknown-linux-gnu` Profile v1,
//!   `ExecSeal` Tier 1 `linux_bwrap` / Tier 2 `linux_landlock_seccomp`).
//! - Never advertises unconditional soundness, completed TCB audit, complete
//!   review-surface coverage, or general Decapod validation readiness.
//! - Fails closed on unsupported hosts (e.g., `aarch64-apple-darwin`), missing
//!   or digest-mismatched pinned `cargo-anneal` binaries, malformed/incomplete
//!   receipts, unattested/fabricated receipts, vacuous/weakened specifications,
//!   and drifted source/spec/compiler/proof/toolchain/assumption inputs.

use crate::core::formal_obligations::{CapacityAccountingState, CapacityTransition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

pub const ANNEAL_PROVIDER_ID: &str = "google/anneal";
pub const ANNEAL_UPSTREAM_REPOSITORY: &str = "https://github.com/google/anneal";
pub const ANNEAL_PINNED_COMMIT: &str = "f0489d845663878455604fc70e83fcebf484de7a";
pub const ANNEAL_PINNED_VERSION: &str = "0.2.0-alpha";
pub const ANNEAL_PINNED_LICENSE: &str = "Apache-2.0 OR MIT OR BSD-3-Clause";
pub const ANNEAL_PINNED_CRATE_LICENSE: &str = "BSD-2-Clause OR Apache-2.0 OR MIT";
pub const ANNEAL_PINNED_LEAN_TOOLCHAIN: &str = "leanprover/lean4:v4.35.0";
pub const ANNEAL_SUPPORTED_TARGET: &str = "x86_64-unknown-linux-gnu";
pub const ANNEAL_SUPPORTED_PROFILE: &str = "x86_64-unknown-linux-gnu/profile-v1";
pub const ANNEAL_RECEIPT_SCHEMA_VERSION: u64 = 3;
pub const ANNEAL_SPECIFICATION_MANIFEST_VERSION: u64 = 2;
pub const ANNEAL_TCB_AUDIT_COMPLETED: bool = false;
pub const ANNEAL_PRODUCTION_SOUNDNESS_GUARANTEED: bool = false;
pub const ANNEAL_REVIEW_SURFACE_COMPLETE: bool = false;

pub const ANNEAL_PROPERTY_SPEC_SCHEMA: &str = "decapod.anneal-property-spec.v1";
pub const ANNEAL_EVIDENCE_ENVELOPE_SCHEMA: &str = "decapod.anneal-evidence-envelope.v1";
pub const ANNEAL_QUALIFICATION_REPORT_SCHEMA: &str = "decapod.anneal-qualification-report.v1";
pub const ANNEAL_RUNNER_ATTESTATION_DOMAIN: &str = "decapod.anneal-runner-attestation.v1";
pub const MAX_RECEIPT_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Exact taint atoms from pinned `google/anneal`
/// (`trusted/cargo-anneal/src/core/inspect/schema.rs`).
pub const ALLOWED_TAINT_ATOMS: &[&str] = &[
    "sorry_in_proof",
    "unauthenticated_stdlib_crate",
    "unmodeled_unstable_features",
    "unpinned_lean",
    "unsandboxed_elaboration",
];

/// Exact `elaboration_sandbox` wire spellings from pinned `google/anneal`
/// (`trusted/cargo-anneal/src/sandbox.rs`).
pub const ALLOWED_SANDBOX_BACKENDS: &[&str] = &["linux_bwrap", "linux_landlock_seccomp", "none"];

/// Foundational Lean axioms permitted in strict verification receipts.
pub const ALLOWED_FOUNDATION_AXIOMS: &[&str] = &["Classical.choice", "Quot.sound", "propext"];

/// Exact Receipt Schema v3 success statuses from pinned `google/anneal`.
pub const ALLOWED_SUCCESS_STATUSES: &[&str] = &[
    "crate_verified",
    "selected_unit_verified",
    "tainted_crate_verified",
    "tainted_selected_unit_verified",
];

/// Exact Receipt Schema v3 failure statuses from pinned `google/anneal`.
pub const ALLOWED_FAILURE_STATUSES: &[&str] = &[
    "unsupported",
    "proof_failed",
    "compiler_failed",
    "tool_failed",
];

/// Anti-vacuity specification warning codes treated as fail-closed rejections.
pub const FATAL_SPEC_WARNING_CODES: &[&str] = &[
    "vacuity_check_truncated",
    "unsatisfiable_safety",
    "trivial_postcondition",
    "vacuous_precondition",
];

const ALLOWED_CRATE_TYPES: &[&str] = &["lib", "bin"];
const ALLOWED_PANIC_STRATEGIES: &[&str] = &["unwind", "abort"];
const ALLOWED_ENDIANS: &[&str] = &["little", "big"];

/// Pinned immutable metadata for upstream `google/anneal`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealUpstreamMetadata {
    pub provider_id: String,
    pub upstream_repository: String,
    pub pinned_commit: String,
    pub pinned_version: String,
    pub license: String,
    pub crate_manifest_license: String,
    pub lean_toolchain: String,
    pub supported_target: String,
    pub supported_profile: String,
    pub receipt_schema_version: u64,
    pub specification_manifest_version: u64,
    pub tcb_audit_completed: bool,
    pub review_surface_complete: bool,
    pub production_soundness_guaranteed: bool,
}

pub fn pinned_anneal_metadata() -> AnnealUpstreamMetadata {
    AnnealUpstreamMetadata {
        provider_id: ANNEAL_PROVIDER_ID.to_string(),
        upstream_repository: ANNEAL_UPSTREAM_REPOSITORY.to_string(),
        pinned_commit: ANNEAL_PINNED_COMMIT.to_string(),
        pinned_version: ANNEAL_PINNED_VERSION.to_string(),
        license: ANNEAL_PINNED_LICENSE.to_string(),
        crate_manifest_license: ANNEAL_PINNED_CRATE_LICENSE.to_string(),
        lean_toolchain: ANNEAL_PINNED_LEAN_TOOLCHAIN.to_string(),
        supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
        supported_profile: ANNEAL_SUPPORTED_PROFILE.to_string(),
        receipt_schema_version: ANNEAL_RECEIPT_SCHEMA_VERSION,
        specification_manifest_version: ANNEAL_SPECIFICATION_MANIFEST_VERSION,
        tcb_audit_completed: ANNEAL_TCB_AUDIT_COMPLETED,
        review_surface_complete: ANNEAL_REVIEW_SURFACE_COMPLETE,
        production_soundness_guaranteed: ANNEAL_PRODUCTION_SOUNDNESS_GUARANTEED,
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Compute Anneal's canonical `specification_manifest_sha256` digest
/// (`SPECIFICATION_MANIFEST_VERSION = 2`), matching
/// `trusted/cargo-anneal/src/core/digest.rs` byte-for-byte.
pub fn compute_anneal_specification_manifest_sha256(
    specification: &str,
    spec_sources: &BTreeMap<String, String>,
) -> String {
    #[derive(Serialize)]
    struct SpecificationManifest<'a> {
        sources: &'a BTreeMap<String, String>,
        specification: &'a str,
    }
    let payload = SpecificationManifest {
        sources: spec_sources,
        specification,
    };
    let encoded =
        serde_json::to_vec(&payload).expect("canonical specification manifest serializes");
    sha256_hex(&encoded)
}

/// Eligibility classification for existing Decapod Rust functions under
/// Anneal `0.2.0-alpha` (`x86_64-unknown-linux-gnu/profile-v1`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScalarPredicateEligibility {
    SupportedProfileV1Candidate,
    UnsupportedDueToAllocation,
    UnsupportedDueToIoOrSyscall,
}

/// Inventory entry mapping an existing production Decapod function to Anneal's
/// supported pointer-free scalar Profile v1 subset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PurePredicateInventoryEntry {
    pub symbol_path: String,
    pub source_file: String,
    pub signature_summary: String,
    pub eligibility: ScalarPredicateEligibility,
    pub selected_for_pilot: bool,
    pub related_issue: String,
    pub rationale: String,
    pub semantic_dependencies: Vec<String>,
}

/// Inventory pure pointer-free scalar boundary and conservation predicates in
/// existing Decapod production code (connected directly to `#1907` and `#2035`).
pub fn inventory_pure_scalar_predicates() -> Vec<PurePredicateInventoryEntry> {
    vec![
        PurePredicateInventoryEntry {
            symbol_path: "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
                .to_string(),
            source_file: "src/decapod/core/formal_obligations.rs".to_string(),
            signature_summary: "pub fn conservation_holds(&self) -> bool".to_string(),
            eligibility: ScalarPredicateEligibility::SupportedProfileV1Candidate,
            selected_for_pilot: true,
            related_issue: "#1907".to_string(),
            rationale: "Pure pointer-free scalar conservation predicate over six u64 fields using checked_add/Option::and_then with zero heap allocation, zero I/O, and direct code connection to #1907 finite-capacity custody invariants.".to_string(),
            semantic_dependencies: vec![
                "decapod::core::formal_obligations::CapacityAccountingState".to_string(),
                "core::num::<impl u64>::checked_add".to_string(),
                "core::option::Option::and_then".to_string(),
            ],
        },
        PurePredicateInventoryEntry {
            symbol_path: "decapod::core::formal_obligations::CapacityAccountingState::new"
                .to_string(),
            source_file: "src/decapod/core/formal_obligations.rs".to_string(),
            signature_summary: "pub fn new(issued_capacity: u64) -> Self".to_string(),
            eligibility: ScalarPredicateEligibility::SupportedProfileV1Candidate,
            selected_for_pilot: false,
            related_issue: "#1907".to_string(),
            rationale: "Pure scalar constructor initializing committed_or_spent/armed/retained_indeterminate/reserved to 0 and available to issued_capacity; establishes conservation_holds() == true for all u64 inputs.".to_string(),
            semantic_dependencies: vec![
                "decapod::core::formal_obligations::CapacityAccountingState".to_string(),
            ],
        },
        PurePredicateInventoryEntry {
            symbol_path: "decapod::core::workspace_capacity::default_host_reserve".to_string(),
            source_file: "src/decapod/core/workspace_capacity.rs".to_string(),
            signature_summary: "fn default_host_reserve(total_bytes: u64) -> u64".to_string(),
            eligibility: ScalarPredicateEligibility::SupportedProfileV1Candidate,
            selected_for_pilot: false,
            related_issue: "#2035".to_string(),
            rationale: "Pure scalar u64 clamping predicate `(total_bytes / 20).clamp(GIB / 2, 32 * GIB)` enforcing bounded host disk reserve floor/ceiling without allocation or I/O.".to_string(),
            semantic_dependencies: vec!["core::cmp::Ord::clamp".to_string()],
        },
        PurePredicateInventoryEntry {
            symbol_path: "decapod::core::formal_obligations::CapacityAccountingState::apply"
                .to_string(),
            source_file: "src/decapod/core/formal_obligations.rs".to_string(),
            signature_summary: "pub fn apply(&mut self, transition: CapacityTransition) -> Result<(), String>"
                .to_string(),
            eligibility: ScalarPredicateEligibility::UnsupportedDueToAllocation,
            selected_for_pilot: false,
            related_issue: "#1907".to_string(),
            rationale: "Transition logic is scalar u64 arithmetic, but error paths allocate `String` (`to_string()`), placing it outside Anneal Stage 0 Profile v1 pointer-free scalar scope without changing production error types.".to_string(),
            semantic_dependencies: vec![
                "decapod::core::formal_obligations::CapacityAccountingState".to_string(),
                "decapod::core::formal_obligations::CapacityTransition".to_string(),
                "alloc::string::String".to_string(),
            ],
        },
    ]
}

/// Pinned independently accepted specification for one Anneal pilot property.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealPropertySpec {
    pub schema: String,
    pub property_id: String,
    pub rust_symbol_path: String,
    pub source_file: String,
    pub supported_profile: String,
    pub target_triple: String,
    pub lean_specification_declaration: String,
    pub lean_canonical_root: String,
    pub preconditions: Vec<String>,
    pub postconditions: Vec<String>,
    pub semantic_dependencies: Vec<String>,
    pub declared_assumptions: Vec<String>,
    pub specification_manifest_sha256: String,
    pub accepted_spec_digest: String,
    pub accepted_independently_of_candidate: bool,
    pub spec_review_established: bool,
}

impl AnnealPropertySpec {
    /// Deterministic canonical digest binding the independently accepted
    /// property meaning (preconditions, postconditions, symbol, dependencies,
    /// assumptions, and Lean specification binding).
    pub fn compute_accepted_spec_digest(&self) -> String {
        #[derive(Serialize)]
        struct CanonicalSpec<'a> {
            schema: &'a str,
            property_id: &'a str,
            rust_symbol_path: &'a str,
            source_file: &'a str,
            supported_profile: &'a str,
            target_triple: &'a str,
            lean_specification_declaration: &'a str,
            lean_canonical_root: &'a str,
            preconditions: &'a [String],
            postconditions: &'a [String],
            semantic_dependencies: &'a [String],
            declared_assumptions: &'a [String],
            specification_manifest_sha256: &'a str,
        }
        let canonical = CanonicalSpec {
            schema: &self.schema,
            property_id: &self.property_id,
            rust_symbol_path: &self.rust_symbol_path,
            source_file: &self.source_file,
            supported_profile: &self.supported_profile,
            target_triple: &self.target_triple,
            lean_specification_declaration: &self.lean_specification_declaration,
            lean_canonical_root: &self.lean_canonical_root,
            preconditions: &self.preconditions,
            postconditions: &self.postconditions,
            semantic_dependencies: &self.semantic_dependencies,
            declared_assumptions: &self.declared_assumptions,
            specification_manifest_sha256: &self.specification_manifest_sha256,
        };
        let encoded = serde_json::to_vec(&canonical).expect("canonical property spec serializes");
        sha256_hex(&encoded)
    }

    pub fn verify_accepted_digest(&self) -> Result<(), String> {
        if !self.accepted_independently_of_candidate {
            return Err("property specification is not independently accepted".to_string());
        }
        let expected = self.compute_accepted_spec_digest();
        if self.accepted_spec_digest != expected {
            return Err(format!(
                "accepted_spec_digest mismatch (pinned {}, computed {expected})",
                self.accepted_spec_digest
            ));
        }
        Ok(())
    }
}

/// Canonical pinned Lean specification source digest for the pilot subject.
pub fn pilot_lean_spec_source_sha256() -> String {
    let lean_spec_text = concat!(
        "-- Pinned accepted specification for CapacityAccountingState::conservation_holds (#2381/#1907)\n",
        "-- Specification: conservation_holds returns true iff the exact non-overflowing sum\n",
        "-- committed_or_spent + armed + retained_indeterminate + reserved + available == issued_capacity\n",
        "-- with no u64 wraparound and total termination without UB or unwinding.\n"
    );
    sha256_hex(lean_spec_text.as_bytes())
}

/// Independently pinned accepted property specification for the `#1907`
/// code-connected pilot subject (`CapacityAccountingState::conservation_holds`).
pub fn pilot_capacity_conservation_spec() -> AnnealPropertySpec {
    let lean_decl = "Spec.capacityConservationSpecs".to_string();
    let spec_sources = BTreeMap::from([("Spec".to_string(), pilot_lean_spec_source_sha256())]);
    let spec_manifest_sha = compute_anneal_specification_manifest_sha256(&lean_decl, &spec_sources);

    let mut spec = AnnealPropertySpec {
        schema: ANNEAL_PROPERTY_SPEC_SCHEMA.to_string(),
        property_id: "decapod.formal.capacity_conservation.v1".to_string(),
        rust_symbol_path:
            "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
                .to_string(),
        source_file: "src/decapod/core/formal_obligations.rs".to_string(),
        supported_profile: ANNEAL_SUPPORTED_PROFILE.to_string(),
        target_triple: ANNEAL_SUPPORTED_TARGET.to_string(),
        lean_specification_declaration: lean_decl,
        lean_canonical_root: "Trusted.MirSemantics.UnitTheorem".to_string(),
        preconditions: vec![
            "Input is a well-typed CapacityAccountingState value containing six u64 scalar buckets.".to_string(),
            "Compiled under Anneal capture profile: -Copt-level=0, -Cdebug-assertions=no, mir_preserve_ub=true on x86_64-unknown-linux-gnu.".to_string(),
        ],
        postconditions: vec![
            "Total termination with zero undefined behavior and zero unwind/abort paths for all 2^384 six-u64 inputs.".to_string(),
            "Returns true iff exact mathematical sum committed_or_spent + armed + retained_indeterminate + reserved + available == issued_capacity without u64 overflow (<= u64::MAX).".to_string(),
            "Returns false whenever intermediate or total checked_add overflows u64::MAX or sum != issued_capacity.".to_string(),
        ],
        semantic_dependencies: vec![
            "decapod::core::formal_obligations::CapacityAccountingState".to_string(),
            "core::num::<impl u64>::checked_add".to_string(),
            "core::option::Option::and_then".to_string(),
            "Trusted.MirSemantics.UnitTheorem".to_string(),
        ],
        declared_assumptions: vec![
            "Anneal 0.2.0-alpha TCB audit is unfinished (Stage 0 alpha); passing receipts do not guarantee production soundness.".to_string(),
            "Anneal complete review-surface reporting remains under active development; human spec and TCB log review are not automated away.".to_string(),
            "Capture MIR uses -Copt-level=0 -Cdebug-assertions=no, which differs from release optimization profiles.".to_string(),
            "Host rustc and build-time code execute outside ExecSeal Lean containment.".to_string(),
        ],
        specification_manifest_sha256: spec_manifest_sha,
        accepted_spec_digest: String::new(),
        accepted_independently_of_candidate: true,
        spec_review_established: false,
    };
    spec.accepted_spec_digest = spec.compute_accepted_spec_digest();
    spec
}

/// Result of executable Rust conformance checks against the real production
/// `#1907` pilot subject (`CapacityAccountingState`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PilotConformanceOutcome {
    pub symbol_path: String,
    pub total_cases_checked: usize,
    pub all_valid_states_conserved: bool,
    pub overflow_rejected_without_wraparound: bool,
    pub mismatch_rejected: bool,
    pub all_passed: bool,
}

/// Directly exercise the real production `CapacityAccountingState::conservation_holds`
/// implementation in `src/decapod/core/formal_obligations.rs` (zero toy copy).
pub fn verify_pilot_subject_rust_conformance() -> PilotConformanceOutcome {
    let mut total_cases = 0usize;
    let mut all_valid = true;

    for issued in [0u64, 1, 7, 100, u64::MAX / 2, u64::MAX] {
        let state = CapacityAccountingState::new(issued);
        total_cases += 1;
        if !state.conservation_holds() {
            all_valid = false;
        }
    }

    let mut state = CapacityAccountingState::new(100);
    let transitions = [
        CapacityTransition::Allocate { amount: 40 },
        CapacityTransition::Arm { amount: 30 },
        CapacityTransition::Settle { amount: 10 },
        CapacityTransition::MarkIndeterminate { amount: 15 },
        CapacityTransition::TimeoutWithoutAuthoritativeReconciliation,
        CapacityTransition::RecoverAfterRestart,
        CapacityTransition::ReconcileIndeterminate {
            amount: 10,
            settled: true,
        },
        CapacityTransition::ReconcileIndeterminate {
            amount: 10,
            settled: false,
        },
    ];
    for tr in transitions {
        total_cases += 1;
        if state.apply(tr).is_err() || !state.conservation_holds() {
            all_valid = false;
        }
    }

    // Overflow negative control: sum wraps modulo 2^64 to 0 == issued_capacity,
    // yet checked_add MUST return None -> conservation_holds() == false.
    let overflow_state = CapacityAccountingState {
        issued_capacity: 0,
        committed_or_spent: u64::MAX,
        armed: 1,
        retained_indeterminate: 0,
        reserved: 0,
        available: 0,
    };
    total_cases += 1;
    let overflow_rejected = !overflow_state.conservation_holds();

    // Direct conservation violation negative control (broken accounting).
    let mismatch_state = CapacityAccountingState {
        issued_capacity: 100,
        committed_or_spent: 25,
        armed: 25,
        retained_indeterminate: 0,
        reserved: 25,
        available: 24,
    };
    total_cases += 1;
    let mismatch_rejected = !mismatch_state.conservation_holds();

    PilotConformanceOutcome {
        symbol_path:
            "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
                .to_string(),
        total_cases_checked: total_cases,
        all_valid_states_conserved: all_valid,
        overflow_rejected_without_wraparound: overflow_rejected,
        mismatch_rejected,
        all_passed: all_valid && overflow_rejected && mismatch_rejected,
    }
}

// ---------------------------------------------------------------------------
// Canonical Google Anneal Receipt Schema v3 Types & Strict Parser
// Grounded in `google/anneal` commit `f0489d845663878455604fc70e83fcebf484de7a`
// (`trusted/cargo-anneal/src/core/inspect/schema.rs`).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealReceiptParseError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealToolchainIdentity {
    pub sha256_locked: Vec<String>,
    pub sha256_recorded: Vec<String>,
    pub unhashed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealScopeInstantiation {
    pub path: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealReceiptScope {
    pub kind: String,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub instantiations: Vec<AnnealScopeInstantiation>,
    #[serde(default)]
    pub excluded_traits: Vec<String>,
    #[serde(default)]
    pub assumed_stubs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealSelectedBody {
    pub def_id: u64,
    pub path: String,
    pub body_index: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealCensusItem {
    pub def_id: u64,
    pub path: String,
    pub kind: String,
    pub has_body: bool,
    pub selected: bool,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumed_stub_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealSourceIdentity {
    pub relative_path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealCompilationConfig {
    pub crate_root: String,
    pub crate_name: String,
    pub crate_type: String,
    pub panic: String,
    pub edition: String,
    pub target: String,
    pub cfg: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub opt_level: u64,
    pub debug_assertions: bool,
    pub overflow_checks: bool,
    pub mir_preserve_ub: bool,
    pub pointer_bits: u64,
    pub endian: String,
    pub declared_source_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealTimingMs {
    pub capture: u64,
    pub proof_and_audit: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealSpecWarning {
    pub code: String,
    pub declaration: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealClosureNode {
    pub name: String,
    pub module: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealAuditBindings {
    pub request_sha256: String,
    pub capture_sha256: String,
    pub model_manifest_sha256: String,
    pub specification_manifest_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealAuditSourceEntry {
    pub module: String,
    pub role: String,
    pub source_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealAuditRecord {
    pub theorem: String,
    pub canonical_root: String,
    pub subject: String,
    pub specification: String,
    pub expected: String,
    pub axioms: Vec<String>,
    pub sorry_declarations: Vec<String>,
    pub replay: bool,
    pub exact_type: bool,
    pub replayed_declarations: u64,
    pub checked_alternate_proofs: u64,
    pub subject_closure: Vec<AnnealClosureNode>,
    pub model_closure: Vec<AnnealClosureNode>,
    pub specification_closure: Vec<AnnealClosureNode>,
    pub bindings: AnnealAuditBindings,
    #[serde(default)]
    pub sources: Vec<AnnealAuditSourceEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_mode: Option<String>,
    #[serde(default)]
    pub kernels_passed: Vec<String>,
    #[serde(default)]
    pub kernels_skipped: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolchain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealCorrespondenceProvenance {
    pub applicable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_lean_toolchain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealSuccessReceiptV3 {
    pub schema_version: u64,
    pub status: String,
    pub taint_reasons: Vec<String>,
    pub elaboration_sandbox: String,
    pub experimental: bool,
    pub request_sha256: String,
    pub capture_sha256: String,
    pub capture_binary_sha256: String,
    pub model_manifest_sha256: String,
    pub specification_manifest_version: u64,
    pub specification_manifest_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_closure_sha256: Option<String>,
    pub toolchain_identity: AnnealToolchainIdentity,
    pub correspondence_provenance: AnnealCorrespondenceProvenance,
    pub scope: AnnealReceiptScope,
    pub selected: Vec<AnnealSelectedBody>,
    pub census: Vec<AnnealCensusItem>,
    pub sources: Vec<AnnealSourceIdentity>,
    pub configuration: AnnealCompilationConfig,
    pub audit: AnnealAuditRecord,
    pub timing_ms: AnnealTimingMs,
    pub assumptions: Vec<String>,
    pub deferred: Vec<String>,
    pub spec_warnings: Vec<AnnealSpecWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealFailureReceiptV3 {
    pub schema_version: u64,
    pub status: String,
    pub taint_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elaboration_sandbox: Option<String>,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnealReceiptV3 {
    Success(Box<AnnealSuccessReceiptV3>),
    Failure(AnnealFailureReceiptV3),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsedAnnealReceiptV3 {
    pub receipt_sha256: String,
    pub receipt: AnnealReceiptV3,
    pub invariant_violations: Vec<String>,
    pub unrecognized_top_level_fields: Vec<String>,
}

fn parse_err(code: &str, message: impl Into<String>) -> AnnealReceiptParseError {
    AnnealReceiptParseError {
        code: code.to_string(),
        message: message.into(),
    }
}

fn req_str<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str, AnnealReceiptParseError> {
    obj.get(key).and_then(Value::as_str).ok_or_else(|| {
        parse_err(
            "RECEIPT_MISSING_FIELD",
            format!("missing or non-string `{key}`"),
        )
    })
}

fn req_u64(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<u64, AnnealReceiptParseError> {
    obj.get(key).and_then(Value::as_u64).ok_or_else(|| {
        parse_err(
            "RECEIPT_MISSING_FIELD",
            format!("missing or non-u64 `{key}`"),
        )
    })
}

fn req_bool(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<bool, AnnealReceiptParseError> {
    obj.get(key).and_then(Value::as_bool).ok_or_else(|| {
        parse_err(
            "RECEIPT_MISSING_FIELD",
            format!("missing or non-bool `{key}`"),
        )
    })
}

fn req_obj<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a serde_json::Map<String, Value>, AnnealReceiptParseError> {
    obj.get(key).and_then(Value::as_object).ok_or_else(|| {
        parse_err(
            "RECEIPT_MISSING_FIELD",
            format!("missing or non-object `{key}`"),
        )
    })
}

fn req_arr<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a Vec<Value>, AnnealReceiptParseError> {
    obj.get(key).and_then(Value::as_array).ok_or_else(|| {
        parse_err(
            "RECEIPT_MISSING_FIELD",
            format!("missing or non-array `{key}`"),
        )
    })
}

fn req_str_array(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, AnnealReceiptParseError> {
    let arr = req_arr(obj, key)?;
    arr.iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_str().map(str::to_owned).ok_or_else(|| {
                parse_err(
                    "RECEIPT_INVALID_FIELD",
                    format!("`{key}[{i}]` must be a string"),
                )
            })
        })
        .collect()
}

fn opt_str_array(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, AnnealReceiptParseError> {
    match obj.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| {
                v.as_str().map(str::to_owned).ok_or_else(|| {
                    parse_err(
                        "RECEIPT_INVALID_FIELD",
                        format!("`{key}[{i}]` must be a string"),
                    )
                })
            })
            .collect(),
        Some(_) => Err(parse_err(
            "RECEIPT_INVALID_FIELD",
            format!("`{key}` must be an array"),
        )),
    }
}

fn validate_taint_reasons(taint_reasons: &[String], violations: &mut Vec<String>) {
    let mut prev: Option<&str> = None;
    for reason in taint_reasons {
        if !ALLOWED_TAINT_ATOMS.contains(&reason.as_str()) {
            violations.push(format!("unknown taint_reasons atom `{reason}`"));
        }
        if let Some(p) = prev
            && p >= reason.as_str()
        {
            violations.push(format!(
                "taint_reasons must be strictly sorted and duplicate-free (`{p}` before `{reason}`)"
            ));
        }
        prev = Some(reason.as_str());
    }
}

fn req_sha256_checked(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    violations: &mut Vec<String>,
) -> Result<String, AnnealReceiptParseError> {
    let hex = req_str(obj, key)?.to_owned();
    if !is_sha256_hex(&hex) {
        violations.push(format!(
            "field `{key}` must be a 64-character lowercase SHA-256 hex digest"
        ));
    }
    Ok(hex)
}

fn parse_closure(
    arr: &[Value],
    field: &str,
) -> Result<Vec<AnnealClosureNode>, AnnealReceiptParseError> {
    arr.iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v.as_object().ok_or_else(|| {
                parse_err(
                    "RECEIPT_INVALID_FIELD",
                    format!("`audit.{field}[{i}]` must be an object"),
                )
            })?;
            Ok(AnnealClosureNode {
                name: req_str(o, "name")?.to_owned(),
                module: req_str(o, "module")?.to_owned(),
            })
        })
        .collect()
}

/// Parse and cross-check a raw Google Anneal Receipt Schema v3 JSON document.
pub fn parse_anneal_receipt_v3(
    bytes: &[u8],
) -> Result<ParsedAnnealReceiptV3, AnnealReceiptParseError> {
    if bytes.is_empty() {
        return Err(parse_err("RECEIPT_EMPTY", "receipt payload is empty"));
    }
    if bytes.len() > MAX_RECEIPT_JSON_BYTES {
        return Err(parse_err(
            "RECEIPT_TOO_LARGE",
            format!(
                "receipt size {} exceeds limit {}",
                bytes.len(),
                MAX_RECEIPT_JSON_BYTES
            ),
        ));
    }

    let raw: Value = serde_json::from_slice(bytes).map_err(|e| {
        parse_err(
            "RECEIPT_MALFORMED_JSON",
            format!("invalid receipt JSON: {e}"),
        )
    })?;
    let root = raw.as_object().ok_or_else(|| {
        parse_err(
            "RECEIPT_MALFORMED_JSON",
            "receipt root must be a JSON object",
        )
    })?;
    let receipt_sha256 = sha256_hex(bytes);
    let mut violations = Vec::new();

    let schema_version = req_u64(root, "schema_version")?;
    if schema_version != ANNEAL_RECEIPT_SCHEMA_VERSION {
        return Err(parse_err(
            "UNSUPPORTED_RECEIPT_SCHEMA",
            format!(
                "unsupported schema_version {schema_version} (expected {ANNEAL_RECEIPT_SCHEMA_VERSION})"
            ),
        ));
    }

    let status = req_str(root, "status")?.to_owned();
    let taint_reasons = req_str_array(root, "taint_reasons")?;
    validate_taint_reasons(&taint_reasons, &mut violations);

    let known_success_keys: BTreeSet<&str> = [
        "schema_version",
        "assurance_stage",
        "horizon",
        "status",
        "taint_reasons",
        "elaboration_sandbox",
        "experimental",
        "candidate_features",
        "observed_anneal_unstable_features",
        "permitted_axioms",
        "tcb_shims",
        "model_system_relation",
        "request_sha256",
        "capture_sha256",
        "capture_shards_sha256",
        "capture_binary_sha256",
        "model_manifest_sha256",
        "specification_manifest_version",
        "specification_manifest_sha256",
        "spec_closure_sha256",
        "ffi_exports_manifest_sha256",
        "foreign_entry_contracts",
        "toolchain_identity",
        "correspondence_provenance",
        "scope",
        "selected",
        "census",
        "excluded_items",
        "sources",
        "configuration",
        "audit",
        "timing_ms",
        "assumptions",
        "deferred",
        "spec_warnings",
        "artifacts",
        "sorry_declarations",
        "unpinned_lean",
        "unstable_features",
        "shards",
    ]
    .into_iter()
    .collect();

    let known_failure_keys: BTreeSet<&str> = [
        "schema_version",
        "assurance_stage",
        "horizon",
        "taint_reasons",
        "elaboration_sandbox",
        "status",
        "phase",
        "reason",
        "detail",
        "hint",
        "artifacts",
    ]
    .into_iter()
    .collect();

    let (receipt, known_keys) = if ALLOWED_SUCCESS_STATUSES.contains(&status.as_str()) {
        let success =
            parse_success_receipt_v3(schema_version, status, taint_reasons, root, &mut violations)?;
        (
            AnnealReceiptV3::Success(Box::new(success)),
            known_success_keys,
        )
    } else if ALLOWED_FAILURE_STATUSES.contains(&status.as_str()) {
        let failure =
            parse_failure_receipt_v3(schema_version, status, taint_reasons, root, &mut violations)?;
        (AnnealReceiptV3::Failure(failure), known_failure_keys)
    } else {
        return Err(parse_err(
            "RECEIPT_UNRECOGNIZED_STATUS",
            format!("unrecognized Receipt Schema v3 status `{status}`"),
        ));
    };

    let mut unrecognized_top_level_fields: Vec<String> = root
        .keys()
        .filter(|k| !known_keys.contains(k.as_str()))
        .cloned()
        .collect();
    unrecognized_top_level_fields.sort();

    Ok(ParsedAnnealReceiptV3 {
        receipt_sha256,
        receipt,
        invariant_violations: violations,
        unrecognized_top_level_fields,
    })
}

fn parse_failure_receipt_v3(
    schema_version: u64,
    status: String,
    taint_reasons: Vec<String>,
    root: &serde_json::Map<String, Value>,
    violations: &mut Vec<String>,
) -> Result<AnnealFailureReceiptV3, AnnealReceiptParseError> {
    let elaboration_sandbox = root
        .get("elaboration_sandbox")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(ref sb) = elaboration_sandbox {
        if !ALLOWED_SANDBOX_BACKENDS.contains(&sb.as_str()) {
            violations.push(format!("unknown elaboration_sandbox `{sb}`"));
        }
        if sb == "none" && !taint_reasons.iter().any(|t| t == "unsandboxed_elaboration") {
            violations.push(
                "elaboration_sandbox == `none` requires `unsandboxed_elaboration` in taint_reasons"
                    .to_string(),
            );
        }
    }
    let phase = req_str(root, "phase")?.to_owned();
    let detail = req_str(root, "detail")?.to_owned();
    if phase.is_empty() {
        violations.push("failure receipt `phase` must be non-empty".to_string());
    }
    if detail.is_empty() {
        violations.push("failure receipt `detail` must be non-empty".to_string());
    }
    let reason = root
        .get("reason")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let hint = root.get("hint").and_then(Value::as_str).map(str::to_owned);
    let artifacts = root
        .get("artifacts")
        .and_then(Value::as_str)
        .map(str::to_owned);

    Ok(AnnealFailureReceiptV3 {
        schema_version,
        status,
        taint_reasons,
        elaboration_sandbox,
        phase,
        reason,
        detail,
        hint,
        artifacts,
    })
}

fn parse_success_receipt_v3(
    schema_version: u64,
    status: String,
    taint_reasons: Vec<String>,
    root: &serde_json::Map<String, Value>,
    violations: &mut Vec<String>,
) -> Result<AnnealSuccessReceiptV3, AnnealReceiptParseError> {
    let specification_manifest_version = req_u64(root, "specification_manifest_version")?;
    if specification_manifest_version != ANNEAL_SPECIFICATION_MANIFEST_VERSION {
        return Err(parse_err(
            "UNSUPPORTED_SPEC_MANIFEST_VERSION",
            format!(
                "unsupported specification_manifest_version {specification_manifest_version} (expected {ANNEAL_SPECIFICATION_MANIFEST_VERSION})"
            ),
        ));
    }

    let is_tainted_status = status.starts_with("tainted_");
    if is_tainted_status == taint_reasons.is_empty() {
        violations.push(format!(
            "status `{status}` contradicts taint_reasons {taint_reasons:?}"
        ));
    }

    let elaboration_sandbox = req_str(root, "elaboration_sandbox")?.to_owned();
    if !ALLOWED_SANDBOX_BACKENDS.contains(&elaboration_sandbox.as_str()) {
        violations.push(format!(
            "unknown elaboration_sandbox `{elaboration_sandbox}`"
        ));
    }
    let has_unsandboxed_taint = taint_reasons.iter().any(|t| t == "unsandboxed_elaboration");
    if (elaboration_sandbox == "none") != has_unsandboxed_taint {
        violations.push(format!(
            "elaboration_sandbox `{elaboration_sandbox}` contradicts taint_reasons `{taint_reasons:?}`"
        ));
    }

    let experimental = req_bool(root, "experimental")?;
    let request_sha256 = req_sha256_checked(root, "request_sha256", violations)?;
    let capture_sha256 = req_sha256_checked(root, "capture_sha256", violations)?;
    let capture_binary_sha256 = req_sha256_checked(root, "capture_binary_sha256", violations)?;
    let model_manifest_sha256 = req_sha256_checked(root, "model_manifest_sha256", violations)?;
    let specification_manifest_sha256 =
        req_sha256_checked(root, "specification_manifest_sha256", violations)?;
    let spec_closure_sha256 = root
        .get("spec_closure_sha256")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(ref hex) = spec_closure_sha256
        && !is_sha256_hex(hex)
    {
        violations.push(
            "field `spec_closure_sha256` must be a 64-character SHA-256 hex digest".to_string(),
        );
    }

    let tc_obj = req_obj(root, "toolchain_identity")?;
    let toolchain_identity = AnnealToolchainIdentity {
        sha256_locked: req_str_array(tc_obj, "sha256_locked")?,
        sha256_recorded: req_str_array(tc_obj, "sha256_recorded")?,
        unhashed: req_str_array(tc_obj, "unhashed")?,
    };
    let has_unpinned_taint = taint_reasons.iter().any(|t| t == "unpinned_lean");
    if has_unpinned_taint && !toolchain_identity.sha256_locked.is_empty() {
        violations.push(
            "taint `unpinned_lean` requires empty toolchain_identity.sha256_locked".to_string(),
        );
    } else if !has_unpinned_taint && toolchain_identity.sha256_locked.is_empty() {
        violations.push(
            "pinned verification requires non-empty toolchain_identity.sha256_locked".to_string(),
        );
    }

    let prov_obj = req_obj(root, "correspondence_provenance")?;
    let correspondence_provenance = AnnealCorrespondenceProvenance {
        applicable: prov_obj
            .get("applicable")
            .and_then(Value::as_bool)
            .unwrap_or(prov_obj.contains_key("schema_version")),
        reason: prov_obj
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
        upstream_repository: prov_obj
            .get("upstream_repository")
            .and_then(Value::as_str)
            .map(str::to_owned),
        upstream_commit: prov_obj
            .get("upstream_commit")
            .and_then(Value::as_str)
            .map(str::to_owned),
        build_lean_toolchain: prov_obj
            .get("build_lean_toolchain")
            .and_then(Value::as_str)
            .map(str::to_owned),
    };

    let scope_obj = req_obj(root, "scope")?;
    let scope_kind = req_str(scope_obj, "kind")?.to_owned();
    let scope_roots = match scope_kind.as_str() {
        "crate" => {
            if !status.ends_with("crate_verified") {
                violations.push(format!("scope.kind `crate` contradicts status `{status}`"));
            }
            Vec::new()
        }
        "selected_unit" => {
            if !status.ends_with("selected_unit_verified") {
                violations.push(format!(
                    "scope.kind `selected_unit` contradicts status `{status}`"
                ));
            }
            req_str_array(scope_obj, "roots")?
        }
        other => {
            return Err(parse_err(
                "RECEIPT_INVALID_SCOPE",
                format!("unrecognized scope.kind `{other}`"),
            ));
        }
    };
    let scope_instantiations = match scope_obj.get("instantiations") {
        None => Vec::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let o = v.as_object().ok_or_else(|| {
                    parse_err(
                        "RECEIPT_INVALID_SCOPE",
                        format!("`scope.instantiations[{i}]` must be an object"),
                    )
                })?;
                Ok(AnnealScopeInstantiation {
                    path: req_str(o, "path")?.to_owned(),
                    args: req_str_array(o, "args")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(parse_err(
                "RECEIPT_INVALID_SCOPE",
                "`scope.instantiations` must be an array",
            ));
        }
    };
    if scope_kind == "selected_unit" && scope_roots.is_empty() && scope_instantiations.is_empty() {
        violations
            .push("selected_unit scope must list at least one root or instantiation".to_string());
    }
    let scope = AnnealReceiptScope {
        kind: scope_kind.clone(),
        roots: scope_roots,
        instantiations: scope_instantiations,
        excluded_traits: opt_str_array(scope_obj, "excluded_traits")?,
        assumed_stubs: opt_str_array(scope_obj, "assumed_stubs")?,
    };

    let selected: Vec<AnnealSelectedBody> = req_arr(root, "selected")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v.as_object().ok_or_else(|| {
                parse_err(
                    "RECEIPT_INVALID_FIELD",
                    format!("`selected[{i}]` must be an object"),
                )
            })?;
            Ok(AnnealSelectedBody {
                def_id: req_u64(o, "def_id")?,
                path: req_str(o, "path")?.to_owned(),
                body_index: req_u64(o, "body_index")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let census: Vec<AnnealCensusItem> = req_arr(root, "census")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v.as_object().ok_or_else(|| {
                parse_err(
                    "RECEIPT_INVALID_FIELD",
                    format!("`census[{i}]` must be an object"),
                )
            })?;
            Ok(AnnealCensusItem {
                def_id: req_u64(o, "def_id")?,
                path: req_str(o, "path")?.to_owned(),
                kind: req_str(o, "kind")?.to_owned(),
                has_body: req_bool(o, "has_body")?,
                selected: req_bool(o, "selected")?,
                required: req_bool(o, "required")?,
                assumed_stub_reason: o
                    .get("assumed_stub_reason")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                excluded_by: o
                    .get("excluded_by")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let sources: Vec<AnnealSourceIdentity> = req_arr(root, "sources")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let o = v.as_object().ok_or_else(|| {
                parse_err(
                    "RECEIPT_INVALID_FIELD",
                    format!("`sources[{i}]` must be an object"),
                )
            })?;
            let relative_path = req_str(o, "relative_path")?.to_owned();
            let sha256 = req_sha256_checked(o, "sha256", violations)?;
            Ok(AnnealSourceIdentity {
                relative_path,
                sha256,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let cfg_obj = req_obj(root, "configuration")?;
    let crate_type = req_str(cfg_obj, "crate_type")?.to_owned();
    if !ALLOWED_CRATE_TYPES.contains(&crate_type.as_str()) {
        violations.push(format!("unknown configuration.crate_type `{crate_type}`"));
    }
    let panic = req_str(cfg_obj, "panic")?.to_owned();
    if !ALLOWED_PANIC_STRATEGIES.contains(&panic.as_str()) {
        violations.push(format!("unknown configuration.panic `{panic}`"));
    }
    let opt_level = req_u64(cfg_obj, "opt_level")?;
    if opt_level != 0 {
        violations.push(format!(
            "configuration.opt_level must be 0, got {opt_level}"
        ));
    }
    let debug_assertions = req_bool(cfg_obj, "debug_assertions")?;
    if debug_assertions {
        violations.push("configuration.debug_assertions must be false".to_string());
    }
    let overflow_checks = req_bool(cfg_obj, "overflow_checks")?;
    let mir_preserve_ub = req_bool(cfg_obj, "mir_preserve_ub")?;
    if !mir_preserve_ub {
        violations.push("configuration.mir_preserve_ub must be true".to_string());
    }
    let pointer_bits = req_u64(cfg_obj, "pointer_bits")?;
    if !matches!(pointer_bits, 16 | 32 | 64) {
        violations.push(format!("invalid configuration.pointer_bits {pointer_bits}"));
    }
    let endian = req_str(cfg_obj, "endian")?.to_owned();
    if !ALLOWED_ENDIANS.contains(&endian.as_str()) {
        violations.push(format!("unknown configuration.endian `{endian}`"));
    }
    let env_obj = req_obj(cfg_obj, "env")?;
    let mut env_map = BTreeMap::new();
    for (k, v) in env_obj {
        let val = v.as_str().ok_or_else(|| {
            parse_err(
                "RECEIPT_INVALID_FIELD",
                format!("`configuration.env.{k}` must be a string"),
            )
        })?;
        env_map.insert(k.clone(), val.to_owned());
    }
    let declared_source_files = req_str_array(cfg_obj, "declared_source_files")?;
    if declared_source_files.is_empty() {
        violations.push("configuration.declared_source_files must be non-empty".to_string());
    }
    let configuration = AnnealCompilationConfig {
        crate_root: req_str(cfg_obj, "crate_root")?.to_owned(),
        crate_name: req_str(cfg_obj, "crate_name")?.to_owned(),
        crate_type,
        panic,
        edition: req_str(cfg_obj, "edition")?.to_owned(),
        target: req_str(cfg_obj, "target")?.to_owned(),
        cfg: req_str_array(cfg_obj, "cfg")?,
        env: env_map,
        opt_level,
        debug_assertions,
        overflow_checks,
        mir_preserve_ub,
        pointer_bits,
        endian,
        declared_source_files,
    };

    let timing_obj = req_obj(root, "timing_ms")?;
    let timing_ms = AnnealTimingMs {
        capture: req_u64(timing_obj, "capture")?,
        proof_and_audit: req_u64(timing_obj, "proof_and_audit")?,
        total: req_u64(timing_obj, "total")?,
    };

    let assumptions = req_str_array(root, "assumptions")?;
    let deferred = req_str_array(root, "deferred")?;
    if elaboration_sandbox == "none"
        && !deferred
            .iter()
            .any(|d| d == "hostile Lean elaborator effects")
    {
        violations.push(
            "unsandboxed run must list `hostile Lean elaborator effects` in deferred".to_string(),
        );
    }

    let spec_warnings: Vec<AnnealSpecWarning> = match root.get("spec_warnings") {
        None => Vec::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let o = v.as_object().ok_or_else(|| {
                    parse_err(
                        "RECEIPT_INVALID_FIELD",
                        format!("`spec_warnings[{i}]` must be an object"),
                    )
                })?;
                Ok(AnnealSpecWarning {
                    code: req_str(o, "code")?.to_owned(),
                    declaration: req_str(o, "declaration")?.to_owned(),
                    message: req_str(o, "message")?.to_owned(),
                    body: o.get("body").and_then(Value::as_str).map(str::to_owned),
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(parse_err(
                "RECEIPT_INVALID_FIELD",
                "`spec_warnings` must be an array",
            ));
        }
    };

    let audit_obj = req_obj(root, "audit")?;
    let audit_mode = audit_obj
        .get("auditMode")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let ndjson_comparator = audit_mode.as_deref() == Some("ndjson_comparator");
    let theorem = req_str(audit_obj, "theorem")?.to_owned();
    let canonical_root = req_str(audit_obj, "canonicalRoot")?.to_owned();
    let subject = req_str(audit_obj, "subject")?.to_owned();
    let specification = req_str(audit_obj, "specification")?.to_owned();
    let expected = req_str(audit_obj, "expected")?.to_owned();
    let axioms = req_str_array(audit_obj, "axioms")?;
    let sorry_declarations = req_str_array(audit_obj, "sorryDeclarations")?;
    let replay = req_bool(audit_obj, "replay")?;
    let exact_type = req_bool(audit_obj, "exactType")?;
    let replayed_declarations = req_u64(audit_obj, "replayedDeclarations")?;
    let checked_alternate_proofs = if ndjson_comparator {
        audit_obj
            .get("checkedAlternateProofs")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    } else {
        req_u64(audit_obj, "checkedAlternateProofs")?
    };
    let subject_closure = parse_closure(req_arr(audit_obj, "subjectClosure")?, "subjectClosure")?;
    let model_closure = parse_closure(req_arr(audit_obj, "modelClosure")?, "modelClosure")?;
    let specification_closure = parse_closure(
        req_arr(audit_obj, "specificationClosure")?,
        "specificationClosure",
    )?;

    let bindings_obj = req_obj(audit_obj, "bindings")?;
    let bindings = AnnealAuditBindings {
        request_sha256: req_sha256_checked(bindings_obj, "requestSha256", violations)?,
        capture_sha256: req_sha256_checked(bindings_obj, "captureSha256", violations)?,
        model_manifest_sha256: req_sha256_checked(bindings_obj, "modelManifestSha256", violations)?,
        specification_manifest_sha256: req_sha256_checked(
            bindings_obj,
            "specificationManifestSha256",
            violations,
        )?,
    };

    if bindings.request_sha256 != request_sha256
        || bindings.capture_sha256 != capture_sha256
        || bindings.model_manifest_sha256 != model_manifest_sha256
        || bindings.specification_manifest_sha256 != specification_manifest_sha256
    {
        violations
            .push("audit.bindings digests differ from top-level manifest digests".to_string());
    }
    if !replay || !exact_type {
        violations.push(format!(
            "audit must certify replay=true and exactType=true (got replay={replay}, exactType={exact_type})"
        ));
    }
    if replayed_declarations == 0 {
        violations.push("audit.replayedDeclarations must be >= 1".to_string());
    }
    if subject_closure.is_empty() || model_closure.is_empty() || specification_closure.is_empty() {
        violations.push(
            "audit.{subjectClosure, modelClosure, specificationClosure} must all be non-empty"
                .to_string(),
        );
    }

    let valid_roots: &[&str] = match scope_kind.as_str() {
        "crate" => &[
            "Trusted.MirSemantics.CrateTheorem",
            "Trusted.MirSemantics.CrateTheoremV2",
            "Trusted.Framework.CrateMirEnvelopeTheorem",
        ],
        _ => &[
            "Trusted.MirSemantics.UnitTheorem",
            "Trusted.MirSemantics.UnitTheoremV2",
            "Trusted.Framework.UnitMirEnvelopeTheorem",
        ],
    };
    if !valid_roots.contains(&canonical_root.as_str()) {
        violations.push(format!(
            "audit.canonicalRoot `{canonical_root}` disagrees with scope.kind `{scope_kind}`"
        ));
    }

    let has_sorry_taint = taint_reasons.iter().any(|t| t == "sorry_in_proof");
    if has_sorry_taint && sorry_declarations.is_empty() {
        violations
            .push("`sorry_in_proof` taint requires non-empty audit.sorryDeclarations".to_string());
    }
    if !has_sorry_taint && !sorry_declarations.is_empty() {
        violations
            .push("non-empty audit.sorryDeclarations requires `sorry_in_proof` taint".to_string());
    }

    let audit_sources: Vec<AnnealAuditSourceEntry> = match audit_obj.get("sources") {
        None => Vec::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let o = v.as_object().ok_or_else(|| {
                    parse_err(
                        "RECEIPT_INVALID_FIELD",
                        format!("`audit.sources[{i}]` must be an object"),
                    )
                })?;
                Ok(AnnealAuditSourceEntry {
                    module: req_str(o, "module")?.to_owned(),
                    role: req_str(o, "role")?.to_owned(),
                    source_sha256: req_sha256_checked(o, "sourceSha256", violations)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => {
            return Err(parse_err(
                "RECEIPT_INVALID_FIELD",
                "`audit.sources` must be an array",
            ));
        }
    };

    let audit = AnnealAuditRecord {
        theorem,
        canonical_root,
        subject,
        specification,
        expected,
        axioms,
        sorry_declarations,
        replay,
        exact_type,
        replayed_declarations,
        checked_alternate_proofs,
        subject_closure,
        model_closure,
        specification_closure,
        bindings,
        sources: audit_sources,
        audit_mode,
        kernels_passed: opt_str_array(audit_obj, "kernelsPassed")?,
        kernels_skipped: opt_str_array(audit_obj, "kernelsSkipped")?,
        toolchain: audit_obj
            .get("toolchain")
            .and_then(Value::as_str)
            .map(str::to_owned),
    };

    let artifacts = root
        .get("artifacts")
        .and_then(Value::as_str)
        .map(str::to_owned);

    Ok(AnnealSuccessReceiptV3 {
        schema_version,
        status,
        taint_reasons,
        elaboration_sandbox,
        experimental,
        request_sha256,
        capture_sha256,
        capture_binary_sha256,
        model_manifest_sha256,
        specification_manifest_version,
        specification_manifest_sha256,
        spec_closure_sha256,
        toolchain_identity,
        correspondence_provenance,
        scope,
        selected,
        census,
        sources,
        configuration,
        audit,
        timing_ms,
        assumptions,
        deferred,
        spec_warnings,
        artifacts,
    })
}

// ---------------------------------------------------------------------------
// Decapod Typed Evidence Adapter & Assurance Dispositions (#2380 / #2381)
// ---------------------------------------------------------------------------

/// Distinct assurance dispositions preserved by the Decapod Anneal adapter.
/// None of these dispositions grants `decapod validate` readiness or
/// unconditional production soundness.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnealAssuranceDisposition {
    /// Machine-checked Lean theorem matched pinned spec, implementation,
    /// toolchain, containment, and trusted runner attestation — still
    /// conditional on accepted specification review and unfinished TCB audit.
    CheckedTheoremConditional,
    /// Proof succeeded only in reduced scope (e.g. `selected_unit` when
    /// whole-crate scope required), with taint (`unsandboxed_elaboration`,
    /// `unpinned_lean`, `sorry_in_proof`, `unmodeled_unstable_features`), or
    /// with excluded traits / assumed stubs.
    ScopedOrIncomplete,
    /// Specification was weakened, vacuous, or diverged from the independently
    /// accepted property specification / allowed foundational axioms.
    WeakenedOrVacuousSpec,
    /// Theorem failed (`proof_failed`), Rust feature/profile was unsupported
    /// (`unsupported`), or target/host platform is unsupported (e.g., macOS arm64).
    UnprovedOrUnsupported,
    /// Missing/mismatched pinned checker binary, infrastructure/compiler crash,
    /// malformed/incomplete receipt, envelope invariant violations, or
    /// fabricated/unattested receipt.
    CheckerOrInfrastructureFailure,
    /// Evidence no longer applies to the exact candidate commit, source files,
    /// compiler flags, capture/model/spec digests, toolchain, or assumptions.
    StaleOrInapplicable,
}

/// Explicitly tracks whether evidence came from an actual pinned runner or a
/// local synthetic qualification fixture (never conflated).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnealExecutionOrigin {
    LivePinnedRunner,
    SyntheticQualificationFixture,
    NotExecutedHostUnsupported,
}

/// Cryptographic runner attestation binding a receipt to an actual isolated
/// runner invocation over exact candidate commit and pinned executable digest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealRunnerAttestation {
    pub candidate_commit_sha: String,
    pub observed_executable_sha256: String,
    pub receipt_sha256: String,
    pub exit_code: i32,
    pub produced_by_trusted_runner: bool,
    pub attestation_sha256: String,
}

pub fn compute_anneal_runner_attestation(
    candidate_commit_sha: &str,
    observed_executable_sha256: &str,
    receipt_sha256: &str,
    exit_code: i32,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ANNEAL_RUNNER_ATTESTATION_DOMAIN.as_bytes());
    hasher.update(b"\0");
    hasher.update(candidate_commit_sha.as_bytes());
    hasher.update(b"\0");
    hasher.update(observed_executable_sha256.as_bytes());
    hasher.update(b"\0");
    hasher.update(receipt_sha256.as_bytes());
    hasher.update(b"\0");
    hasher.update(exit_code.to_string().as_bytes());
    format!("{:x}", hasher.finalize())
}

impl AnnealRunnerAttestation {
    pub fn signed_by_runner(
        candidate_commit_sha: &str,
        observed_executable_sha256: &str,
        receipt_sha256: &str,
        exit_code: i32,
    ) -> Self {
        let attestation_sha256 = compute_anneal_runner_attestation(
            candidate_commit_sha,
            observed_executable_sha256,
            receipt_sha256,
            exit_code,
        );
        Self {
            candidate_commit_sha: candidate_commit_sha.to_string(),
            observed_executable_sha256: observed_executable_sha256.to_string(),
            receipt_sha256: receipt_sha256.to_string(),
            exit_code,
            produced_by_trusted_runner: true,
            attestation_sha256,
        }
    }
}

/// Independently pinned authority context against which any Anneal Receipt v3
/// is evaluated. Candidate-authored output never mutates these expectations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealVerificationContext {
    pub repository_id: String,
    pub candidate_commit_sha: String,
    pub expected_property: AnnealPropertySpec,
    pub expected_source_digests: BTreeMap<String, String>,
    pub expected_request_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_capture_sha256: Option<String>,
    pub expected_capture_binary_sha256: String,
    pub expected_model_manifest_sha256: String,
    pub expected_executable_sha256: String,
    pub expected_lean_toolchain: String,
    pub expected_target_triple: String,
    pub expected_overflow_checks: bool,
    pub expected_panic_strategy: String,
    pub expected_edition: String,
    pub expected_cfg: Vec<String>,
    pub expected_assumptions: Vec<String>,
    pub require_crate_scope: bool,
    pub require_sandboxed_elaboration: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_attestation: Option<AnnealRunnerAttestation>,
    pub is_synthetic_qualification_fixture: bool,
}

/// Canonical Decapod typed evidence envelope translated from an Anneal receipt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealEvidenceEnvelope {
    pub schema: String,
    pub provider_id: String,
    pub upstream_metadata: AnnealUpstreamMetadata,
    pub disposition: AnnealAssuranceDisposition,
    pub execution_origin: AnnealExecutionOrigin,
    pub property_id: String,
    pub rust_symbol_path: String,
    pub candidate_commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_scope_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_theorem_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specification_declaration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specification_manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_binary_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lean_toolchain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_triple: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elaboration_sandbox: Option<String>,
    pub taint_reasons: Vec<String>,
    pub axioms: Vec<String>,
    pub assumptions: Vec<String>,
    pub deferred_review_surface: Vec<String>,
    pub rejection_codes: Vec<String>,
    pub details: Vec<String>,
    /// Always `false` for pinned `0.2.0-alpha`.
    pub tcb_audit_completed: bool,
    /// Always `false` for pinned `0.2.0-alpha`.
    pub review_surface_complete: bool,
    /// Always `false` — verification is orthogonal to `decapod validate`.
    pub grants_validation_readiness: bool,
    /// Always `false` — alpha verification never claims unconditional soundness.
    pub unconditional_soundness_claimed: bool,
    /// Always `true` until promoted through an explicit governance decision.
    pub advisory_only: bool,
}

fn base_envelope(
    context: &AnnealVerificationContext,
    disposition: AnnealAssuranceDisposition,
    origin: AnnealExecutionOrigin,
) -> AnnealEvidenceEnvelope {
    AnnealEvidenceEnvelope {
        schema: ANNEAL_EVIDENCE_ENVELOPE_SCHEMA.to_string(),
        provider_id: ANNEAL_PROVIDER_ID.to_string(),
        upstream_metadata: pinned_anneal_metadata(),
        disposition,
        execution_origin: origin,
        property_id: context.expected_property.property_id.clone(),
        rust_symbol_path: context.expected_property.rust_symbol_path.clone(),
        candidate_commit_sha: context.candidate_commit_sha.clone(),
        verified_scope_kind: None,
        canonical_theorem_root: None,
        specification_declaration: None,
        specification_manifest_sha256: None,
        capture_sha256: None,
        capture_binary_sha256: None,
        model_manifest_sha256: None,
        receipt_sha256: None,
        lean_toolchain: None,
        target_triple: None,
        elaboration_sandbox: None,
        taint_reasons: Vec::new(),
        axioms: Vec::new(),
        assumptions: Vec::new(),
        deferred_review_surface: Vec::new(),
        rejection_codes: Vec::new(),
        details: Vec::new(),
        tcb_audit_completed: ANNEAL_TCB_AUDIT_COMPLETED,
        review_surface_complete: ANNEAL_REVIEW_SURFACE_COMPLETE,
        grants_validation_readiness: false,
        unconditional_soundness_claimed: ANNEAL_PRODUCTION_SOUNDNESS_GUARANTEED,
        advisory_only: true,
    }
}

/// Evaluate raw Receipt Schema v3 JSON bytes against an independently pinned
/// `AnnealVerificationContext`, translating observed facts into Decapod's
/// typed evidence contract without inflating assurance.
pub fn evaluate_anneal_receipt_evidence(
    receipt_bytes: &[u8],
    context: &AnnealVerificationContext,
) -> AnnealEvidenceEnvelope {
    let origin = if context.is_synthetic_qualification_fixture {
        AnnealExecutionOrigin::SyntheticQualificationFixture
    } else {
        AnnealExecutionOrigin::LivePinnedRunner
    };

    let parsed = match parse_anneal_receipt_v3(receipt_bytes) {
        Ok(parsed) => parsed,
        Err(err) => {
            let mut env = base_envelope(
                context,
                AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
                origin,
            );
            env.rejection_codes.push(err.code);
            env.details.push(err.message);
            return env;
        }
    };

    let mut env = base_envelope(
        context,
        AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
        origin,
    );
    env.receipt_sha256 = Some(parsed.receipt_sha256.clone());

    // 1. Fail closed on envelope invariant violations or unrecognized fields.
    if !parsed.invariant_violations.is_empty() {
        env.rejection_codes
            .push("RECEIPT_INVARIANT_VIOLATION".to_string());
        env.details.extend(parsed.invariant_violations.clone());
        return env;
    }
    if !parsed.unrecognized_top_level_fields.is_empty() {
        env.rejection_codes
            .push("RECEIPT_UNRECOGNIZED_FIELDS".to_string());
        env.details.push(format!(
            "unrecognized Receipt Schema v3 fields rejected fail-closed: {}",
            parsed.unrecognized_top_level_fields.join(", ")
        ));
        return env;
    }

    // 2. Verify trusted runner attestation before accepting any claim.
    match &context.runner_attestation {
        None => {
            env.rejection_codes
                .push("MISSING_RUNNER_ATTESTATION".to_string());
            env.details.push(
                "Receipt lacks a trusted runner attestation; unattested or fabricated receipts are rejected.".to_string(),
            );
            return env;
        }
        Some(att) => {
            if !att.produced_by_trusted_runner {
                env.rejection_codes
                    .push("FABRICATED_OR_UNTRUSTED_RECEIPT".to_string());
                env.details.push(
                    "Receipt was not produced by a trusted isolated runner; self-attested output rejected.".to_string(),
                );
                return env;
            }
            let expected_att = compute_anneal_runner_attestation(
                &att.candidate_commit_sha,
                &att.observed_executable_sha256,
                &parsed.receipt_sha256,
                att.exit_code,
            );
            if att.receipt_sha256 != parsed.receipt_sha256 || att.attestation_sha256 != expected_att
            {
                env.rejection_codes
                    .push("RUNNER_ATTESTATION_DIGEST_MISMATCH".to_string());
                env.details.push(
                    "Runner attestation digest does not match observed receipt bytes.".to_string(),
                );
                return env;
            }
            if att.observed_executable_sha256 != context.expected_executable_sha256 {
                env.disposition = AnnealAssuranceDisposition::StaleOrInapplicable;
                env.rejection_codes
                    .push("CHECKER_EXECUTABLE_DIGEST_MISMATCH".to_string());
                env.details.push(
                    "Observed cargo-anneal executable digest differs from pinned executable digest."
                        .to_string(),
                );
                return env;
            }
            if att.candidate_commit_sha != context.candidate_commit_sha {
                env.disposition = AnnealAssuranceDisposition::StaleOrInapplicable;
                env.rejection_codes
                    .push("CANDIDATE_COMMIT_MISMATCH".to_string());
                env.details.push(format!(
                    "Receipt attested for candidate commit `{}` does not apply to current candidate `{}`.",
                    att.candidate_commit_sha, context.candidate_commit_sha
                ));
                return env;
            }
        }
    }

    // 3. Handle failure receipts honestly without collapsing classes.
    let success = match &parsed.receipt {
        AnnealReceiptV3::Failure(fail) => {
            env.elaboration_sandbox = fail.elaboration_sandbox.clone();
            env.taint_reasons = fail.taint_reasons.clone();
            match fail.status.as_str() {
                "proof_failed" => {
                    env.disposition = AnnealAssuranceDisposition::UnprovedOrUnsupported;
                    env.rejection_codes.push("PROOF_FAILED".to_string());
                }
                "unsupported" => {
                    env.disposition = AnnealAssuranceDisposition::UnprovedOrUnsupported;
                    env.rejection_codes
                        .push("UNSUPPORTED_RUST_FEATURE_OR_SCOPE".to_string());
                }
                "compiler_failed" => {
                    env.disposition = AnnealAssuranceDisposition::CheckerOrInfrastructureFailure;
                    env.rejection_codes.push("COMPILER_FAILED".to_string());
                }
                _ => {
                    env.disposition = AnnealAssuranceDisposition::CheckerOrInfrastructureFailure;
                    env.rejection_codes.push("TOOL_FAILED".to_string());
                }
            }
            env.details.push(format!(
                "Anneal status `{}` in phase `{}`: {}",
                fail.status, fail.phase, fail.detail
            ));
            return env;
        }
        AnnealReceiptV3::Success(s) => s,
    };

    // Populate observed receipt metadata onto the evidence envelope.
    env.verified_scope_kind = Some(success.scope.kind.clone());
    env.canonical_theorem_root = Some(success.audit.canonical_root.clone());
    env.specification_declaration = Some(success.audit.specification.clone());
    env.specification_manifest_sha256 = Some(success.specification_manifest_sha256.clone());
    env.capture_sha256 = Some(success.capture_sha256.clone());
    env.capture_binary_sha256 = Some(success.capture_binary_sha256.clone());
    env.model_manifest_sha256 = Some(success.model_manifest_sha256.clone());
    env.lean_toolchain = success.audit.toolchain.clone().or_else(|| {
        success
            .correspondence_provenance
            .build_lean_toolchain
            .clone()
    });
    env.target_triple = Some(success.configuration.target.clone());
    env.elaboration_sandbox = Some(success.elaboration_sandbox.clone());
    env.taint_reasons = success.taint_reasons.clone();
    env.axioms = success.audit.axioms.clone();
    env.assumptions = success.assumptions.clone();
    env.deferred_review_surface = success.deferred.clone();

    // 4. Reject deliberately weakened or vacuous specifications fail-closed.
    if let Err(err) = context.expected_property.verify_accepted_digest() {
        env.disposition = AnnealAssuranceDisposition::WeakenedOrVacuousSpec;
        env.rejection_codes
            .push("ACCEPTED_SPEC_DIGEST_TAMPERED".to_string());
        env.details.push(err);
        return env;
    }

    let fatal_warnings: Vec<&AnnealSpecWarning> = success
        .spec_warnings
        .iter()
        .filter(|w| FATAL_SPEC_WARNING_CODES.contains(&w.code.as_str()))
        .collect();
    if !fatal_warnings.is_empty() {
        env.disposition = AnnealAssuranceDisposition::WeakenedOrVacuousSpec;
        env.rejection_codes
            .push("VACUOUS_OR_WEAKENED_SPEC_WARNING".to_string());
        for w in fatal_warnings {
            env.details.push(format!(
                "fatal spec warning `{}` on `{}`: {}",
                w.code, w.declaration, w.message
            ));
        }
        return env;
    }

    if success.audit.specification != context.expected_property.lean_specification_declaration {
        env.disposition = AnnealAssuranceDisposition::WeakenedOrVacuousSpec;
        env.rejection_codes
            .push("SPECIFICATION_DECLARATION_MISMATCH".to_string());
        env.details.push(format!(
            "receipt checked specification `{}`, but independently accepted property requires `{}`",
            success.audit.specification, context.expected_property.lean_specification_declaration
        ));
        return env;
    }

    let disallowed_axioms: Vec<&str> = success
        .audit
        .axioms
        .iter()
        .map(String::as_str)
        .filter(|ax| !ALLOWED_FOUNDATION_AXIOMS.contains(ax))
        .collect();
    if !disallowed_axioms.is_empty() {
        env.disposition = AnnealAssuranceDisposition::WeakenedOrVacuousSpec;
        env.rejection_codes
            .push("DISALLOWED_LEAN_AXIOM_USED".to_string());
        env.details.push(format!(
            "receipt reached non-foundational Lean axiom(s): {}",
            disallowed_axioms.join(", ")
        ));
        return env;
    }

    // 5. Reject unsupported target triple.
    if success.configuration.target != ANNEAL_SUPPORTED_TARGET
        || success.configuration.target != context.expected_target_triple
    {
        env.disposition = AnnealAssuranceDisposition::UnprovedOrUnsupported;
        env.rejection_codes
            .push("UNSUPPORTED_TARGET_TRIPLE".to_string());
        env.details.push(format!(
            "receipt target `{}` is unsupported for pinned Anneal Profile v1 (expected `{}`)",
            success.configuration.target, context.expected_target_triple
        ));
        return env;
    }

    // 6. Reject stale or inapplicable evidence (source, compiler, spec manifest,
    //    capture/proof, model, toolchain, or assumption drift).
    let mut stale_codes = Vec::new();
    let mut stale_details = Vec::new();

    if success.specification_manifest_sha256
        != context.expected_property.specification_manifest_sha256
    {
        stale_codes.push("SPECIFICATION_MANIFEST_DRIFT".to_string());
        stale_details.push(
            "receipt specification_manifest_sha256 does not match pinned accepted specification manifest digest."
                .to_string(),
        );
    }

    if success.request_sha256 != context.expected_request_sha256 {
        stale_codes.push("REQUEST_DIGEST_DRIFT".to_string());
        stale_details
            .push("receipt request_sha256 does not match pinned request digest.".to_string());
    }

    if let Some(ref expected_cap) = context.expected_capture_sha256
        && &success.capture_sha256 != expected_cap
    {
        stale_codes.push("CAPTURE_OR_PROOF_DIGEST_DRIFT".to_string());
        stale_details
            .push("receipt capture_sha256 differs from pinned captured MIR digest.".to_string());
    }

    if success.capture_binary_sha256 != context.expected_capture_binary_sha256 {
        stale_codes.push("CAPTURE_BINARY_DIGEST_MISMATCH".to_string());
        stale_details.push(
            "receipt capture_binary_sha256 differs from pinned capture driver digest.".to_string(),
        );
    }

    if success.model_manifest_sha256 != context.expected_model_manifest_sha256 {
        stale_codes.push("MODEL_MANIFEST_DRIFT".to_string());
        stale_details.push(
            "receipt model_manifest_sha256 differs from pinned Lean MIR semantics model digest."
                .to_string(),
        );
    }

    match env.lean_toolchain.as_deref() {
        Some(observed) if observed == context.expected_lean_toolchain => {}
        Some(observed) => {
            stale_codes.push("LEAN_TOOLCHAIN_MISMATCH".to_string());
            stale_details.push(format!(
                "receipt Lean toolchain `{observed}` differs from pinned `{}`",
                context.expected_lean_toolchain
            ));
        }
        None => {
            stale_codes.push("LEAN_TOOLCHAIN_MISSING".to_string());
            stale_details
                .push("receipt omitted Lean toolchain identity; cannot verify pin.".to_string());
        }
    }

    let observed_sources: BTreeMap<&str, &str> = success
        .sources
        .iter()
        .map(|s| (s.relative_path.as_str(), s.sha256.as_str()))
        .collect();
    for (rel_path, expected_sha) in &context.expected_source_digests {
        match observed_sources.get(rel_path.as_str()) {
            Some(observed_sha) if *observed_sha == expected_sha.as_str() => {}
            Some(_) => {
                stale_codes.push("SOURCE_DIGEST_DRIFT".to_string());
                stale_details.push(format!(
                    "source file `{rel_path}` SHA-256 in receipt differs from candidate source."
                ));
            }
            None => {
                stale_codes.push("SOURCE_FILE_MISSING_FROM_RECEIPT".to_string());
                stale_details.push(format!(
                    "expected candidate source file `{rel_path}` absent from receipt sources."
                ));
            }
        }
    }

    if success.configuration.overflow_checks != context.expected_overflow_checks
        || success.configuration.panic != context.expected_panic_strategy
        || success.configuration.edition != context.expected_edition
        || success.configuration.cfg != context.expected_cfg
    {
        stale_codes.push("COMPILER_CONFIG_DRIFT".to_string());
        stale_details.push(
            "receipt compilation configuration (overflow_checks/panic/edition/cfg) differs from pinned capture configuration."
                .to_string(),
        );
    }

    let expected_assumptions: BTreeSet<&str> = context
        .expected_assumptions
        .iter()
        .map(String::as_str)
        .collect();
    let observed_assumptions: BTreeSet<&str> =
        success.assumptions.iter().map(String::as_str).collect();
    if observed_assumptions != expected_assumptions {
        stale_codes.push("ASSUMPTION_SET_DRIFT".to_string());
        stale_details.push(
            "receipt assumptions differ from independently pinned declared assumptions."
                .to_string(),
        );
    }

    if !stale_codes.is_empty() {
        env.disposition = AnnealAssuranceDisposition::StaleOrInapplicable;
        env.rejection_codes = stale_codes;
        env.details = stale_details;
        return env;
    }

    // 7. Distinguish scoped / incomplete / tainted verifications honestly.
    let mut scoped_codes = Vec::new();
    let mut scoped_details = Vec::new();

    if context.require_sandboxed_elaboration && success.elaboration_sandbox == "none" {
        scoped_codes.push("UNSANDBOXED_ELABORATION_TAINT".to_string());
        scoped_details.push(
            "Lean elaboration ran without OS containment (`elaboration_sandbox = none`)."
                .to_string(),
        );
    }
    if !success.taint_reasons.is_empty() {
        scoped_codes.push("RECEIPT_TAINTED".to_string());
        scoped_details.push(format!(
            "receipt carries taint atom(s): {}",
            success.taint_reasons.join(", ")
        ));
    }
    if success.experimental {
        scoped_codes.push("EXPERIMENTAL_CANDIDATE_FEATURES".to_string());
        scoped_details.push("receipt enabled experimental candidate features.".to_string());
    }
    if context.require_crate_scope && success.scope.kind != "crate" {
        scoped_codes.push("SELECTED_UNIT_SCOPE_ONLY".to_string());
        scoped_details.push(format!(
            "receipt verified `{}` scope rather than required whole-crate `crate` scope.",
            success.scope.kind
        ));
    }
    if !success.scope.excluded_traits.is_empty() || !success.scope.assumed_stubs.is_empty() {
        scoped_codes.push("PARTIAL_SCOPE_EXCLUSIONS_OR_STUBS".to_string());
        scoped_details
            .push("receipt excludes trait implementations or relies on assumed stubs.".to_string());
    }

    if !scoped_codes.is_empty() {
        env.disposition = AnnealAssuranceDisposition::ScopedOrIncomplete;
        env.rejection_codes = scoped_codes;
        env.details = scoped_details;
        return env;
    }

    // 8. All checks passed -> conditional machine-checked theorem (never
    //    unconditional soundness or Decapod validation readiness).
    env.disposition = AnnealAssuranceDisposition::CheckedTheoremConditional;
    env.details.push(format!(
        "Checked theorem `{}` ({}) over `{}` with `{}` containment; conditional on independent specification review (spec_review_established={}) and unfinished Anneal 0.2.0-alpha TCB audit.",
        success.audit.theorem,
        success.audit.canonical_root,
        context.expected_property.rust_symbol_path,
        success.elaboration_sandbox,
        context.expected_property.spec_review_established,
    ));
    env
}

// ---------------------------------------------------------------------------
// Optional Isolated Capability Discovery & Pinned Invocation
// ---------------------------------------------------------------------------

/// Pinned executable descriptor for optional local `cargo-anneal` invocation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealExecutablePin {
    pub executable_path: PathBuf,
    pub expected_sha256: String,
    pub expected_version: String,
    pub timeout_secs: u64,
}

/// Fail-closed capability discovery report for the optional Anneal provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealCapabilityReport {
    pub provider_id: String,
    pub host_target: String,
    pub supported_target: String,
    pub host_supported: bool,
    pub binary_present: bool,
    pub binary_digest_verified: bool,
    pub available: bool,
    pub disposition: AnnealAssuranceDisposition,
    pub reason_code: String,
    pub detail: String,
}

pub fn current_host_target_triple() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
    )))]
    {
        "unknown-unsupported-host"
    }
}

/// Discover whether a pinned `cargo-anneal` binary is available and supported
/// on `host_target`. Never auto-downloads or resolves unpinned `PATH` entries.
pub fn discover_anneal_capability(
    pin: Option<&AnnealExecutablePin>,
    host_target: &str,
) -> AnnealCapabilityReport {
    if host_target != ANNEAL_SUPPORTED_TARGET {
        return AnnealCapabilityReport {
            provider_id: ANNEAL_PROVIDER_ID.to_string(),
            host_target: host_target.to_string(),
            supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
            host_supported: false,
            binary_present: false,
            binary_digest_verified: false,
            available: false,
            disposition: AnnealAssuranceDisposition::UnprovedOrUnsupported,
            reason_code: "ANNEAL_HOST_TARGET_UNSUPPORTED".to_string(),
            detail: format!(
                "Host target `{host_target}` is unsupported by pinned Google Anneal `{ANNEAL_PINNED_VERSION}` ({ANNEAL_SUPPORTED_PROFILE}); requires `{ANNEAL_SUPPORTED_TARGET}` with ExecSeal (`linux_bwrap` or `linux_landlock_seccomp`)."
            ),
        };
    }

    let Some(pin) = pin else {
        return AnnealCapabilityReport {
            provider_id: ANNEAL_PROVIDER_ID.to_string(),
            host_target: host_target.to_string(),
            supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
            host_supported: true,
            binary_present: false,
            binary_digest_verified: false,
            available: false,
            disposition: AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
            reason_code: "ANNEAL_BINARY_NOT_CONFIGURED".to_string(),
            detail: "No pinned cargo-anneal executable configured; auto-download and ambient PATH lookup are disabled.".to_string(),
        };
    };

    if !pin.executable_path.is_file() {
        return AnnealCapabilityReport {
            provider_id: ANNEAL_PROVIDER_ID.to_string(),
            host_target: host_target.to_string(),
            supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
            host_supported: true,
            binary_present: false,
            binary_digest_verified: false,
            available: false,
            disposition: AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
            reason_code: "ANNEAL_BINARY_MISSING".to_string(),
            detail: format!(
                "Pinned cargo-anneal executable not found at `{}`.",
                pin.executable_path.display()
            ),
        };
    }

    let bytes = match fs::read(&pin.executable_path) {
        Ok(b) => b,
        Err(err) => {
            return AnnealCapabilityReport {
                provider_id: ANNEAL_PROVIDER_ID.to_string(),
                host_target: host_target.to_string(),
                supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
                host_supported: true,
                binary_present: true,
                binary_digest_verified: false,
                available: false,
                disposition: AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
                reason_code: "ANNEAL_BINARY_UNREADABLE".to_string(),
                detail: format!("Failed to read pinned cargo-anneal binary: {err}"),
            };
        }
    };

    let actual_sha = sha256_hex(&bytes);
    if !is_sha256_hex(&pin.expected_sha256) || actual_sha != pin.expected_sha256 {
        return AnnealCapabilityReport {
            provider_id: ANNEAL_PROVIDER_ID.to_string(),
            host_target: host_target.to_string(),
            supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
            host_supported: true,
            binary_present: true,
            binary_digest_verified: false,
            available: false,
            disposition: AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
            reason_code: "ANNEAL_BINARY_DIGEST_MISMATCH".to_string(),
            detail: format!(
                "Pinned cargo-anneal SHA-256 mismatch (expected `{}`, observed `{actual_sha}`).",
                pin.expected_sha256
            ),
        };
    }

    AnnealCapabilityReport {
        provider_id: ANNEAL_PROVIDER_ID.to_string(),
        host_target: host_target.to_string(),
        supported_target: ANNEAL_SUPPORTED_TARGET.to_string(),
        host_supported: true,
        binary_present: true,
        binary_digest_verified: true,
        available: true,
        disposition: AnnealAssuranceDisposition::CheckedTheoremConditional,
        reason_code: "ANNEAL_PINNED_BINARY_READY".to_string(),
        detail: format!(
            "Pinned cargo-anneal `{}` verified by SHA-256 at `{}`.",
            pin.expected_version,
            pin.executable_path.display()
        ),
    }
}

/// Invoke an independently pinned `cargo-anneal` executable with a scrubbed
/// environment and fail closed on unsupported host, missing/tampered binary,
/// non-zero infrastructure error, or invalid Receipt Schema v3 output.
pub fn invoke_pinned_anneal(
    pin: &AnnealExecutablePin,
    request_path: &Path,
    work_dir: &Path,
    context: &AnnealVerificationContext,
    host_target: &str,
) -> AnnealEvidenceEnvelope {
    let cap = discover_anneal_capability(Some(pin), host_target);
    if !cap.available {
        let origin = if !cap.host_supported {
            AnnealExecutionOrigin::NotExecutedHostUnsupported
        } else if context.is_synthetic_qualification_fixture {
            AnnealExecutionOrigin::SyntheticQualificationFixture
        } else {
            AnnealExecutionOrigin::LivePinnedRunner
        };
        let mut env = base_envelope(context, cap.disposition, origin);
        env.target_triple = Some(host_target.to_string());
        env.rejection_codes.push(cap.reason_code);
        env.details.push(cap.detail);
        return env;
    }

    let origin = if context.is_synthetic_qualification_fixture {
        AnnealExecutionOrigin::SyntheticQualificationFixture
    } else {
        AnnealExecutionOrigin::LivePinnedRunner
    };

    if !request_path.is_file() {
        let mut env = base_envelope(
            context,
            AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
            origin,
        );
        env.rejection_codes
            .push("ANNEAL_REQUEST_FILE_MISSING".to_string());
        env.details.push(format!(
            "Anneal request file not found at `{}`.",
            request_path.display()
        ));
        return env;
    }

    let output = Command::new(&pin.executable_path)
        .current_dir(work_dir)
        .env_clear()
        .env("LC_ALL", "C")
        .args(["verify", "--request"])
        .arg(request_path)
        .args(["--format", "json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let output = match output {
        Ok(out) => out,
        Err(err) => {
            let mut env = base_envelope(
                context,
                AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
                origin,
            );
            env.rejection_codes
                .push("ANNEAL_EXECUTION_SPAWN_FAILED".to_string());
            env.details.push(format!(
                "Failed to execute pinned cargo-anneal binary: {err}"
            ));
            return env;
        }
    };

    let exit_code = output.status.code().unwrap_or(-1);
    let receipt_bytes = output.stdout;
    if receipt_bytes.is_empty() {
        let mut env = base_envelope(
            context,
            AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
            origin,
        );
        env.rejection_codes
            .push("ANNEAL_EMPTY_RECEIPT_OUTPUT".to_string());
        env.details.push(format!(
            "Pinned cargo-anneal exited with code {exit_code} and emitted no Receipt Schema v3 JSON."
        ));
        return env;
    }

    let receipt_sha256 = sha256_hex(&receipt_bytes);
    let mut attested_ctx = context.clone();
    attested_ctx.runner_attestation = Some(AnnealRunnerAttestation::signed_by_runner(
        &context.candidate_commit_sha,
        &pin.expected_sha256,
        &receipt_sha256,
        exit_code,
    ));

    let mut env = evaluate_anneal_receipt_evidence(&receipt_bytes, &attested_ctx);
    if exit_code != 0 && env.disposition == AnnealAssuranceDisposition::CheckedTheoremConditional {
        env.disposition = AnnealAssuranceDisposition::CheckerOrInfrastructureFailure;
        env.rejection_codes
            .push("ANNEAL_NONZERO_EXIT_CONTRADICTION".to_string());
        env.details.push(format!(
            "Pinned cargo-anneal exited non-zero ({exit_code}) despite claiming a passing receipt; rejected fail-closed."
        ));
    }
    env
}

// ---------------------------------------------------------------------------
// Controlled 7-Case Synthetic Qualification Corpus & Comparative Assessment
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QualificationCaseOutcome {
    pub case_id: String,
    pub description: String,
    pub expected_disposition: AnnealAssuranceDisposition,
    pub observed_disposition: AnnealAssuranceDisposition,
    pub passed: bool,
    pub rejection_codes: Vec<String>,
    pub execution_origin: AnnealExecutionOrigin,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealQualificationReport {
    pub schema: String,
    pub upstream_metadata: AnnealUpstreamMetadata,
    pub synthetic_fixtures_only: bool,
    pub live_lean_executed: bool,
    pub host_target: String,
    pub pilot_conformance: PilotConformanceOutcome,
    pub cases: Vec<QualificationCaseOutcome>,
    pub all_cases_passed: bool,
    pub measured_corpus_ms: u64,
    pub retained_receipt_bytes_avg: usize,
}

/// Build a canonical synthetic Receipt Schema v3 JSON value and matching
/// independently pinned `AnnealVerificationContext` for the `#1907`
/// `CapacityAccountingState::conservation_holds` pilot subject.
///
/// Explicitly marks `is_synthetic_qualification_fixture = true` so synthetic
/// qualification evidence can never impersonate live Lean execution.
pub fn build_synthetic_valid_receipt_and_context() -> (Value, AnnealVerificationContext) {
    let property = pilot_capacity_conservation_spec();
    let source_sha = sha256_hex(b"src/decapod/core/formal_obligations.rs#pilot-v1");
    let request_sha = sha256_hex(b"anneal-request-v1-capacity-conservation");
    let capture_sha = sha256_hex(b"anneal-captured-mir-capacity-conservation");
    let capture_bin_sha = sha256_hex(b"anneal-rustc-capture-binary-0.2.0-alpha");
    let model_manifest_sha = sha256_hex(b"anneal-mir-semantics-profile-v1-model");
    let exec_sha = sha256_hex(b"cargo-anneal-pinned-binary-0.2.0-alpha");
    let spec_src_sha = pilot_lean_spec_source_sha256();
    let candidate_commit = "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string();

    let assumptions = vec![
        "faithful pinned compiler capture (-Copt-level=0 -Cdebug-assertions=no)".to_string(),
        "host rustc executes outside ExecSeal Lean sandbox".to_string(),
    ];

    let receipt = serde_json::json!({
        "schema_version": ANNEAL_RECEIPT_SCHEMA_VERSION,
        "status": "selected_unit_verified",
        "taint_reasons": [],
        "elaboration_sandbox": "linux_bwrap",
        "experimental": false,
        "request_sha256": request_sha,
        "capture_sha256": capture_sha,
        "capture_binary_sha256": capture_bin_sha,
        "toolchain_identity": {
            "sha256_locked": ["Lean executable in foundation-lock.json"],
            "sha256_recorded": ["capture executable as capture_binary_sha256"],
            "unhashed": ["Rust compiler and sysroot"]
        },
        "model_manifest_sha256": model_manifest_sha,
        "specification_manifest_version": ANNEAL_SPECIFICATION_MANIFEST_VERSION,
        "specification_manifest_sha256": property.specification_manifest_sha256,
        "correspondence_provenance": {
            "applicable": false,
            "reason": "Pass 2 correspondence provenance is decoupled from cargo-anneal; verify repository correspondence via anneal-audit --require-correspondence",
            "build_lean_toolchain": ANNEAL_PINNED_LEAN_TOOLCHAIN
        },
        "scope": {
            "kind": "selected_unit",
            "roots": ["decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"]
        },
        "selected": [{
            "def_id": 0,
            "path": "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds",
            "body_index": 0
        }],
        "census": [{
            "def_id": 0,
            "path": "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds",
            "kind": "fn",
            "has_body": true,
            "selected": true,
            "required": true
        }],
        "sources": [{
            "relative_path": "src/decapod/core/formal_obligations.rs",
            "sha256": source_sha
        }],
        "configuration": {
            "crate_root": "src/decapod/lib.rs",
            "crate_name": "decapod",
            "crate_type": "lib",
            "panic": "unwind",
            "edition": "2024",
            "target": ANNEAL_SUPPORTED_TARGET,
            "cfg": [],
            "env": {},
            "opt_level": 0,
            "debug_assertions": false,
            "overflow_checks": true,
            "mir_preserve_ub": true,
            "pointer_bits": 64,
            "endian": "little",
            "declared_source_files": ["src/decapod/core/formal_obligations.rs"]
        },
        "audit": {
            "theorem": "Proof.verify",
            "canonicalRoot": "Trusted.MirSemantics.UnitTheorem",
            "subject": "Captured.program",
            "specification": property.lean_specification_declaration,
            "graph": { "Init.Prelude": [] },
            "expected": "Expected.claim",
            "axioms": ["propext"],
            "sorryDeclarations": [],
            "replay": true,
            "exactType": true,
            "replayedDeclarations": 64,
            "checkedAlternateProofs": 0,
            "subjectClosure": [{ "name": "Captured.program", "module": "Captured" }],
            "modelClosure": [{ "name": "Trusted.MirSemantics.UnitTheorem", "module": "Trusted.MirSemantics" }],
            "specificationClosure": [{ "name": property.lean_specification_declaration, "module": "Spec" }],
            "bindings": {
                "requestSha256": request_sha,
                "captureSha256": capture_sha,
                "modelManifestSha256": model_manifest_sha,
                "specificationManifestSha256": property.specification_manifest_sha256
            },
            "sources": [{ "module": "Spec", "role": "specification", "sourceSha256": spec_src_sha }],
            "toolchain": ANNEAL_PINNED_LEAN_TOOLCHAIN
        },
        "timing_ms": { "capture": 18, "proof_and_audit": 47, "total": 65 },
        "assumptions": assumptions,
        "deferred": ["complete review-surface reporting"],
        "spec_warnings": []
    });

    let bytes = serde_json::to_vec(&receipt).expect("synthetic receipt serializes");
    let receipt_sha = sha256_hex(&bytes);

    let ctx = AnnealVerificationContext {
        repository_id: "DecapodLabs/decapod".to_string(),
        candidate_commit_sha: candidate_commit.clone(),
        expected_property: property,
        expected_source_digests: BTreeMap::from([(
            "src/decapod/core/formal_obligations.rs".to_string(),
            source_sha,
        )]),
        expected_request_sha256: request_sha,
        expected_capture_sha256: Some(capture_sha),
        expected_capture_binary_sha256: capture_bin_sha,
        expected_model_manifest_sha256: model_manifest_sha,
        expected_executable_sha256: exec_sha.clone(),
        expected_lean_toolchain: ANNEAL_PINNED_LEAN_TOOLCHAIN.to_string(),
        expected_target_triple: ANNEAL_SUPPORTED_TARGET.to_string(),
        expected_overflow_checks: true,
        expected_panic_strategy: "unwind".to_string(),
        expected_edition: "2024".to_string(),
        expected_cfg: Vec::new(),
        expected_assumptions: assumptions,
        require_crate_scope: false,
        require_sandboxed_elaboration: true,
        runner_attestation: Some(AnnealRunnerAttestation::signed_by_runner(
            &candidate_commit,
            &exec_sha,
            &receipt_sha,
            0,
        )),
        is_synthetic_qualification_fixture: true,
    };

    (receipt, ctx)
}

fn attest_synthetic(
    receipt: &Value,
    base_ctx: &AnnealVerificationContext,
    exit_code: i32,
) -> (Vec<u8>, AnnealVerificationContext) {
    let bytes = serde_json::to_vec(receipt).expect("receipt serializes");
    let receipt_sha = sha256_hex(&bytes);
    let mut ctx = base_ctx.clone();
    ctx.runner_attestation = Some(AnnealRunnerAttestation::signed_by_runner(
        &ctx.candidate_commit_sha,
        &ctx.expected_executable_sha256,
        &receipt_sha,
        exit_code,
    ));
    (bytes, ctx)
}

/// Execute the full 7-case controlled synthetic qualification corpus required
/// by `#2381`. Explicitly labels all fixture runs as synthetic (`live_lean_executed = false`)
/// and binds real executable conformance checks to `#1907`'s `CapacityAccountingState`.
pub fn run_synthetic_qualification_corpus() -> AnnealQualificationReport {
    let started = Instant::now();
    let pilot_conformance = verify_pilot_subject_rust_conformance();
    let (valid_json, valid_ctx) = build_synthetic_valid_receipt_and_context();

    let mut cases = Vec::new();
    let mut total_receipt_bytes = 0usize;
    let mut receipt_count = 0usize;

    // Case 1: Valid theorem & matching implementation + matching pinned spec/toolchain/containment.
    let (valid_bytes, c1_ctx) = attest_synthetic(&valid_json, &valid_ctx, 0);
    total_receipt_bytes += valid_bytes.len();
    receipt_count += 1;
    let c1 = evaluate_anneal_receipt_evidence(&valid_bytes, &c1_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_1_valid_conditional_theorem".to_string(),
        description: "Valid theorem, matching implementation, pinned spec/toolchain, and linux_bwrap containment -> CheckedTheoremConditional (tcb_audit_completed=false, grants_validation_readiness=false).".to_string(),
        expected_disposition: AnnealAssuranceDisposition::CheckedTheoremConditional,
        observed_disposition: c1.disposition,
        passed: c1.disposition == AnnealAssuranceDisposition::CheckedTheoremConditional
            && !c1.tcb_audit_completed
            && !c1.grants_validation_readiness
            && !c1.unconditional_soundness_claimed
            && c1.execution_origin == AnnealExecutionOrigin::SyntheticQualificationFixture,
        rejection_codes: c1.rejection_codes,
        execution_origin: c1.execution_origin,
    });

    // Case 2: Known incorrect implementation against unchanged accepted property.
    let bad_impl_receipt = serde_json::json!({
        "schema_version": ANNEAL_RECEIPT_SCHEMA_VERSION,
        "status": "proof_failed",
        "taint_reasons": [],
        "elaboration_sandbox": "linux_bwrap",
        "phase": "audit",
        "detail": "Proof.verify failed: CapacityAccountingState::conservation_holds implementation wraps u64 sum instead of checked_add"
    });
    let (c2_bytes, c2_ctx) = attest_synthetic(&bad_impl_receipt, &valid_ctx, 1);
    total_receipt_bytes += c2_bytes.len();
    receipt_count += 1;
    let c2 = evaluate_anneal_receipt_evidence(&c2_bytes, &c2_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_2_known_incorrect_implementation".to_string(),
        description: "Known incorrect implementation against unchanged accepted property -> rejected UnprovedOrUnsupported.".to_string(),
        expected_disposition: AnnealAssuranceDisposition::UnprovedOrUnsupported,
        observed_disposition: c2.disposition,
        passed: c2.disposition == AnnealAssuranceDisposition::UnprovedOrUnsupported
            && c2.rejection_codes.iter().any(|c| c == "PROOF_FAILED"),
        rejection_codes: c2.rejection_codes,
        execution_origin: c2.execution_origin,
    });

    // Case 3: Deliberately vacuous or weakened specification vs independently accepted intent digest.
    let mut vacuous_receipt = valid_json.clone();
    vacuous_receipt["spec_warnings"] = serde_json::json!([{
        "code": "unsatisfiable_safety",
        "declaration": "Spec.capacityConservationSpecs",
        "message": "precondition is unsatisfiable (requires false), making postcondition vacuously true"
    }]);
    let (c3_bytes, c3_ctx) = attest_synthetic(&vacuous_receipt, &valid_ctx, 0);
    total_receipt_bytes += c3_bytes.len();
    receipt_count += 1;
    let c3 = evaluate_anneal_receipt_evidence(&c3_bytes, &c3_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_3_vacuous_or_weakened_specification".to_string(),
        description: "Deliberately vacuous or weakened specification vs independently accepted intent digest -> rejected WeakenedOrVacuousSpec.".to_string(),
        expected_disposition: AnnealAssuranceDisposition::WeakenedOrVacuousSpec,
        observed_disposition: c3.disposition,
        passed: c3.disposition == AnnealAssuranceDisposition::WeakenedOrVacuousSpec
            && c3.rejection_codes
                .iter()
                .any(|c| c == "VACUOUS_OR_WEAKENED_SPEC_WARNING"),
        rejection_codes: c3.rejection_codes,
        execution_origin: c3.execution_origin,
    });

    // Case 4: Changed compiler / source / specification / proof / assumption digest -> invalidated StaleOrInapplicable.
    let mut drifted_receipt = valid_json.clone();
    drifted_receipt["configuration"]["overflow_checks"] = serde_json::json!(false);
    drifted_receipt["sources"][0]["sha256"] =
        serde_json::json!(sha256_hex(b"modified-formal-obligations-source"));
    drifted_receipt["assumptions"] = serde_json::json!([
        "faithful pinned compiler capture (-Copt-level=0 -Cdebug-assertions=no)",
        "unapproved extra assumption injected by candidate"
    ]);
    let (c4_bytes, c4_ctx) = attest_synthetic(&drifted_receipt, &valid_ctx, 0);
    total_receipt_bytes += c4_bytes.len();
    receipt_count += 1;
    let c4 = evaluate_anneal_receipt_evidence(&c4_bytes, &c4_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_4_drifted_compiler_source_assumption".to_string(),
        description: "Changed compiler setting, source digest, or assumption set -> invalidated StaleOrInapplicable.".to_string(),
        expected_disposition: AnnealAssuranceDisposition::StaleOrInapplicable,
        observed_disposition: c4.disposition,
        passed: c4.disposition == AnnealAssuranceDisposition::StaleOrInapplicable
            && c4.rejection_codes.iter().any(|c| c == "COMPILER_CONFIG_DRIFT")
            && c4.rejection_codes.iter().any(|c| c == "SOURCE_DIGEST_DRIFT")
            && c4.rejection_codes.iter().any(|c| c == "ASSUMPTION_SET_DRIFT"),
        rejection_codes: c4.rejection_codes,
        execution_origin: c4.execution_origin,
    });

    // Case 5: Unsupported Rust feature or unsupported target (`aarch64-apple-darwin`).
    let mut unsupported_target = valid_json.clone();
    unsupported_target["configuration"]["target"] = serde_json::json!("aarch64-apple-darwin");
    let (c5_bytes, c5_ctx) = attest_synthetic(&unsupported_target, &valid_ctx, 0);
    total_receipt_bytes += c5_bytes.len();
    receipt_count += 1;
    let c5 = evaluate_anneal_receipt_evidence(&c5_bytes, &c5_ctx);
    let macos_cap = discover_anneal_capability(None, "aarch64-apple-darwin");
    cases.push(QualificationCaseOutcome {
        case_id: "case_5_unsupported_feature_or_target".to_string(),
        description:
            "Unsupported target (`aarch64-apple-darwin`) or Rust feature -> UnprovedOrUnsupported."
                .to_string(),
        expected_disposition: AnnealAssuranceDisposition::UnprovedOrUnsupported,
        observed_disposition: c5.disposition,
        passed: c5.disposition == AnnealAssuranceDisposition::UnprovedOrUnsupported
            && !macos_cap.available
            && !macos_cap.host_supported
            && macos_cap.disposition == AnnealAssuranceDisposition::UnprovedOrUnsupported,
        rejection_codes: c5.rejection_codes,
        execution_origin: c5.execution_origin,
    });

    // Case 6: Incomplete / truncated / unsandboxed / fabricated receipt.
    let mut fabricated_ctx = valid_ctx.clone();
    if let Some(ref mut att) = fabricated_ctx.runner_attestation {
        att.produced_by_trusted_runner = false;
    }
    let c6 = evaluate_anneal_receipt_evidence(&valid_bytes, &fabricated_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_6_incomplete_or_fabricated_receipt".to_string(),
        description: "Fabricated/unattested receipt (and truncated/unsandboxed variants tested separately) -> rejected fail-closed CheckerOrInfrastructureFailure.".to_string(),
        expected_disposition: AnnealAssuranceDisposition::CheckerOrInfrastructureFailure,
        observed_disposition: c6.disposition,
        passed: c6.disposition == AnnealAssuranceDisposition::CheckerOrInfrastructureFailure
            && c6.rejection_codes
                .iter()
                .any(|c| c == "FABRICATED_OR_UNTRUSTED_RECEIPT"),
        rejection_codes: c6.rejection_codes,
        execution_origin: c6.execution_origin,
    });

    // Case 7: Mismatched toolchain or candidate SHA.
    let mut mismatched_commit_ctx = valid_ctx.clone();
    mismatched_commit_ctx.candidate_commit_sha =
        "1111111111111111111111111111111111111111".to_string();
    let c7 = evaluate_anneal_receipt_evidence(&valid_bytes, &mismatched_commit_ctx);
    cases.push(QualificationCaseOutcome {
        case_id: "case_7_mismatched_toolchain_or_candidate".to_string(),
        description: "Mismatched candidate commit SHA (and toolchain mismatch tested separately) -> rejected StaleOrInapplicable.".to_string(),
        expected_disposition: AnnealAssuranceDisposition::StaleOrInapplicable,
        observed_disposition: c7.disposition,
        passed: c7.disposition == AnnealAssuranceDisposition::StaleOrInapplicable
            && c7.rejection_codes
                .iter()
                .any(|c| c == "CANDIDATE_COMMIT_MISMATCH"),
        rejection_codes: c7.rejection_codes,
        execution_origin: c7.execution_origin,
    });

    let all_cases_passed = pilot_conformance.all_passed && cases.iter().all(|c| c.passed);
    let retained_receipt_bytes_avg = total_receipt_bytes.checked_div(receipt_count).unwrap_or(0);

    AnnealQualificationReport {
        schema: ANNEAL_QUALIFICATION_REPORT_SCHEMA.to_string(),
        upstream_metadata: pinned_anneal_metadata(),
        synthetic_fixtures_only: true,
        live_lean_executed: false,
        host_target: current_host_target_triple().to_string(),
        pilot_conformance,
        cases,
        all_cases_passed,
        measured_corpus_ms: started.elapsed().as_millis() as u64,
        retained_receipt_bytes_avg,
    }
}

/// Comparative analysis entry weighing Anneal against `#1907` formal-model
/// obligations and executable Rust unit/property tests.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealComparativeRow {
    pub approach: String,
    pub setup_cost: String,
    pub proof_or_check_cost: String,
    pub verified_scope: String,
    pub tcb_and_assumptions: String,
    pub current_decapod_status: String,
}

/// Honest engineering assessment of the Google Anneal pilot (`#2381`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnealQualificationAssessment {
    pub provider_id: String,
    pub pinned_commit: String,
    pub pinned_version: String,
    pub recommendation: String,
    pub promote_beyond_experimental: bool,
    pub live_linux_x86_64_execution_completed: bool,
    pub comparison_matrix: Vec<AnnealComparativeRow>,
    pub promotion_criteria: Vec<String>,
    pub explicit_limitations: Vec<String>,
}

pub fn build_qualification_assessment() -> AnnealQualificationAssessment {
    AnnealQualificationAssessment {
        provider_id: ANNEAL_PROVIDER_ID.to_string(),
        pinned_commit: ANNEAL_PINNED_COMMIT.to_string(),
        pinned_version: ANNEAL_PINNED_VERSION.to_string(),
        recommendation: "advisory_experimental_only".to_string(),
        promote_beyond_experimental: false,
        live_linux_x86_64_execution_completed: false,
        comparison_matrix: vec![
            AnnealComparativeRow {
                approach: "Google Anneal 0.2.0-alpha (#2381)".to_string(),
                setup_cost: "High: requires x86_64-unknown-linux-gnu glibc host, Nix omnibus archive (Lean v4.35.0 + pinned rustc), and ExecSeal (linux_bwrap or linux_landlock_seccomp).".to_string(),
                proof_or_check_cost: "Medium-High: authored Lean 4 proof per MIR function; deterministic receipt replay once proof exists (~2-3 KiB Receipt Schema v3 JSON).".to_string(),
                verified_scope: "Narrow: pointer-free scalar Profile v1 Rust functions without returning calls (e.g., CapacityAccountingState::conservation_holds); excludes heap-allocating String errors in CapacityAccountingState::apply.".to_string(),
                tcb_and_assumptions: "Unfinished TCB audit (Stage 0 alpha), incomplete review-surface reporting, -Copt-level=0 -Cdebug-assertions=no capture profile, host rustc outside Lean sandbox.".to_string(),
                current_decapod_status: "Opt-in advisory/experimental pilot only; does not gate decapod validate.".to_string(),
            },
            AnnealComparativeRow {
                approach: "Formal-Model Obligation Adapter (#1907)".to_string(),
                setup_cost: "Low-Medium: opt-in pinned Lean/Kani/Verus binary check without Nix omnibus archive requirement.".to_string(),
                proof_or_check_cost: "Low: models state machine abstractly; requires separate executable conformance linking argument to claim Rust code correspondence.".to_string(),
                verified_scope: "Abstract mathematical state machines (e.g., finite-capacity conservation model) rather than compiled Rust MIR.".to_string(),
                tcb_and_assumptions: "Trusted runner attestation + explicit model-vs-implementation semantic gap unless independently linked.".to_string(),
                current_decapod_status: "Accepted opt-in adapter in src/decapod/core/formal_obligations.rs.".to_string(),
            },
            AnnealComparativeRow {
                approach: "Rust Unit & Property Tests (tests/unit/core/)".to_string(),
                setup_cost: "Zero additional toolchain: runs natively under cargo test on macOS and Linux.".to_string(),
                proof_or_check_cost: "Very Low: milliseconds execution over real compiled Rust types including heap/IO paths.".to_string(),
                verified_scope: "Full Rust language and runtime semantics, but bounded to sampled inputs rather than universal quantification over all 2^384 scalar tuples.".to_string(),
                tcb_and_assumptions: "Standard Rust compiler and test harness; cannot prove universal absence of edge-case bugs outside explored inputs.".to_string(),
                current_decapod_status: "Required baseline in ordinary repository validation.".to_string(),
            },
        ],
        promotion_criteria: vec![
            "Independent upstream audit of Google Anneal's Trusted Computing Base completed (Stage 1 #27 or later).".to_string(),
            "Complete review-surface reporting shipped upstream with no deferred specification/TCB surface gaps.".to_string(),
            "Reproducible isolated x86_64-unknown-linux-gnu Nix/Lean runner executing live cargo-anneal over CapacityAccountingState::conservation_holds under Tier 1 linux_bwrap or Tier 2 linux_landlock_seccomp ExecSeal containment with repeatable Receipt Schema v3 replay.".to_string(),
            "Independent human/governance sign-off establishing accepted Lean specification review (spec_review_established = true).".to_string(),
        ],
        explicit_limitations: vec![
            "Current qualification host is aarch64-apple-darwin without Docker/Nix/Lean/Anneal installed; live Linux x86_64 Lean 4 execution remains an explicit environment-dependent follow-up.".to_string(),
            "All 7 qualification corpus cases use explicitly tagged synthetic fixtures (execution_origin = synthetic_qualification_fixture); zero live Lean receipts were fabricated.".to_string(),
            "CheckedTheoremConditional never grants decapod validate readiness or unconditional production soundness.".to_string(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    #[test]
    fn pinned_metadata_matches_upstream_constraints() {
        let meta = pinned_anneal_metadata();
        assert_eq!(
            meta.pinned_commit,
            "f0489d845663878455604fc70e83fcebf484de7a"
        );
        assert_eq!(meta.pinned_version, "0.2.0-alpha");
        assert_eq!(meta.receipt_schema_version, 3);
        assert_eq!(meta.specification_manifest_version, 2);
        assert!(!meta.tcb_audit_completed);
        assert!(!meta.review_surface_complete);
        assert!(!meta.production_soundness_guaranteed);
    }

    #[test]
    fn inventory_links_real_1907_predicate_and_flags_allocating_apply() {
        let entries = inventory_pure_scalar_predicates();
        let pilot = entries
            .iter()
            .find(|e| e.selected_for_pilot)
            .expect("pilot subject selected");
        assert_eq!(
            pilot.symbol_path,
            "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
        );
        assert_eq!(
            pilot.eligibility,
            ScalarPredicateEligibility::SupportedProfileV1Candidate
        );

        let apply = entries
            .iter()
            .find(|e| e.symbol_path.ends_with("::apply"))
            .expect("apply entry documented");
        assert_eq!(
            apply.eligibility,
            ScalarPredicateEligibility::UnsupportedDueToAllocation
        );

        let conformance = verify_pilot_subject_rust_conformance();
        assert!(conformance.all_passed, "{conformance:?}");
    }

    #[test]
    fn synthetic_qualification_corpus_passes_all_seven_cases_honestly() {
        let report = run_synthetic_qualification_corpus();
        assert!(report.synthetic_fixtures_only);
        assert!(!report.live_lean_executed);
        assert_eq!(report.cases.len(), 7);
        assert!(report.all_cases_passed, "{report:#?}");
    }

    #[test]
    fn rejects_truncated_unsandboxed_and_contradictory_receipts_fail_closed() {
        let (valid_json, valid_ctx) = build_synthetic_valid_receipt_and_context();

        // Truncated JSON -> CheckerOrInfrastructureFailure
        let truncated = evaluate_anneal_receipt_evidence(b"{\"schema_version\": 3,", &valid_ctx);
        assert_eq!(
            truncated.disposition,
            AnnealAssuranceDisposition::CheckerOrInfrastructureFailure
        );
        assert!(
            truncated
                .rejection_codes
                .iter()
                .any(|c| c == "RECEIPT_MALFORMED_JSON")
        );

        // Properly tainted unsandboxed receipt -> ScopedOrIncomplete
        let mut unsandboxed = valid_json.clone();
        unsandboxed["status"] = serde_json::json!("tainted_selected_unit_verified");
        unsandboxed["taint_reasons"] = serde_json::json!(["unsandboxed_elaboration"]);
        unsandboxed["elaboration_sandbox"] = serde_json::json!("none");
        unsandboxed["deferred"] = serde_json::json!([
            "complete review-surface reporting",
            "hostile Lean elaborator effects"
        ]);
        let (unsandboxed_bytes, unsandboxed_ctx) = attest_synthetic(&unsandboxed, &valid_ctx, 0);
        let env = evaluate_anneal_receipt_evidence(&unsandboxed_bytes, &unsandboxed_ctx);
        assert_eq!(
            env.disposition,
            AnnealAssuranceDisposition::ScopedOrIncomplete
        );
        assert!(
            env.rejection_codes
                .iter()
                .any(|c| c == "UNSANDBOXED_ELABORATION_TAINT")
        );

        // Contradictory unsandboxed receipt missing taint -> CheckerOrInfrastructureFailure
        let mut bad_unsandboxed = valid_json.clone();
        bad_unsandboxed["elaboration_sandbox"] = serde_json::json!("none");
        let (bad_bytes, bad_ctx) = attest_synthetic(&bad_unsandboxed, &valid_ctx, 0);
        let bad_env = evaluate_anneal_receipt_evidence(&bad_bytes, &bad_ctx);
        assert_eq!(
            bad_env.disposition,
            AnnealAssuranceDisposition::CheckerOrInfrastructureFailure
        );
        assert!(
            bad_env
                .rejection_codes
                .iter()
                .any(|c| c == "RECEIPT_INVARIANT_VIOLATION")
        );
    }

    #[test]
    fn rejects_weakened_spec_declaration_non_foundational_axiom_and_toolchain_mismatch() {
        let (valid_json, valid_ctx) = build_synthetic_valid_receipt_and_context();

        // Weakened spec declaration
        let mut weak_decl = valid_json.clone();
        weak_decl["audit"]["specification"] = serde_json::json!("Spec.trivialTrue");
        weak_decl["audit"]["specificationClosure"] =
            serde_json::json!([{ "name": "Spec.trivialTrue", "module": "Spec" }]);
        let (weak_bytes, weak_ctx) = attest_synthetic(&weak_decl, &valid_ctx, 0);
        let weak_env = evaluate_anneal_receipt_evidence(&weak_bytes, &weak_ctx);
        assert_eq!(
            weak_env.disposition,
            AnnealAssuranceDisposition::WeakenedOrVacuousSpec
        );

        // Non-foundational axiom (sorryAx)
        let mut custom_ax = valid_json.clone();
        custom_ax["audit"]["axioms"] = serde_json::json!(["propext", "sorryAx"]);
        let (ax_bytes, ax_ctx) = attest_synthetic(&custom_ax, &valid_ctx, 0);
        let ax_env = evaluate_anneal_receipt_evidence(&ax_bytes, &ax_ctx);
        assert_eq!(
            ax_env.disposition,
            AnnealAssuranceDisposition::WeakenedOrVacuousSpec
        );

        // Toolchain mismatch
        let mut tc_drift = valid_json.clone();
        tc_drift["audit"]["toolchain"] = serde_json::json!("leanprover/lean4:v4.34.0");
        let (tc_bytes, tc_ctx) = attest_synthetic(&tc_drift, &valid_ctx, 0);
        let tc_env = evaluate_anneal_receipt_evidence(&tc_bytes, &tc_ctx);
        assert_eq!(
            tc_env.disposition,
            AnnealAssuranceDisposition::StaleOrInapplicable
        );
        assert!(
            tc_env
                .rejection_codes
                .iter()
                .any(|c| c == "LEAN_TOOLCHAIN_MISMATCH")
        );
    }

    #[test]
    fn capability_discovery_fails_closed_on_macos_missing_and_digest_mismatch() {
        let macos = discover_anneal_capability(None, "aarch64-apple-darwin");
        assert!(!macos.available);
        assert!(!macos.host_supported);
        assert_eq!(
            macos.disposition,
            AnnealAssuranceDisposition::UnprovedOrUnsupported
        );

        let missing = discover_anneal_capability(None, ANNEAL_SUPPORTED_TARGET);
        assert!(!missing.available);
        assert!(missing.host_supported);
        assert_eq!(
            missing.disposition,
            AnnealAssuranceDisposition::CheckerOrInfrastructureFailure
        );

        let tmp = tempdir().expect("tempdir");
        let fake_bin = tmp.path().join("cargo-anneal");
        fs::write(&fake_bin, b"#!/bin/sh\necho fake\n").expect("write fake bin");
        let bad_pin = AnnealExecutablePin {
            executable_path: fake_bin,
            expected_sha256: "0".repeat(64),
            expected_version: ANNEAL_PINNED_VERSION.to_string(),
            timeout_secs: 30,
        };
        let mismatched = discover_anneal_capability(Some(&bad_pin), ANNEAL_SUPPORTED_TARGET);
        assert!(!mismatched.available);
        assert!(!mismatched.binary_digest_verified);
        assert_eq!(mismatched.reason_code, "ANNEAL_BINARY_DIGEST_MISMATCH");
    }

    #[cfg(unix)]
    #[test]
    fn invoke_pinned_anneal_executes_pinned_control_and_rejects_unsupported_host() {
        let tmp = tempdir().expect("tempdir");
        let (valid_json, mut valid_ctx) = build_synthetic_valid_receipt_and_context();
        let receipt_file = tmp.path().join("fixture_receipt.json");
        let request_file = tmp.path().join("request.json");
        fs::write(
            &receipt_file,
            serde_json::to_vec(&valid_json).expect("serialize fixture"),
        )
        .expect("write fixture");
        fs::write(&request_file, b"{\"schema_version\":1}").expect("write request");

        let mock_bin = tmp.path().join("mock-cargo-anneal");
        let script = format!("#!/bin/sh\ncat \"{}\"\n", receipt_file.display());
        fs::write(&mock_bin, script.as_bytes()).expect("write mock bin");
        let mut perms = fs::metadata(&mock_bin).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_bin, perms).expect("chmod");

        let bin_sha = sha256_hex(&fs::read(&mock_bin).expect("read mock bin"));
        valid_ctx.expected_executable_sha256 = bin_sha.clone();
        valid_ctx.runner_attestation = None;

        let pin = AnnealExecutablePin {
            executable_path: mock_bin,
            expected_sha256: bin_sha,
            expected_version: ANNEAL_PINNED_VERSION.to_string(),
            timeout_secs: 30,
        };

        // macOS arm64 host fails closed before spawning binary
        let denied = invoke_pinned_anneal(
            &pin,
            &request_file,
            tmp.path(),
            &valid_ctx,
            "aarch64-apple-darwin",
        );
        assert_eq!(
            denied.disposition,
            AnnealAssuranceDisposition::UnprovedOrUnsupported
        );
        assert_eq!(
            denied.execution_origin,
            AnnealExecutionOrigin::NotExecutedHostUnsupported
        );

        // Simulated x86_64-unknown-linux-gnu host executes pinned control binary
        let ok = invoke_pinned_anneal(
            &pin,
            &request_file,
            tmp.path(),
            &valid_ctx,
            ANNEAL_SUPPORTED_TARGET,
        );
        assert_eq!(
            ok.disposition,
            AnnealAssuranceDisposition::CheckedTheoremConditional
        );
        assert!(!ok.tcb_audit_completed);
        assert!(!ok.grants_validation_readiness);
    }

    #[test]
    fn assessment_keeps_pilot_advisory_experimental_with_explicit_promotion_criteria() {
        let assessment = build_qualification_assessment();
        assert_eq!(assessment.recommendation, "advisory_experimental_only");
        assert!(!assessment.promote_beyond_experimental);
        assert!(!assessment.live_linux_x86_64_execution_completed);
        assert_eq!(assessment.comparison_matrix.len(), 3);
        assert!(assessment.promotion_criteria.len() >= 4);
    }
}
