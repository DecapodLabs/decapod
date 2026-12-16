//! Formal verification and machine-checked proof lane (`decapod.formal-proof.v1`, #2462).
//!
//! Elevates software assurance beyond sampling-based unit tests by treating machine-checked
//! formal proofs (Kani, TLA+, Verus, Lean, and property/symbolic provers such as
//! cargo-bolero/proptest) as first-class cryptographic proof artifacts anchored to
//! `(repo_id, commit_sha, hash_alg)` and guarded-file SHA-256 digests.
//!
//! Non-negotiable formal verification honesty invariants:
//! - Strict 5-way `FormalVerificationOutcome`: `Unproven`, `CounterexampleFound`,
//!   `ProofObligationDischarged`, `SolverTimeout`, and `SolverUnavailable`.
//! - `SolverTimeout` and `SolverUnavailable` NEVER count as `ProofObligationDischarged`;
//!   any artifact reporting `ProofObligationDischarged` when `timed_out == true`,
//!   `solver_available == false`, or `admitted_holes_detected == true` fails closed.
//! - Every formal proof binds directly to `Invariant` nodes in `decapod.causal-graph.v1`
//!   and the exact SHA-256 digests of every guarded source/state-machine/cryptographic file.
//!   Modifying or deleting any guarded file automatically invalidates the effective outcome
//!   to `FormalVerificationOutcome::Unproven` until re-verified.
//! - Counterexample traces ingest deterministically into `core::counterexample::BoundedCounterexampleInput`.
//! - Strictly orthogonal to `decapod validate` (`grants_validation_or_release_readiness: false`).

use crate::core::counterexample::BoundedCounterexampleInput;
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};

/// Canonical versioned schema identifier for formal verification proof artifacts (#2462).
pub const FORMAL_PROOF_SCHEMA: &str = "decapod.formal-proof.v1";
/// Canonical versioned schema identifier for formal proof evaluation verdicts.
pub const FORMAL_EVALUATION_SCHEMA: &str = "decapod.formal-proof-evaluation.v1";

/// Classification of verification lane classes (`verify.lane.*`, #2462).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum VerifyLaneClass {
    UnitAndIntegration,
    BoundedExploration,
    FormalProof,
}

impl VerifyLaneClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnitAndIntegration => "unit_and_integration",
            Self::BoundedExploration => "bounded_exploration",
            Self::FormalProof => "formal_proof",
        }
    }
}

/// Supported formal verification and symbolic proof backends (#2462).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FormalProverKind {
    Kani,
    TlaPlus,
    Verus,
    Lean,
    PropertySymbolic,
}

impl FormalProverKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kani => "kani",
            Self::TlaPlus => "tla_plus",
            Self::Verus => "verus",
            Self::Lean => "lean",
            Self::PropertySymbolic => "property_symbolic",
        }
    }
}

/// Strict 5-way formal verification outcome enum (#2462).
///
/// `SolverTimeout` and `SolverUnavailable` are strictly distinct from
/// `ProofObligationDischarged` and never collapse into a green discharged state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FormalVerificationOutcome {
    Unproven,
    CounterexampleFound,
    ProofObligationDischarged,
    SolverTimeout,
    SolverUnavailable,
}

impl FormalVerificationOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unproven => "unproven",
            Self::CounterexampleFound => "counterexample_found",
            Self::ProofObligationDischarged => "proof_obligation_discharged",
            Self::SolverTimeout => "solver_timeout",
            Self::SolverUnavailable => "solver_unavailable",
        }
    }

    /// Returns `true` ONLY for `ProofObligationDischarged`.
    /// Timeouts, missing solvers, counterexamples, and unproven states always return `false`.
    pub const fn is_discharged(self) -> bool {
        matches!(self, Self::ProofObligationDischarged)
    }

    /// Returns `true` for inconclusive states (`Unproven`, `SolverTimeout`, `SolverUnavailable`).
    pub const fn is_inconclusive(self) -> bool {
        matches!(
            self,
            Self::Unproven | Self::SolverTimeout | Self::SolverUnavailable
        )
    }
}

/// Git object hash algorithm anchoring commit identity (SHA-1 or SHA-256).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum GitHashAlgorithm {
    Sha1,
    Sha256,
}

impl GitHashAlgorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
        }
    }

    pub const fn expected_hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 => 64,
        }
    }
}

/// Cryptographic repository and commit anchor binding a formal proof artifact.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormalCommitAnchor {
    pub repo_id: String,
    pub commit_sha: String,
    pub hash_alg: GitHashAlgorithm,
    pub tree_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

/// Exact SHA-256 binding for a guarded source, state-machine, or cryptographic file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuardedFileDigest {
    pub path: String,
    /// `sha256:<64-lowercase-hex>`.
    pub sha256: String,
}

/// Direct binding between an `Invariant` node in `decapod.causal-graph.v1` and guarded files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalInvariantBinding {
    pub invariant_id: String,
    pub causal_graph_node_id: String,
    pub description: String,
    pub guarded_files: Vec<GuardedFileDigest>,
}

/// Bounded vs unbounded proof scope disclosure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FormalProofScope {
    Unbounded,
    Bounded {
        unwind_depth: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state_space_bound: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u64>,
    },
}

/// Pinned prover executable, version digest, and spec/model blob digest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProverToolMetadata {
    pub prover: FormalProverKind,
    pub tool_name: String,
    pub tool_version: String,
    pub tool_binary_sha256: String,
    pub spec_or_model_path: String,
    pub spec_or_model_sha256: String,
    pub timeout_secs: u64,
    pub elapsed_ms: u64,
}

/// Structured counterexample trace produced when a formal invariant is refuted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormalCounterexampleTrace {
    pub trace_id: String,
    pub violated_invariant_id: String,
    pub steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimal_input_json: Option<String>,
    pub trace_sha256: String,
}

impl FormalCounterexampleTrace {
    /// Construct a deterministically hashed counterexample trace.
    pub fn new(
        trace_id: impl Into<String>,
        violated_invariant_id: impl Into<String>,
        steps: Vec<String>,
        minimal_input_json: Option<String>,
    ) -> Self {
        let mut trace = Self {
            trace_id: trace_id.into(),
            violated_invariant_id: violated_invariant_id.into(),
            steps,
            minimal_input_json,
            trace_sha256: String::new(),
        };
        trace.trace_sha256 = compute_trace_sha256(&trace);
        trace
    }

    /// Deterministically ingest this formal counterexample trace into `core::counterexample`.
    pub fn to_bounded_counterexample_input(
        &self,
    ) -> Result<BoundedCounterexampleInput, DecapodError> {
        let payload = serde_json::to_string(self).map_err(|e| {
            DecapodError::ValidationError(format!("FORMAL_COUNTEREXAMPLE_SERIALIZE_ERROR: {e}"))
        })?;
        BoundedCounterexampleInput::new("formal_counterexample_json", payload).map_err(|e| {
            DecapodError::ValidationError(format!("FORMAL_COUNTEREXAMPLE_INGEST_FAILED: {e}"))
        })
    }
}

/// Canonical formal verification proof artifact (`decapod.formal-proof.v1`, #2462).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormalProofArtifact {
    pub schema: String,
    pub lane_class: VerifyLaneClass,
    pub proof_id: String,
    pub anchor: FormalCommitAnchor,
    pub prover: ProverToolMetadata,
    pub scope: FormalProofScope,
    pub invariants: Vec<CausalInvariantBinding>,
    #[serde(default)]
    pub declared_assumptions: Vec<String>,
    pub reported_outcome: FormalVerificationOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solver_exit_code: Option<i32>,
    pub timed_out: bool,
    pub solver_available: bool,
    #[serde(default)]
    pub admitted_holes_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<FormalCounterexampleTrace>,
    /// Always `false` — formal proof lane is orthogonal to `decapod validate` and never grants readiness alone.
    pub grants_validation_or_release_readiness: bool,
    pub artifact_sha256: String,
}

/// Expected repository anchor and live guarded-file digests for verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormalVerificationContext {
    pub expected_repo_id: String,
    pub expected_commit_sha: String,
    pub expected_hash_alg: GitHashAlgorithm,
    /// Map of canonical repo-relative guarded file path -> current `sha256:<64-hex>` digest.
    #[serde(default)]
    pub current_file_digests: BTreeMap<String, String>,
}

/// Deterministic formal-proof verification verdict.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormalProofVerdict {
    pub schema: String,
    pub proof_id: String,
    pub lane_class: VerifyLaneClass,
    pub prover: FormalProverKind,
    pub reported_outcome: FormalVerificationOutcome,
    /// Effective outcome after honesty checks and guarded-file digest invalidation.
    pub effective_outcome: FormalVerificationOutcome,
    pub valid: bool,
    pub discharged: bool,
    pub invalidated_by_file_drift: bool,
    pub invalidated_files: Vec<String>,
    pub grants_validation_or_release_readiness: bool,
    pub violations: Vec<String>,
    pub verdict_sha256: String,
}

/// Parse Kani output deterministically into a 5-way `FormalVerificationOutcome`.
pub fn parse_kani_output(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    solver_available: bool,
    invariant_id: &str,
) -> (FormalVerificationOutcome, Option<FormalCounterexampleTrace>) {
    if !solver_available {
        return (FormalVerificationOutcome::SolverUnavailable, None);
    }
    if timed_out {
        return (FormalVerificationOutcome::SolverTimeout, None);
    }
    let combined = format!("{stdout}\n{stderr}");
    if combined.contains("VERIFICATION:- FAILED") || combined.contains("Status: FAILURE") {
        let steps: Vec<String> = combined
            .lines()
            .filter(|l| {
                l.contains("Failed Checks:")
                    || l.contains("Status: FAILURE")
                    || l.contains("Trace:")
            })
            .take(32)
            .map(str::to_string)
            .collect();
        let trace = FormalCounterexampleTrace::new(
            format!("kani-cx-{invariant_id}"),
            invariant_id,
            if steps.is_empty() {
                vec!["Kani reported VERIFICATION:- FAILED".to_string()]
            } else {
                steps
            },
            None,
        );
        return (FormalVerificationOutcome::CounterexampleFound, Some(trace));
    }
    if exit_code == Some(0) && combined.contains("VERIFICATION:- SUCCESSFUL") {
        return (FormalVerificationOutcome::ProofObligationDischarged, None);
    }
    (FormalVerificationOutcome::Unproven, None)
}

/// Parse TLA+/TLC model-checker output into a 5-way `FormalVerificationOutcome`.
pub fn parse_tla_tlc_output(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    solver_available: bool,
    invariant_id: &str,
) -> (FormalVerificationOutcome, Option<FormalCounterexampleTrace>) {
    if !solver_available {
        return (FormalVerificationOutcome::SolverUnavailable, None);
    }
    if timed_out {
        return (FormalVerificationOutcome::SolverTimeout, None);
    }
    let combined = format!("{stdout}\n{stderr}");
    if combined.contains("Invariant") && combined.contains("is violated")
        || combined.contains("Deadlock reached")
        || combined.contains("Temporal properties were violated")
    {
        let steps: Vec<String> = combined
            .lines()
            .filter(|l| {
                l.contains("State ") || l.contains("is violated") || l.contains("Deadlock reached")
            })
            .take(64)
            .map(str::to_string)
            .collect();
        let trace = FormalCounterexampleTrace::new(
            format!("tlc-cx-{invariant_id}"),
            invariant_id,
            if steps.is_empty() {
                vec!["TLC reported invariant or temporal property violation".to_string()]
            } else {
                steps
            },
            None,
        );
        return (FormalVerificationOutcome::CounterexampleFound, Some(trace));
    }
    if exit_code == Some(0)
        && combined.contains("Model checking completed. No error has been found.")
    {
        return (FormalVerificationOutcome::ProofObligationDischarged, None);
    }
    (FormalVerificationOutcome::Unproven, None)
}

/// Parse Verus verifier output into a 5-way `FormalVerificationOutcome`.
pub fn parse_verus_output(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    solver_available: bool,
    invariant_id: &str,
) -> (FormalVerificationOutcome, Option<FormalCounterexampleTrace>) {
    if !solver_available {
        return (FormalVerificationOutcome::SolverUnavailable, None);
    }
    if timed_out || stdout.contains("rlimit exceeded") || stderr.contains("rlimit exceeded") {
        return (FormalVerificationOutcome::SolverTimeout, None);
    }
    let combined = format!("{stdout}\n{stderr}");
    if combined.contains("verification results::")
        && combined.contains("errors")
        && exit_code != Some(0)
    {
        let steps: Vec<String> = combined
            .lines()
            .filter(|l| {
                l.contains("error:")
                    || l.contains("assertion failed")
                    || l.contains("postcondition not satisfied")
            })
            .take(32)
            .map(str::to_string)
            .collect();
        let trace = FormalCounterexampleTrace::new(
            format!("verus-cx-{invariant_id}"),
            invariant_id,
            if steps.is_empty() {
                vec!["Verus reported verification error".to_string()]
            } else {
                steps
            },
            None,
        );
        return (FormalVerificationOutcome::CounterexampleFound, Some(trace));
    }
    if exit_code == Some(0)
        && combined.contains("verification results::")
        && combined.contains("0 errors")
    {
        return (FormalVerificationOutcome::ProofObligationDischarged, None);
    }
    (FormalVerificationOutcome::Unproven, None)
}

/// Parse Lean 4 output and proof source (detecting `sorry` / `admit` holes).
pub fn parse_lean_output(
    stdout: &str,
    stderr: &str,
    proof_source: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    solver_available: bool,
) -> (FormalVerificationOutcome, bool) {
    let has_holes = proof_source.split_whitespace().any(|tok| {
        let cleaned = tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        matches!(cleaned, "sorry" | "admit")
    }) || stdout.contains("declaration uses 'sorry'")
        || stderr.contains("declaration uses 'sorry'");

    if !solver_available {
        return (FormalVerificationOutcome::SolverUnavailable, has_holes);
    }
    if timed_out {
        return (FormalVerificationOutcome::SolverTimeout, has_holes);
    }
    if has_holes {
        return (FormalVerificationOutcome::Unproven, true);
    }
    if exit_code == Some(0) && !stderr.contains("error:") {
        return (FormalVerificationOutcome::ProofObligationDischarged, false);
    }
    (FormalVerificationOutcome::Unproven, false)
}

/// Parse cargo-bolero / proptest property/symbolic test output into a 5-way outcome.
pub fn parse_property_symbolic_output(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    solver_available: bool,
    invariant_id: &str,
) -> (FormalVerificationOutcome, Option<FormalCounterexampleTrace>) {
    if !solver_available {
        return (FormalVerificationOutcome::SolverUnavailable, None);
    }
    if timed_out {
        return (FormalVerificationOutcome::SolverTimeout, None);
    }
    let combined = format!("{stdout}\n{stderr}");
    if combined.contains("minimal failing input:") || combined.contains("Test failed:") {
        let minimal = combined
            .lines()
            .find(|l| l.contains("minimal failing input:"))
            .map(|l| l.trim().to_string());
        let steps: Vec<String> = combined
            .lines()
            .filter(|l| {
                l.contains("minimal failing input:")
                    || l.contains("Test failed:")
                    || l.contains("panicked at")
            })
            .take(32)
            .map(str::to_string)
            .collect();
        let trace = FormalCounterexampleTrace::new(
            format!("propsym-cx-{invariant_id}"),
            invariant_id,
            steps,
            minimal,
        );
        return (FormalVerificationOutcome::CounterexampleFound, Some(trace));
    }
    if exit_code == Some(0) && (combined.contains("test result: ok") || combined.contains("PASSED"))
    {
        return (FormalVerificationOutcome::ProofObligationDischarged, None);
    }
    (FormalVerificationOutcome::Unproven, None)
}

/// Compute SHA-256 digests (`sha256:<64-hex>`) for all guarded files referenced in a proof artifact
/// by reading files strictly read-only from `repo_root`.
pub fn collect_guarded_file_digests_read_only(
    repo_root: &Path,
    artifact: &FormalProofArtifact,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for inv in &artifact.invariants {
        for guarded in &inv.guarded_files {
            if validate_guarded_path(&guarded.path).is_err() {
                continue;
            }
            let full = repo_root.join(&guarded.path);
            if let Ok(bytes) = fs::read(&full) {
                map.insert(guarded.path.clone(), sha256_prefixed(&bytes));
            }
        }
    }
    map
}

/// Compute canonical SHA-256 digest over a `FormalProofArtifact` (with `artifact_sha256` cleared).
pub fn compute_formal_artifact_sha256(
    artifact: &FormalProofArtifact,
) -> Result<String, DecapodError> {
    let mut normalized = artifact.clone();
    normalized.artifact_sha256.clear();
    let bytes = serde_json::to_vec(&normalized).map_err(|e| {
        DecapodError::ValidationError(format!("FORMAL_ARTIFACT_SERIALIZE_ERROR: {e}"))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.formal-proof.v1:");
    hasher.update(&bytes);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

/// Seal a `FormalProofArtifact` by computing and assigning its canonical `artifact_sha256`.
pub fn seal_formal_proof_artifact(artifact: &mut FormalProofArtifact) -> Result<(), DecapodError> {
    artifact.artifact_sha256 = compute_formal_artifact_sha256(artifact)?;
    Ok(())
}

/// Verify a `FormalProofArtifact` against expected repository anchor and live guarded-file digests.
///
/// Enforces:
/// 1. 5-way outcome honesty (`SolverTimeout` / `SolverUnavailable` NEVER count as discharged).
/// 2. Admitted holes (`sorry`, `admit`) NEVER count as discharged.
/// 3. Automatic invalidation to `FormalVerificationOutcome::Unproven` whenever the commit anchor
///    or any guarded file's SHA-256 digest diverges from the proof's cryptographic bindings.
/// 4. Non-bypass invariant (`grants_validation_or_release_readiness == false`).
pub fn verify_formal_proof(
    artifact: &FormalProofArtifact,
    ctx: &FormalVerificationContext,
) -> Result<FormalProofVerdict, DecapodError> {
    let mut violations = Vec::new();
    let mut invalidated_files = Vec::new();
    let mut effective_outcome = artifact.reported_outcome;

    // 1. Schema, lane class, and readiness orthogonality.
    if artifact.schema != FORMAL_PROOF_SCHEMA {
        violations.push(format!(
            "FORMAL_SCHEMA_INVALID: expected '{}', got '{}'",
            FORMAL_PROOF_SCHEMA, artifact.schema
        ));
    }
    if artifact.lane_class != VerifyLaneClass::FormalProof {
        violations.push(format!(
            "FORMAL_LANE_CLASS_INVALID: expected 'formal_proof', got '{}'",
            artifact.lane_class.as_str()
        ));
    }
    if artifact.grants_validation_or_release_readiness {
        violations.push(
            "FORMAL_READINESS_AUTHORITY_VIOLATION: formal proof lane must set grants_validation_or_release_readiness=false".to_string(),
        );
    }

    // 2. Artifact digest integrity.
    let expected_digest = compute_formal_artifact_sha256(artifact)?;
    if artifact.artifact_sha256 != expected_digest {
        violations.push(format!(
            "FORMAL_ARTIFACT_DIGEST_MISMATCH: expected '{expected_digest}', got '{}'",
            artifact.artifact_sha256
        ));
    }

    // 3. Prover & model digest format checks.
    if !is_valid_sha256_prefixed(&artifact.prover.tool_binary_sha256)
        || !is_valid_sha256_prefixed(&artifact.prover.spec_or_model_sha256)
        || artifact.prover.tool_version.trim().is_empty()
    {
        violations.push(
            "FORMAL_PROVER_PIN_INVALID: prover tool_version, tool_binary_sha256, and spec_or_model_sha256 are required".to_string(),
        );
    }

    // 4. Commit anchor validity & match against expected context.
    let expected_len = artifact.anchor.hash_alg.expected_hex_len();
    if artifact.anchor.commit_sha.len() != expected_len
        || !artifact
            .anchor
            .commit_sha
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        violations.push(format!(
            "FORMAL_ANCHOR_INVALID_SHA: commit_sha length/format invalid for {:?}",
            artifact.anchor.hash_alg
        ));
    }

    let anchor_mismatch = artifact.anchor.repo_id != ctx.expected_repo_id
        || artifact.anchor.commit_sha != ctx.expected_commit_sha
        || artifact.anchor.hash_alg != ctx.expected_hash_alg;
    if anchor_mismatch {
        violations.push(format!(
            "FORMAL_ANCHOR_MISMATCH: artifact ({}, {}, {:?}) != expected ({}, {}, {:?})",
            artifact.anchor.repo_id,
            artifact.anchor.commit_sha,
            artifact.anchor.hash_alg,
            ctx.expected_repo_id,
            ctx.expected_commit_sha,
            ctx.expected_hash_alg
        ));
        effective_outcome = FormalVerificationOutcome::Unproven;
    }

    // 5. Strict 5-way solver honesty checks (NEVER conflate timeout/unavailable/holes with discharged).
    if !artifact.solver_available {
        if artifact.reported_outcome == FormalVerificationOutcome::ProofObligationDischarged {
            violations.push(
                "FORMAL_UNAVAILABLE_CONFLATED_WITH_DISCHARGED: solver_available=false cannot report proof_obligation_discharged".to_string(),
            );
        }
        effective_outcome = FormalVerificationOutcome::SolverUnavailable;
    } else if artifact.timed_out {
        if artifact.reported_outcome == FormalVerificationOutcome::ProofObligationDischarged {
            violations.push(
                "FORMAL_TIMEOUT_CONFLATED_WITH_DISCHARGED: timed_out=true cannot report proof_obligation_discharged".to_string(),
            );
        }
        effective_outcome = FormalVerificationOutcome::SolverTimeout;
    } else if artifact.admitted_holes_detected {
        if artifact.reported_outcome == FormalVerificationOutcome::ProofObligationDischarged {
            violations.push(
                "FORMAL_ADMITTED_HOLE_REJECTED: proof with sorry/admit holes cannot report proof_obligation_discharged".to_string(),
            );
        }
        effective_outcome = FormalVerificationOutcome::Unproven;
    }

    // 6. Counterexample integrity when refuted.
    if artifact.reported_outcome == FormalVerificationOutcome::CounterexampleFound {
        match &artifact.counterexample {
            None => {
                violations.push(
                    "FORMAL_COUNTEREXAMPLE_MISSING_TRACE: counterexample_found requires counterexample trace".to_string(),
                );
            }
            Some(cx) => {
                if cx.steps.is_empty() || cx.trace_sha256 != compute_trace_sha256(cx) {
                    violations.push(
                        "FORMAL_COUNTEREXAMPLE_TRACE_INVALID: counterexample trace steps or digest invalid".to_string(),
                    );
                }
            }
        }
    }

    // 7. Guarded-file SHA-256 verification and automatic invalidation on drift.
    if artifact.invariants.is_empty() {
        violations.push(
            "FORMAL_INVARIANTS_EMPTY: formal proof must bind at least one causal-graph invariant"
                .to_string(),
        );
        effective_outcome = FormalVerificationOutcome::Unproven;
    }

    for inv in &artifact.invariants {
        if inv.invariant_id.trim().is_empty()
            || inv.causal_graph_node_id.trim().is_empty()
            || inv.guarded_files.is_empty()
        {
            violations.push(format!(
                "FORMAL_INVARIANT_BINDING_INCOMPLETE: invariant '{}' must bind causal_graph_node_id and guarded_files",
                inv.invariant_id
            ));
            effective_outcome = FormalVerificationOutcome::Unproven;
            continue;
        }
        for guarded in &inv.guarded_files {
            if let Err(err) = validate_guarded_path(&guarded.path) {
                violations.push(err.to_string());
                effective_outcome = FormalVerificationOutcome::Unproven;
                continue;
            }
            if !is_valid_sha256_prefixed(&guarded.sha256) {
                violations.push(format!(
                    "FORMAL_GUARDED_DIGEST_INVALID: '{}' has malformed sha256 digest",
                    guarded.path
                ));
                effective_outcome = FormalVerificationOutcome::Unproven;
                continue;
            }
            match ctx.current_file_digests.get(&guarded.path) {
                Some(live) if live == &guarded.sha256 => {}
                Some(live) => {
                    invalidated_files.push(guarded.path.clone());
                    violations.push(format!(
                        "FORMAL_GUARDED_FILE_DIGEST_DIVERGED: '{}' changed (proved {}, current {}); proof automatically invalidated to unproven",
                        guarded.path, guarded.sha256, live
                    ));
                }
                None => {
                    invalidated_files.push(guarded.path.clone());
                    violations.push(format!(
                        "FORMAL_GUARDED_FILE_MISSING: '{}' absent from current file digest map; proof automatically invalidated to unproven",
                        guarded.path
                    ));
                }
            }
        }
    }

    let invalidated_by_file_drift = !invalidated_files.is_empty();
    if invalidated_by_file_drift {
        effective_outcome = FormalVerificationOutcome::Unproven;
    }

    // Any remaining structural/honesty violation prevents discharged status.
    if !violations.is_empty()
        && effective_outcome == FormalVerificationOutcome::ProofObligationDischarged
    {
        effective_outcome = FormalVerificationOutcome::Unproven;
    }

    let discharged = violations.is_empty() && effective_outcome.is_discharged();

    let mut verdict = FormalProofVerdict {
        schema: FORMAL_EVALUATION_SCHEMA.to_string(),
        proof_id: artifact.proof_id.clone(),
        lane_class: artifact.lane_class,
        prover: artifact.prover.prover,
        reported_outcome: artifact.reported_outcome,
        effective_outcome,
        valid: violations.is_empty(),
        discharged,
        invalidated_by_file_drift,
        invalidated_files,
        grants_validation_or_release_readiness: false,
        violations,
        verdict_sha256: String::new(),
    };
    verdict.verdict_sha256 = compute_formal_verdict_sha256(&verdict)?;
    Ok(verdict)
}

fn compute_formal_verdict_sha256(verdict: &FormalProofVerdict) -> Result<String, DecapodError> {
    let mut normalized = verdict.clone();
    normalized.verdict_sha256.clear();
    let bytes = serde_json::to_vec(&normalized).map_err(|e| {
        DecapodError::ValidationError(format!("FORMAL_VERDICT_SERIALIZE_ERROR: {e}"))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.formal-proof-evaluation.v1:");
    hasher.update(&bytes);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn compute_trace_sha256(trace: &FormalCounterexampleTrace) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.formal-counterexample.v1:");
    hasher.update(trace.trace_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(trace.violated_invariant_id.as_bytes());
    for s in &trace.steps {
        hasher.update(b"\0");
        hasher.update(s.as_bytes());
    }
    if let Some(ref min) = trace.minimal_input_json {
        hasher.update(b"\0");
        hasher.update(min.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn validate_guarded_path(raw: &str) -> Result<(), DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
    {
        return Err(DecapodError::ValidationError(format!(
            "FORMAL_INVALID_GUARDED_PATH: '{raw}' must be a canonical repo-relative path"
        )));
    }
    for comp in Path::new(trimmed).components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(DecapodError::ValidationError(format!(
                "FORMAL_INVALID_GUARDED_PATH: traversal or root component in '{raw}'"
            )));
        }
    }
    Ok(())
}

fn is_valid_sha256_prefixed(raw: &str) -> bool {
    raw.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_artifact(
        prover: FormalProverKind,
        outcome: FormalVerificationOutcome,
    ) -> (FormalProofArtifact, FormalVerificationContext) {
        let file_digest = sha256_prefixed(b"fn guarded_state_machine() {}");
        let mut artifact = FormalProofArtifact {
            schema: FORMAL_PROOF_SCHEMA.to_string(),
            lane_class: VerifyLaneClass::FormalProof,
            proof_id: format!("fp-{}", prover.as_str()),
            anchor: FormalCommitAnchor {
                repo_id: "repo:decapodlabs/decapod".to_string(),
                commit_sha: "a".repeat(40),
                hash_alg: GitHashAlgorithm::Sha1,
                tree_sha: "b".repeat(40),
                branch: Some("master".to_string()),
                tag: None,
            },
            prover: ProverToolMetadata {
                prover,
                tool_name: prover.as_str().to_string(),
                tool_version: "0.56.0".to_string(),
                tool_binary_sha256: format!("sha256:{}", "c".repeat(64)),
                spec_or_model_path: "formal/state_machine.tla".to_string(),
                spec_or_model_sha256: format!("sha256:{}", "d".repeat(64)),
                timeout_secs: 120,
                elapsed_ms: 4_200,
            },
            scope: FormalProofScope::Bounded {
                unwind_depth: 16,
                state_space_bound: Some(100_000),
                seed: Some(42),
            },
            invariants: vec![CausalInvariantBinding {
                invariant_id: "inv:conservation-of-custody".to_string(),
                causal_graph_node_id: "cg:invariant:custody:01".to_string(),
                description: "Exclusive task custody cannot be held by two actors simultaneously"
                    .to_string(),
                guarded_files: vec![GuardedFileDigest {
                    path: "src/decapod/core/work_claim.rs".to_string(),
                    sha256: file_digest.clone(),
                }],
            }],
            declared_assumptions: vec!["Single-writer SQLite WAL serialization".to_string()],
            reported_outcome: outcome,
            solver_exit_code: Some(0),
            timed_out: matches!(outcome, FormalVerificationOutcome::SolverTimeout),
            solver_available: !matches!(outcome, FormalVerificationOutcome::SolverUnavailable),
            admitted_holes_detected: false,
            counterexample: None,
            grants_validation_or_release_readiness: false,
            artifact_sha256: String::new(),
        };
        seal_formal_proof_artifact(&mut artifact).unwrap();

        let mut digests = BTreeMap::new();
        digests.insert("src/decapod/core/work_claim.rs".to_string(), file_digest);
        let ctx = FormalVerificationContext {
            expected_repo_id: "repo:decapodlabs/decapod".to_string(),
            expected_commit_sha: "a".repeat(40),
            expected_hash_alg: GitHashAlgorithm::Sha1,
            current_file_digests: digests,
        };
        (artifact, ctx)
    }

    #[test]
    fn discharges_valid_proofs_across_all_five_provers() {
        for prover in [
            FormalProverKind::Kani,
            FormalProverKind::TlaPlus,
            FormalProverKind::Verus,
            FormalProverKind::Lean,
            FormalProverKind::PropertySymbolic,
        ] {
            let (artifact, ctx) =
                sample_artifact(prover, FormalVerificationOutcome::ProofObligationDischarged);
            let verdict = verify_formal_proof(&artifact, &ctx).unwrap();
            assert!(verdict.valid);
            assert!(verdict.discharged);
            assert_eq!(
                verdict.effective_outcome,
                FormalVerificationOutcome::ProofObligationDischarged
            );
            assert!(!verdict.grants_validation_or_release_readiness);
        }
    }

    #[test]
    fn timeout_and_unavailable_never_count_as_discharged() {
        assert!(!FormalVerificationOutcome::SolverTimeout.is_discharged());
        assert!(!FormalVerificationOutcome::SolverUnavailable.is_discharged());
        assert!(!FormalVerificationOutcome::Unproven.is_discharged());
        assert!(!FormalVerificationOutcome::CounterexampleFound.is_discharged());

        // Forged artifact claiming discharged despite timed_out=true fails closed.
        let (mut forged_timeout, ctx) = sample_artifact(
            FormalProverKind::Kani,
            FormalVerificationOutcome::ProofObligationDischarged,
        );
        forged_timeout.timed_out = true;
        seal_formal_proof_artifact(&mut forged_timeout).unwrap();
        let v1 = verify_formal_proof(&forged_timeout, &ctx).unwrap();
        assert!(!v1.valid);
        assert!(!v1.discharged);
        assert_eq!(
            v1.effective_outcome,
            FormalVerificationOutcome::SolverTimeout
        );

        // Forged artifact claiming discharged despite solver_available=false fails closed.
        let (mut forged_unavail, ctx2) = sample_artifact(
            FormalProverKind::Verus,
            FormalVerificationOutcome::ProofObligationDischarged,
        );
        forged_unavail.solver_available = false;
        seal_formal_proof_artifact(&mut forged_unavail).unwrap();
        let v2 = verify_formal_proof(&forged_unavail, &ctx2).unwrap();
        assert!(!v2.valid);
        assert!(!v2.discharged);
        assert_eq!(
            v2.effective_outcome,
            FormalVerificationOutcome::SolverUnavailable
        );
    }

    #[test]
    fn guarded_file_mutation_automatically_invalidates_proof_to_unproven() {
        let (artifact, mut ctx) = sample_artifact(
            FormalProverKind::TlaPlus,
            FormalVerificationOutcome::ProofObligationDischarged,
        );
        ctx.current_file_digests.insert(
            "src/decapod/core/work_claim.rs".to_string(),
            sha256_prefixed(b"fn guarded_state_machine() { /* mutated */ }"),
        );
        let verdict = verify_formal_proof(&artifact, &ctx).unwrap();
        assert!(!verdict.valid);
        assert!(!verdict.discharged);
        assert!(verdict.invalidated_by_file_drift);
        assert_eq!(
            verdict.effective_outcome,
            FormalVerificationOutcome::Unproven
        );
        assert_eq!(
            verdict.invalidated_files,
            vec!["src/decapod/core/work_claim.rs".to_string()]
        );
    }
}
