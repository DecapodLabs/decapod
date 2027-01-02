//! The single Git-owned governance document. Runtime coordination remains in data/.
//! Reads never migrate. Writers serialize complete read/modify/write transactions.
use crate::core::error::DecapodError;
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const GOVERNANCE_PATH: &str = ".decapod/governance.json";
pub const SCHEMA_VERSION: &str = "1.0.0";
const MAX_GOVERNANCE_BYTES: usize = 16 * 1024 * 1024;
const SECTIONS: &[&str] = &["plan", "trajectory", "validation", "jev"];
const LEGACY: &[(&str, &str)] = &[
    ("plan", ".decapod/governance/plan.json"),
    ("claims", ".decapod/governance/claims.json"),
    ("trajectory", ".decapod/governance/trajectory.json"),
    ("validation", ".decapod/governance/validation.json"),
    ("jev", ".decapod/governance/jev.json"),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_commit: Option<String>,
    /// A release is recorded only when an actual tag is known, never inferred from merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub policy: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unresolved: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeIdentity {
    pub id: String,
    pub base_commit: String,
    pub target_base: String,
}

/// Versioned discovery-driven revision of a claim's acceptance criteria (#2036).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimCriterionRevision {
    pub version: u32,
    pub authority: String,
    pub impact: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalidated_proof_refs: Vec<String>,
    pub recorded_at: String,
}

/// Lifecycle state of a claim challenge in the convergence loop (#2036).
#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimChallengeStatus {
    Open,
    ResolvedByIndependentEvidence,
    SupersededByCorrectionAndRetest,
    ConfirmedFailure,
    UnresolvedMissingFact,
}

impl ClaimChallengeStatus {
    pub fn blocks_support(self) -> bool {
        matches!(
            self,
            Self::Open | Self::ConfirmedFailure | Self::UnresolvedMissingFact
        )
    }
}

/// Recorded challenge or counterexample against an active claim (#2036).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimChallenge {
    pub challenge_id: String,
    pub challenger: String,
    #[serde(default)]
    pub independent_of_author: bool,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample_ref: Option<String>,
    pub challenged_candidate_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenged_criterion_version: Option<u32>,
    pub status: ClaimChallengeStatus,
    /// Proof refs that existed before this challenge and are invalidated until reconciled/retested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalidated_proof_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_evidence_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by_correction_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_fact: Option<String>,
}

/// Recorded correction + fresh retest superseding a challenged claim (#2036).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimCorrection {
    pub correction_id: String,
    pub addresses_challenge_id: String,
    pub previous_candidate_revision: String,
    pub corrected_candidate_revision: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retest_proof_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveClaim {
    pub statement: String,
    pub falsifier: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof_refs: Vec<String>,
    /// Human-sourced accepted outcome kept distinct from agent interpretation (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_user_outcome: Option<String>,
    /// Derived professional duties bound to this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_duties: Vec<String>,
    /// Agent candidate interpretation distinct from accepted user outcome (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_interpretation: Option<String>,
    /// Predeclared acceptance criteria governing this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acceptance_criteria: Vec<String>,
    /// Authority class of the active acceptance criteria (e.g. `human_accepted`, `agent_candidate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion_authority: Option<String>,
    /// Version number of `acceptance_criteria` (incremented on every discovery-driven revision).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion_version: Option<u32>,
    /// Admissible falsifiers capable of refuting this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admissible_falsifiers: Vec<String>,
    /// Producer of the evidence backing this claim (e.g. `independent_ci_or_harness`, `author_written_check`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_producer: Option<String>,
    /// Exact candidate revision currently covered by this claim and its proof_refs (#2036).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_revision: Option<String>,
    /// Versioned history of discovery-driven criterion revisions (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria_revisions: Vec<ClaimCriterionRevision>,
    /// Recorded challenges / counterexamples against this claim (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub challenges: Vec<ClaimChallenge>,
    /// Recorded corrections + fresh retests superseding challenged revisions (#2036).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<ClaimCorrection>,
}

impl ActiveClaim {
    pub fn has_open_challenges(&self) -> bool {
        self.challenges.iter().any(|c| c.status.blocks_support())
    }

    pub fn open_challenge_ids(&self) -> Vec<String> {
        self.challenges
            .iter()
            .filter(|c| c.status.blocks_support())
            .map(|c| c.challenge_id.clone())
            .collect()
    }

    pub fn all_invalidated_proof_refs(&self) -> BTreeSet<String> {
        let mut refs = BTreeSet::new();
        for rev in &self.criteria_revisions {
            for r in &rev.invalidated_proof_refs {
                refs.insert(r.clone());
            }
        }
        for ch in &self.challenges {
            for r in &ch.invalidated_proof_refs {
                refs.insert(r.clone());
            }
        }
        refs
    }
}

/// Structured input for recording a claim with full accountability metadata (#2036).
#[derive(Clone, Debug, Default)]
pub struct AccountableClaimInput {
    pub id: String,
    pub statement: String,
    pub falsifier: String,
    pub status: String,
    pub proof_refs: Vec<String>,
    pub accepted_user_outcome: Option<String>,
    pub derived_duties: Vec<String>,
    pub candidate_interpretation: Option<String>,
    pub acceptance_criteria: Vec<String>,
    pub criterion_authority: Option<String>,
    pub admissible_falsifiers: Vec<String>,
    pub evidence_producer: Option<String>,
    pub candidate_revision: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub id: String,
    pub summary: String,
    /// SHA-256 of material inputs, not of the containing Git commit or receipt.
    pub input_digest: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof_refs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObligationResolution {
    pub obligation_digest: String,
    pub resolution: String,
    pub proof_refs: Vec<String>,
}

/// Audited record of an explicitly authorized multi-workstream consolidation (#2830).
///
/// Created only via `decapod govern artifacts reconcile-merge --consolidate-workstreams`
/// after verifying that both parent commits carry unbroken checkpoint histories and
/// matching `target_base` authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkstreamConsolidation {
    pub primary_change_id: String,
    pub absorbed_change_id: String,
    pub primary_head_commit: String,
    pub absorbed_head_commit: String,
    pub absorbed_base_commit: String,
    pub target_base: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absorbed_checkpoint_ids: Vec<String>,
    pub recorded_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceDocument {
    pub schema_version: String,
    #[serde(default)]
    pub baseline: Baseline,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ChangeIdentity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub claims: BTreeMap<String, ActiveClaim>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resolutions: BTreeMap<String, ObligationResolution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoints: Vec<Checkpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consolidations: Vec<WorkstreamConsolidation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub intents: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub epochs: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub recursive_passes: BTreeMap<String, Value>,
    /// Lossless temporary import. An explicit begin-pr archives it only after Git proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_claims: Option<Value>,
    /// Digests identify inert legacy files after an interrupted migration.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub legacy_digests: BTreeMap<String, String>,
}

impl Default for GovernanceDocument {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION.into(),
            baseline: Baseline::default(),
            change: None,
            claims: BTreeMap::new(),
            resolutions: BTreeMap::new(),
            checkpoints: Vec::new(),
            consolidations: Vec::new(),
            intents: BTreeMap::new(),
            epochs: BTreeMap::new(),
            sections: BTreeMap::new(),
            recursive_passes: BTreeMap::new(),
            legacy_claims: None,
            legacy_digests: BTreeMap::new(),
        }
    }
}

fn invalid(message: impl Into<String>) -> DecapodError {
    DecapodError::ValidationError(message.into())
}

pub fn digest(value: &Value) -> Result<String, DecapodError> {
    let bytes = serde_json::to_vec(value).map_err(|e| invalid(e.to_string()))?;
    Ok(bytes_digest(&bytes))
}

fn bytes_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub(crate) fn parse(bytes: &[u8]) -> Result<GovernanceDocument, DecapodError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|e| invalid(format!("Invalid governance document: {e}")))?;
    if value.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return Err(invalid(
            "GOVERNANCE_SCHEMA_UNSUPPORTED: use a compatible Decapod version; the document was not changed",
        ));
    }
    let document: GovernanceDocument = serde_json::from_value(value)
        .map_err(|e| invalid(format!("Invalid governance document: {e}")))?;
    validate_document(&document)?;
    Ok(document)
}

/// Parse historical `.decapod/governance.json` bytes read from an immutable Git object.
/// Strictly read-only: never consults or mutates the live checkout.
pub fn parse_historical_bytes(bytes: &[u8]) -> Result<GovernanceDocument, DecapodError> {
    parse(bytes)
}

/// Expand a section (including normalized `intent_id` / `epoch_ref` references) from a
/// parsed historical `GovernanceDocument` without consulting the live checkout.
pub fn expand_historical_section(
    document: &GovernanceDocument,
    section: &str,
) -> Result<Option<Value>, DecapodError> {
    get_section(document, section)
}

/// Keep governance parsing bounded before any execution checkpoint is captured.
/// Unix reads use the shared pinned-root opener, including ancestor protection.
fn read_governance_bytes(root: &Path, path: &Path) -> Result<Vec<u8>, DecapodError> {
    use std::io::Read;
    #[cfg(unix)]
    let mut file =
        crate::core::validation_epoch::input::BoundedEpochInput::new(root)?.open_regular(path)?;
    #[cfg(not(unix))]
    let mut file = {
        let _ = root;
        if !fs::symlink_metadata(path)?.file_type().is_file() {
            return Err(invalid(
                "GOVERNANCE_INPUT_UNSUPPORTED: expected a regular file",
            ));
        }
        fs::File::open(path)?
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        if Instant::now() >= deadline {
            return Err(invalid("GOVERNANCE_INPUT_LIMIT: read deadline exceeded"));
        }
        let count = file.read(&mut chunk)?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len() + count > MAX_GOVERNANCE_BYTES {
            return Err(invalid("GOVERNANCE_INPUT_LIMIT: document exceeds 16 MiB"));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
}

pub fn load(root: &Path) -> Result<Option<GovernanceDocument>, DecapodError> {
    let path = root.join(GOVERNANCE_PATH);
    if !path.exists() {
        return import_legacy(root);
    }
    let document = parse(&read_governance_bytes(root, &path)?)?;
    check_legacy_conflicts(root, &document)?;
    Ok(Some(document))
}

fn recognized_legacy_path(path: &str) -> bool {
    if LEGACY.iter().any(|(_, known)| *known == path) {
        return true;
    }
    let Some(name) = path.strip_prefix(".decapod/governance/recursive_passes/") else {
        return false;
    };
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && name != "."
        && name != ".."
        && name.ends_with(".json")
}

fn safe_legacy_file(root: &Path, relative: &str) -> Result<PathBuf, DecapodError> {
    if !recognized_legacy_path(relative) {
        return Err(invalid(
            "GOVERNANCE_UNSAFE_MIGRATION_PATH: only recognized legacy artifacts can be retired",
        ));
    }
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(invalid("Unsafe legacy path component"));
        }
        path.push(component.as_os_str());
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(invalid(
                    "GOVERNANCE_UNSAFE_MIGRATION_PATH: symlink legacy artifact",
                ));
            }
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(DecapodError::IoError(error)),
        }
    }
    Ok(path)
}

/// Physical source for read-only inventory diagnostics. Invalid legacy content
/// still has useful byte/HEAD divergence; this does not authorize importing it.
pub(crate) fn diagnostic_section_path(root: &Path, section: &str) -> &'static str {
    if !root.join(GOVERNANCE_PATH).exists()
        && let Some((_, legacy)) = LEGACY.iter().find(|(name, _)| *name == section)
        && safe_legacy_file(root, legacy).is_ok_and(|path| path.is_file())
    {
        return legacy;
    }
    GOVERNANCE_PATH
}

fn check_legacy_conflicts(root: &Path, document: &GovernanceDocument) -> Result<(), DecapodError> {
    for (path, expected) in &document.legacy_digests {
        let file = safe_legacy_file(root, path)?;
        if file.exists() && bytes_digest(&read_governance_bytes(root, &file)?) != *expected {
            return Err(invalid(format!(
                "GOVERNANCE_AUTHORITY_CONFLICT: {path} changed; no canonical mutation permitted"
            )));
        }
    }
    for (_, path) in LEGACY {
        let file = safe_legacy_file(root, path)?;
        if file.exists() && !document.legacy_digests.contains_key(*path) {
            return Err(invalid(format!(
                "GOVERNANCE_AUTHORITY_CONFLICT: unexpected legacy authority {path}"
            )));
        }
    }
    let passes = root.join(".decapod/governance/recursive_passes");
    if passes.is_dir() {
        for entry in fs::read_dir(passes).map_err(DecapodError::IoError)? {
            let entry = entry.map_err(DecapodError::IoError)?;
            let relative = format!(
                ".decapod/governance/recursive_passes/{}",
                entry.file_name().to_string_lossy()
            );
            safe_legacy_file(root, &relative)?;
            if !document.legacy_digests.contains_key(&relative) {
                return Err(invalid(
                    "GOVERNANCE_AUTHORITY_CONFLICT: unimported recursive pass",
                ));
            }
        }
    }
    Ok(())
}

fn import_legacy(root: &Path) -> Result<Option<GovernanceDocument>, DecapodError> {
    let mut document = GovernanceDocument::default();
    let mut found = false;
    for (section, path) in LEGACY {
        let file = safe_legacy_file(root, path)?;
        if !file.exists() {
            continue;
        }
        let bytes = read_governance_bytes(root, &file)?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|e| invalid(format!("Invalid legacy {path}: {e}")))?;
        validate_domain(section, &value)?;
        set_section(&mut document, section, value)?;
        document
            .legacy_digests
            .insert((*path).into(), bytes_digest(&bytes));
        found = true;
    }
    let passes = root.join(".decapod/governance/recursive_passes");
    if passes.is_dir() {
        for entry in fs::read_dir(&passes).map_err(DecapodError::IoError)? {
            let path = entry.map_err(DecapodError::IoError)?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                return Err(invalid(
                    "Unrecognized recursive-pass file; migration requires explicit disposition",
                ));
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|e| invalid(e.to_string()))?
                .to_string_lossy();
            safe_legacy_file(root, &relative)?;
            let bytes = read_governance_bytes(root, &path)?;
            let value: Value =
                serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
            if value["schema_version"] != "recursive-improvement-pass.v1" {
                return Err(invalid("Unsupported recursive-pass schema"));
            }
            let id = value["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalid("Recursive pass ID missing"))?
                .to_string();
            if document.recursive_passes.insert(id, value).is_some() {
                return Err(invalid("Duplicate recursive-pass ID"));
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|e| invalid(e.to_string()))?
                .to_string_lossy()
                .into_owned();
            document
                .legacy_digests
                .insert(relative, bytes_digest(&bytes));
            found = true;
        }
    }
    if found {
        prune_epochs(&mut document)?;
        validate_document(&document)?;
        Ok(Some(document))
    } else {
        Ok(None)
    }
}

fn validate_domain(section: &str, value: &Value) -> Result<(), DecapodError> {
    let version = value.get("schema_version").and_then(Value::as_str);
    match section {
        "plan" => {
            if !matches!(version, Some("1.0.0" | "1.1.0")) {
                return Err(invalid("Unsupported plan schema"));
            }
            serde_json::from_value::<crate::plan_governance::GovernedPlan>(value.clone())
                .map_err(|e| invalid(e.to_string()))?;
        }
        "trajectory" => {
            if !version.is_some_and(crate::core::trajectory::is_supported_trajectory_schema) {
                return Err(invalid("Unsupported trajectory schema"));
            }
            let artifact: crate::core::trajectory::TrajectoryArtifact =
                serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
            crate::core::trajectory::validate_loops(&artifact)?;
            if artifact
                .computed_hash_hex()
                .map_err(|e| invalid(e.to_string()))?
                != artifact.artifact_hash
            {
                return Err(invalid("Trajectory artifact hash mismatch"));
            }
        }
        "validation" => {
            let receipt: crate::core::validate::ValidationReceipt =
                serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
            receipt.validate_integrity()?;
        }
        "claims" => {
            if value.get("kind").and_then(Value::as_str) == Some("research_claims_ledger") {
                crate::core::research_claims::validate_legacy_value(value)?;
            } else {
                let claims: BTreeMap<String, ActiveClaim> =
                    serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
                for (id, claim) in claims {
                    validate_claim(&id, &claim)?;
                }
            }
        }
        // Read-only compatibility for retired provider evidence. Validate the
        // stored shape without binding it to current readiness or credentials.
        "jev" => {
            if version != Some("1.0.0") {
                return Err(invalid("Unsupported Jev schema"));
            }
            let ledger: crate::core::jev_history::JevObservationLedger =
                serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
            crate::core::jev_history::validate(&ledger)?;
        }
        _ => return Err(invalid(format!("Unknown governance section {section}"))),
    }
    Ok(())
}

fn set_section(
    document: &mut GovernanceDocument,
    section: &str,
    mut value: Value,
) -> Result<(), DecapodError> {
    validate_domain(section, &value)?;
    if section == "claims" {
        if value.get("kind").and_then(Value::as_str) == Some("research_claims_ledger") {
            document.legacy_claims = Some(value);
        } else {
            document.claims = serde_json::from_value(value).map_err(|e| invalid(e.to_string()))?;
        }
        return Ok(());
    }
    if section == "trajectory" {
        // Share exactly equal intent text. Do not conflate later scope with initial custody scope.
        if let Some(intents) = value
            .pointer_mut("/custody/intents")
            .and_then(Value::as_object_mut)
        {
            for (id, candidate) in intents.iter() {
                if let Some(existing) = document.intents.get(id)
                    && existing.get("raw_intent") != candidate.get("raw_intent")
                {
                    return Err(invalid(format!(
                        "INTENT_ORIGIN_CONFLICT: original request for {id} changed; use a distinct intent identity and retain the existing Git history"
                    )));
                }
                if let Some(existing) = document.intents.get(id) {
                    if existing.get("instruction_origin") != candidate.get("instruction_origin") {
                        return Err(invalid(
                            "INTENT_ORIGIN_CONFLICT: recorded origin provenance cannot be replaced in place",
                        ));
                    }
                    let prior = existing
                        .get("instruction_revisions")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let next = candidate
                        .get("instruction_revisions")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    if !next.starts_with(prior) {
                        return Err(invalid(
                            "INSTRUCTION_HISTORY_CONFLICT: recorded revisions may only append; prior source and ordering must remain intact",
                        ));
                    }
                    if next.len() == prior.len()
                        && existing.get("refined_intent").is_some_and(|v| !v.is_null())
                        && existing.get("refined_intent") != candidate.get("refined_intent")
                    {
                        return Err(invalid(
                            "INSTRUCTION_INTERPRETATION_CONFLICT: append a revision before replacing the recorded interpretation",
                        ));
                    }
                }
            }
            document.intents = std::mem::take(intents).into_iter().collect();
        }
        let intent = value
            .get("intent_id")
            .and_then(Value::as_str)
            .and_then(|id| document.intents.get(id));
        if let Some(intent) = intent {
            if value
                .get("original_intent")
                .is_some_and(|original| Some(original) != intent.get("raw_intent"))
            {
                return Err(invalid(
                    "INTENT_ORIGIN_CONFLICT: trajectory original_intent contradicts canonical custody; the original request cannot be reinterpreted in place",
                ));
            }
            for (outer, inner) in [
                ("original_intent", "raw_intent"),
                ("derived_intent", "refined_intent"),
            ] {
                if value.get(outer) == intent.get(inner) {
                    value.as_object_mut().unwrap().remove(outer);
                }
            }
        }
        if let Some(custody) = value.get_mut("custody").and_then(Value::as_object_mut) {
            custody.remove("intents");
            if custody
                .get("summaries")
                .and_then(Value::as_object)
                .is_some_and(|s| s.is_empty())
            {
                custody.remove("summaries");
            }
        }
        // These values are deterministically recomputed by the public trajectory model.
        value.as_object_mut().unwrap().remove("proof_status");
        value.as_object_mut().unwrap().remove("verdicts");
    }
    if section == "validation" {
        if let Some(epoch) = value.as_object_mut().unwrap().remove("validation_epoch") {
            let id = epoch["epoch_id"]
                .as_str()
                .ok_or_else(|| invalid("Validation epoch ID missing"))?
                .to_string();
            document.epochs.insert(id.clone(), epoch);
            value["epoch_ref"] = json!(id);
        }
        if value.pointer("/ci_prediction/reasons") == value.get("warnings")
            && value.get("warnings").is_some()
        {
            value["ci_prediction"]
                .as_object_mut()
                .unwrap()
                .remove("reasons");
            value["prediction_uses_warnings"] = json!(true);
        }
    }
    document.sections.insert(section.into(), value);
    Ok(())
}

pub(crate) fn get_section(
    document: &GovernanceDocument,
    section: &str,
) -> Result<Option<Value>, DecapodError> {
    if section == "claims" {
        return Ok(Some(document.legacy_claims.clone().unwrap_or(
            serde_json::to_value(&document.claims).map_err(|e| invalid(e.to_string()))?,
        )));
    }
    let Some(mut value) = document.sections.get(section).cloned() else {
        return Ok(None);
    };
    if !value.is_object() {
        return Err(invalid(format!(
            "Invalid governance section {section}: expected an object"
        )));
    }
    if section == "trajectory" {
        if !value
            .get("schema_version")
            .and_then(Value::as_str)
            .is_some_and(crate::core::trajectory::is_supported_trajectory_schema)
        {
            return Err(invalid("Unsupported trajectory schema"));
        }
        if value
            .get("custody")
            .is_some_and(|custody| !custody.is_object())
        {
            return Err(invalid("Invalid trajectory custody object"));
        }

        let intent = value
            .get("intent_id")
            .and_then(Value::as_str)
            .and_then(|id| document.intents.get(id));
        if let Some(intent) = intent {
            for (outer, inner) in [
                ("original_intent", "raw_intent"),
                ("derived_intent", "refined_intent"),
            ] {
                if value.get(outer).is_none() {
                    value[outer] = intent.get(inner).cloned().unwrap_or(Value::Null);
                }
            }
        }
        value["custody"]["intents"] =
            serde_json::to_value(&document.intents).map_err(|e| invalid(e.to_string()))?;
        if value["custody"].get("summaries").is_none() {
            value["custody"]["summaries"] = json!({});
        }
        value["proof_status"] = json!("no_checks_run");
        value["verdicts"] = json!({"intent_alignment":"unassessed","boundary_discipline":"unassessed","shortcut_risk":"unassessed","completion_proof":"unassessed"});
        let artifact: crate::core::trajectory::TrajectoryArtifact =
            serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
        let recomputed = artifact
            .with_recomputed_hash()
            .map_err(|e| invalid(e.to_string()))?;
        // Keep the stored hash so validation can detect tampering rather than silently bless it.
        let stored = value["artifact_hash"].clone();
        value = serde_json::to_value(recomputed).map_err(|e| invalid(e.to_string()))?;
        value["artifact_hash"] = stored;
    }
    if section == "validation" {
        if let Some(id) = value.as_object_mut().unwrap().remove("epoch_ref") {
            let epoch = id
                .as_str()
                .and_then(|id| document.epochs.get(id))
                .ok_or_else(|| invalid("Dangling validation epoch reference"))?;
            value["validation_epoch"] = epoch.clone();
        }
        if value
            .as_object_mut()
            .unwrap()
            .remove("prediction_uses_warnings")
            == Some(json!(true))
        {
            if !value.get("ci_prediction").is_some_and(Value::is_object) {
                return Err(invalid("Invalid validation prediction object"));
            }
            value["ci_prediction"]["reasons"] = value["warnings"].clone();
        }
    }
    Ok(Some(value))
}

fn validate_claim(id: &str, claim: &ActiveClaim) -> Result<(), DecapodError> {
    if id.trim().is_empty()
        || claim.statement.trim().is_empty()
        || claim.falsifier.trim().is_empty()
        || !["open", "supported", "refuted", "blocked"].contains(&claim.status.as_str())
        || claim
            .proof_refs
            .iter()
            .any(|reference| reference.trim().is_empty())
        || (claim.status == "supported" && claim.proof_refs.is_empty())
    {
        return Err(invalid(
            "Claims require an ID, statement, falsifier, bounded status, and proof references for support",
        ));
    }
    let invalidated_refs = claim.all_invalidated_proof_refs();
    if claim
        .proof_refs
        .iter()
        .any(|reference| invalidated_refs.contains(reference))
    {
        return Err(invalid(format!(
            "STALE_INVALIDATED_PROOF_REF: claim '{id}' reuses a proof reference invalidated by a criterion revision or challenge; execute fresh proof"
        )));
    }
    let mut rev_versions = BTreeSet::new();
    for rev in &claim.criteria_revisions {
        if rev.version < 2
            || !rev_versions.insert(rev.version)
            || rev.authority.trim().is_empty()
            || rev.impact.trim().is_empty()
            || rev.updated_criteria.is_empty()
            || rev.updated_criteria.iter().any(|c| c.trim().is_empty())
        {
            return Err(invalid(format!(
                "INVALID_CRITERION_REVISION: claim '{id}' has an invalid criterion revision entry"
            )));
        }
    }
    let mut correction_map: BTreeMap<&str, &ClaimCorrection> = BTreeMap::new();
    for corr in &claim.corrections {
        if corr.correction_id.trim().is_empty()
            || corr.addresses_challenge_id.trim().is_empty()
            || corr.previous_candidate_revision.trim().is_empty()
            || corr.corrected_candidate_revision.trim().is_empty()
            || corr.corrected_candidate_revision == corr.previous_candidate_revision
            || corr.summary.trim().is_empty()
            || corr.retest_proof_refs.is_empty()
            || corr.retest_proof_refs.iter().any(|r| r.trim().is_empty())
            || correction_map
                .insert(corr.correction_id.as_str(), corr)
                .is_some()
        {
            return Err(invalid(format!(
                "INVALID_CLAIM_CORRECTION: claim '{id}' correction '{}' requires a distinct corrected candidate revision and non-empty fresh retest proof refs",
                corr.correction_id
            )));
        }
    }
    let mut challenge_ids = BTreeSet::new();
    for ch in &claim.challenges {
        if ch.challenge_id.trim().is_empty()
            || !challenge_ids.insert(ch.challenge_id.as_str())
            || ch.challenger.trim().is_empty()
            || ch.reason.trim().is_empty()
            || ch.challenged_candidate_revision.trim().is_empty()
        {
            return Err(invalid(format!(
                "INVALID_CLAIM_CHALLENGE: claim '{id}' has a malformed or duplicate challenge"
            )));
        }
        match ch.status {
            ClaimChallengeStatus::Open | ClaimChallengeStatus::ConfirmedFailure => {}
            ClaimChallengeStatus::UnresolvedMissingFact => {
                if ch
                    .missing_fact
                    .as_deref()
                    .is_none_or(|fact| fact.trim().is_empty())
                {
                    return Err(invalid(format!(
                        "INVALID_CLAIM_CHALLENGE: unresolved challenge '{}' on claim '{id}' must specify the exact missing_fact",
                        ch.challenge_id
                    )));
                }
            }
            ClaimChallengeStatus::ResolvedByIndependentEvidence => {
                let Some(ev_ref) = ch
                    .resolution_evidence_ref
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                else {
                    return Err(invalid(format!(
                        "MISSING_INDEPENDENT_EVIDENCE: resolved challenge '{}' on claim '{id}' requires a non-empty resolution_evidence_ref",
                        ch.challenge_id
                    )));
                };
                if ch.invalidated_proof_refs.iter().any(|r| r == ev_ref) {
                    return Err(invalid(format!(
                        "STALE_INVALIDATED_PROOF_REF: challenge '{}' on claim '{id}' cannot be resolved with invalidated proof ref '{ev_ref}'",
                        ch.challenge_id
                    )));
                }
            }
            ClaimChallengeStatus::SupersededByCorrectionAndRetest => {
                let Some(corr_id) = ch
                    .resolved_by_correction_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                else {
                    return Err(invalid(format!(
                        "MISSING_CORRECTION_PROVENANCE: superseded challenge '{}' on claim '{id}' requires resolved_by_correction_id",
                        ch.challenge_id
                    )));
                };
                let Some(corr) = correction_map.get(corr_id) else {
                    return Err(invalid(format!(
                        "UNKNOWN_CORRECTION_ID: challenge '{}' on claim '{id}' references unknown correction '{corr_id}'",
                        ch.challenge_id
                    )));
                };
                if corr.addresses_challenge_id != ch.challenge_id
                    || corr.corrected_candidate_revision == ch.challenged_candidate_revision
                    || corr
                        .retest_proof_refs
                        .iter()
                        .any(|r| ch.invalidated_proof_refs.iter().any(|inv| inv == r))
                {
                    return Err(invalid(format!(
                        "STALE_PRE_CORRECTION_PROOF: correction '{corr_id}' for challenge '{}' on claim '{id}' must target a new candidate revision with fresh non-invalidated retest proof refs",
                        ch.challenge_id
                    )));
                }
            }
        }
    }
    if claim.status == "supported" && claim.has_open_challenges() {
        return Err(invalid(format!(
            "CLAIM_CHALLENGE_UNRESOLVED: claim '{id}' cannot be marked 'supported' while challenges {:?} remain open or unresolved",
            claim.open_challenge_ids()
        )));
    }
    Ok(())
}

fn live_epoch_refs(document: &GovernanceDocument) -> Result<BTreeSet<String>, DecapodError> {
    fn collect(value: &Value, refs: &mut BTreeSet<String>, proof: bool) {
        match value {
            Value::String(reference) if proof => {
                if let Some(id) = reference.strip_prefix("epoch:") {
                    refs.insert(id.to_string());
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, refs, proof);
                }
            }
            Value::Object(object) => {
                for (key, item) in object {
                    collect(
                        item,
                        refs,
                        proof
                            || [
                                "proof_refs",
                                "state_refs",
                                "artifact_ref",
                                "evidence_artifact",
                                "decision_ref",
                                "ref",
                            ]
                            .contains(&key.as_str()),
                    );
                }
            }
            _ => (),
        }
    }
    let mut value = serde_json::to_value(document).map_err(|e| invalid(e.to_string()))?;
    value.as_object_mut().unwrap().remove("epochs");
    let mut refs = BTreeSet::new();
    collect(&value, &mut refs, false);
    if let Some(id) = document
        .sections
        .get("validation")
        .and_then(|v| v.get("epoch_ref"))
        .and_then(Value::as_str)
    {
        refs.insert(id.to_string());
    }
    // Older callers may use the raw epoch ID in checkpoint references.
    for checkpoint in &document.checkpoints {
        for reference in &checkpoint.proof_refs {
            if document.epochs.contains_key(reference) {
                refs.insert(reference.clone());
            }
        }
    }
    Ok(refs)
}

fn prune_epochs(document: &mut GovernanceDocument) -> Result<(), DecapodError> {
    let live = live_epoch_refs(document)?;
    document.epochs.retain(|id, _| live.contains(id));
    Ok(())
}

fn validate_document(document: &GovernanceDocument) -> Result<(), DecapodError> {
    if document
        .legacy_digests
        .keys()
        .any(|path| !recognized_legacy_path(path))
    {
        return Err(invalid(
            "GOVERNANCE_UNSAFE_MIGRATION_PATH: unrecognized persisted cleanup path",
        ));
    }
    if document.schema_version != SCHEMA_VERSION {
        return Err(invalid("Unsupported governance schema"));
    }
    for section in document.sections.keys() {
        if !SECTIONS.contains(&section.as_str()) {
            return Err(invalid(format!("Unknown governance section {section}")));
        }
        if let Some(value) = get_section(document, section)? {
            validate_domain(section, &value)?;
        }
    }
    for id in live_epoch_refs(document)? {
        if !document.epochs.contains_key(&id) {
            return Err(invalid(format!("GOVERNANCE_DANGLING_EPOCH: epoch:{id}")));
        }
    }
    for resolution in document.resolutions.values() {
        if resolution.resolution.trim().is_empty()
            || resolution.proof_refs.is_empty()
            || resolution.proof_refs.iter().any(|r| r.trim().is_empty())
        {
            return Err(invalid(
                "Obligation resolutions require substantive text and proof references",
            ));
        }
    }
    for value in document.recursive_passes.values() {
        crate::core::validate::validate_recursive_value(value)?;
    }
    for (id, claim) in &document.claims {
        validate_claim(id, claim)?;
    }
    if let Some(legacy) = &document.legacy_claims {
        crate::core::research_claims::validate_legacy_value(legacy)?;
    }
    let mut ids = BTreeSet::new();
    for checkpoint in &document.checkpoints {
        if checkpoint.id.is_empty()
            || checkpoint.summary.trim().is_empty()
            || !ids.insert(&checkpoint.id)
            || checkpoint
                .proof_refs
                .iter()
                .any(|reference| reference.trim().is_empty())
            || !checkpoint.input_digest.starts_with("sha256:")
        {
            return Err(invalid("Invalid or duplicate governance checkpoint"));
        }
    }
    for consolidation in &document.consolidations {
        if consolidation.primary_change_id.trim().is_empty()
            || consolidation.absorbed_change_id.trim().is_empty()
            || consolidation.primary_change_id == consolidation.absorbed_change_id
            || consolidation.primary_head_commit.trim().is_empty()
            || consolidation.absorbed_head_commit.trim().is_empty()
            || consolidation.absorbed_base_commit.trim().is_empty()
            || consolidation.target_base.trim().is_empty()
            || consolidation.reason.trim().is_empty()
            || consolidation.recorded_at.trim().is_empty()
            || consolidation
                .absorbed_checkpoint_ids
                .iter()
                .any(|id| id.trim().is_empty())
        {
            return Err(invalid("Invalid workstream consolidation audit record"));
        }
    }
    if let Some(change) = &document.change {
        if change.id.trim().is_empty()
            || change.base_commit.is_empty()
            || change.target_base.is_empty()
        {
            return Err(invalid("Invalid PR identity"));
        }
    } else if !document.checkpoints.is_empty()
        || !document.claims.is_empty()
        || !document.consolidations.is_empty()
    {
        return Err(invalid(
            "Active claims, checkpoints, and consolidations require an explicit PR identity",
        ));
    }
    Ok(())
}

thread_local! { static HELD: RefCell<BTreeSet<PathBuf>> = const { RefCell::new(BTreeSet::new()) }; }
struct HeldGuard {
    path: PathBuf,
    file: fs::File,
}
impl Drop for HeldGuard {
    fn drop(&mut self) {
        HELD.with(|held| {
            held.borrow_mut().remove(&self.path);
        });
        let _ = FileExt::unlock(&self.file);
    }
}

/// Reentrant on this thread only; distinct threads/processes must acquire the OS lock.
pub fn with_lock<T>(
    root: &Path,
    f: impl FnOnce() -> Result<T, DecapodError>,
) -> Result<T, DecapodError> {
    let root = root.canonicalize().map_err(DecapodError::IoError)?;
    require_branch_local_governance(&root)?;
    // This document is branch-local even when data/ is mounted from the host.
    // Keep its advisory lock on the same workspace volume in both namespaces.
    let path = root.join(".decapod/managed/governance-document.lock");
    if HELD.with(|held| held.borrow().contains(&path)) {
        return f();
    }
    crate::core::fs_permissions::ensure_storage_dir(path.parent().unwrap())
        .map_err(DecapodError::IoError)?;
    let file = crate::core::fs_permissions::open_storage_file(
        &path,
        OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false),
    )
    .map_err(DecapodError::IoError)?;
    let start = Instant::now();
    loop {
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => break,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(5) =>
            {
                #[cfg(test)]
                tests::observe_document_lock_contention();
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => {
                return Err(invalid(format!(
                    "GOVERNANCE_LOCK_BUSY: bounded document lock unavailable: {e}"
                )));
            }
        }
    }
    HELD.with(|held| {
        held.borrow_mut().insert(path.clone());
    });
    let _guard = HeldGuard { path, file };
    f()
}

#[cfg(any(target_os = "linux", test))]
fn governance_overmounted(root: &Path, mountinfo: &str) -> bool {
    mountinfo
        .lines()
        .filter_map(|line| line.split_whitespace().nth(4))
        .any(|point| {
            let point = point
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            let point = Path::new(&point);
            point == root.join(".decapod") || point == root.join(GOVERNANCE_PATH)
        })
}

/// Tracked governance must be private to the work branch. Sharing data/ is
/// intentional; an older whole-.decapod bind mount aliases accepted host state.
fn require_branch_local_governance(root: &Path) -> Result<(), DecapodError> {
    let root = root.canonicalize().map_err(DecapodError::IoError)?;
    let aliased = || {
        invalid(
            "GOVERNANCE_WORKSPACE_ALIAS: tracked governance is shared or overmounted; recreate the workspace with branch-local governance and supported shared runtime mounts. Existing evidence was preserved",
        )
    };
    for path in [root.join(".decapod"), root.join(GOVERNANCE_PATH)] {
        if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            return Err(aliased());
        }
    }
    #[cfg(target_os = "linux")]
    if governance_overmounted(
        &root,
        &fs::read_to_string("/proc/self/mountinfo").map_err(DecapodError::IoError)?,
    ) {
        return Err(aliased());
    }
    #[cfg(unix)]
    if let Some(host) = crate::core::workspace::host_repo_from_canonical_workspace(&root) {
        use std::os::unix::fs::MetadataExt;
        for relative in [".decapod", GOVERNANCE_PATH] {
            if let (Ok(local), Ok(accepted)) = (
                fs::metadata(root.join(relative)),
                fs::metadata(host.join(relative)),
            ) && local.dev() == accepted.dev()
                && local.ino() == accepted.ino()
            {
                return Err(aliased());
            }
        }
    }
    Ok(())
}

fn save(root: &Path, document: &GovernanceDocument) -> Result<(), DecapodError> {
    require_branch_local_governance(root)?;
    validate_document(document)?;
    check_legacy_conflicts(root, document)?;
    crate::core::workunit::validate_legacy_workunits(root)?;
    let mut bytes = serde_json::to_vec_pretty(document).map_err(|e| invalid(e.to_string()))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_GOVERNANCE_BYTES {
        return Err(invalid(
            "GOVERNANCE_INPUT_LIMIT: publication would exceed 16 MiB",
        ));
    }
    let canonical = root.join(GOVERNANCE_PATH);
    let existing = match read_governance_bytes(root, &canonical) {
        Ok(bytes) => Some(bytes),
        Err(DecapodError::IoError(error)) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if existing.as_deref() != Some(bytes.as_slice()) {
        crate::core::atomic::write_atomic(&canonical, &bytes).map_err(DecapodError::IoError)?;
    }
    // Write first. Interrupted cleanup is recoverable using the recorded input digests.
    for (path, expected) in &document.legacy_digests {
        let file = safe_legacy_file(root, path)?;
        if file.exists() {
            if bytes_digest(&read_governance_bytes(root, &file)?) != *expected {
                return Err(invalid(
                    "Legacy file changed during migration; canonical document preserved, cleanup stopped",
                ));
            }
            fs::remove_file(file).map_err(DecapodError::IoError)?;
        }
    }
    crate::core::workunit::migrate_legacy_workunits(root)?;
    let _ = fs::remove_dir(root.join(".decapod/governance/recursive_passes"));
    let _ = fs::remove_dir(root.join(".decapod/governance"));
    Ok(())
}

pub fn migrate(root: &Path) -> Result<GovernanceDocument, DecapodError> {
    with_lock(root, || {
        let document = load(root)?.unwrap_or_default();
        save(root, &document)?;
        Ok(document)
    })
}

pub fn read_section(root: &Path, section: &str) -> Result<Option<Value>, DecapodError> {
    load(root)?
        .map(|document| get_section(&document, section))
        .transpose()
        .map(Option::flatten)
}

/// Apply a related logical batch with one locked read, validation, and atomic save.
/// No partial section becomes visible if any update is invalid. Identical bytes
/// are a no-op, while legacy cleanup is still completed when necessary.
pub fn write_sections(root: &Path, updates: &[(&str, Option<Value>)]) -> Result<(), DecapodError> {
    with_lock(root, || {
        let mut document = load(root)?.unwrap_or_default();
        for (section, value) in updates {
            if !SECTIONS.contains(section) && *section != "claims" {
                return Err(invalid(format!("Unknown governance section {section}")));
            }
            match value {
                Some(value) => set_section(&mut document, section, value.clone())?,
                None if *section == "claims" => {
                    document.claims.clear();
                    document.legacy_claims = None;
                }
                None => {
                    document.sections.remove(*section);
                }
            }
        }
        prune_epochs(&mut document)?;
        save(root, &document)
    })
}

pub fn write_section(root: &Path, section: &str, value: &Value) -> Result<(), DecapodError> {
    write_sections(root, &[(section, Some(value.clone()))])
}

pub fn remove_section(root: &Path, section: &str) -> Result<(), DecapodError> {
    write_sections(root, &[(section, None)])
}

pub fn section_hash(root: &Path, section: &str) -> Result<String, DecapodError> {
    match read_section(root, section)? {
        Some(value) => digest(&value),
        None => Ok("missing".into()),
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, DecapodError> {
    immutable_archive_git(root, args)
}

/// Bind durable policy, PR identity and carried obligations without binding
/// generated receipts/checkpoints back to themselves.
pub fn validation_context_hash(root: &Path) -> Result<String, DecapodError> {
    let document = load(root)?.unwrap_or_default();
    digest(&json!({
        "baseline": document.baseline,
        "change": document.change,
        "resolutions": document.resolutions,
        "recursive_passes": document.recursive_passes,
    }))
}

/// Compare the selected lineage with its retained first-parent source history.
/// Bad intermediate source rewrites remain Git observations; restoring the
/// canonical source permits fresh proof. This is not a host-operation witness.
pub(crate) fn verify_instruction_history_with(
    base: &str,
    head: &str,
    current: &Value,
    read: &mut impl FnMut(&[&str]) -> Result<Vec<u8>, DecapodError>,
) -> Result<Vec<String>, DecapodError> {
    let Some(intent_id) = current
        .pointer("/sections/trajectory/intent_id")
        .and_then(Value::as_str)
    else {
        return Ok(vec![]);
    };
    let Some(final_record) = current.get("intents").and_then(|v| v.get(intent_id)) else {
        return Err(invalid(
            "INSTRUCTION_ORIGIN_MISSING: current trajectory must retain its selected source",
        ));
    };
    let revisions = |record: &Value| {
        record
            .get("instruction_revisions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let same_origin = |left: &Value, right: &Value| {
        left.get("raw_intent") == right.get("raw_intent")
            && left.get("instruction_origin") == right.get("instruction_origin")
    };
    let mut canonical: Option<Value> = None;
    let entry = read(&["ls-tree", "-z", base, "--", GOVERNANCE_PATH])?;
    if !entry.is_empty() {
        if !entry.starts_with(b"100644 blob ") {
            return Err(invalid(
                "INSTRUCTION_SOURCE_UNSUPPORTED: accepted governance must be a regular blob",
            ));
        }
        let bytes = read(&["show", &format!("{base}:{GOVERNANCE_PATH}")])?;
        if bytes.len() > MAX_GOVERNANCE_BYTES {
            return Err(invalid(
                "INSTRUCTION_HISTORY_LIMIT: governance source exceeds bound",
            ));
        }
        let document: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        canonical = document
            .get("intents")
            .and_then(|v| v.get(intent_id))
            .cloned();
    }
    let range = format!("{base}..{head}");
    let commits = read(&[
        "rev-list",
        "--first-parent",
        "--reverse",
        "--max-count=257",
        &range,
        "--",
        GOVERNANCE_PATH,
    ])?;
    let commits = std::str::from_utf8(&commits)
        .map_err(|e| invalid(e.to_string()))?
        .lines()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if commits.len() > 256 {
        return Err(invalid(
            "INSTRUCTION_HISTORY_LIMIT: preserve the source history and use a supported bounded continuation; no uninspected history can grant source authority",
        ));
    }
    let mut historical_rewrites = Vec::new();
    for commit in commits {
        if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid(
                "INSTRUCTION_HISTORY_INVALID: commit identity is not immutable",
            ));
        }
        let entry = read(&["ls-tree", "-z", commit, "--", GOVERNANCE_PATH])?;
        if entry.is_empty() {
            continue;
        }
        if !entry.starts_with(b"100644 blob ") {
            return Err(invalid(
                "INSTRUCTION_SOURCE_UNSUPPORTED: governance history must contain regular blobs",
            ));
        }
        let bytes = read(&["show", &format!("{commit}:{GOVERNANCE_PATH}")])?;
        if bytes.len() > MAX_GOVERNANCE_BYTES {
            return Err(invalid(
                "INSTRUCTION_HISTORY_LIMIT: governance source exceeds bound",
            ));
        }
        let document: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        let Some(record) = document.get("intents").and_then(|v| v.get(intent_id)) else {
            continue;
        };
        let valid = canonical.as_ref().is_none_or(|prior| {
            same_origin(prior, record)
                && revisions(record).starts_with(&revisions(prior))
                && (revisions(record).len() > revisions(prior).len()
                    || prior.get("refined_intent").is_none_or(Value::is_null)
                    || prior.get("refined_intent") == record.get("refined_intent"))
        });
        if valid {
            canonical = Some(record.clone());
        } else {
            historical_rewrites.push(commit.to_owned());
        }
    }
    let Some(canonical) = canonical else {
        return Err(invalid(
            "INSTRUCTION_ORIGIN_MISSING: commit the selected recorded source before validation",
        ));
    };
    if !same_origin(&canonical, final_record)
        || revisions(&canonical) != revisions(final_record)
        || canonical.get("refined_intent") != final_record.get("refined_intent")
    {
        return Err(invalid(format!(
            "INSTRUCTION_HISTORY_CONFLICT: current {intent_id} rewrites or drops its recorded origin, interpretation or revisions. Restore the retained source, append legitimate corrections in the same lineage, reaccept the plan and rerun fresh proof. Historical source observations remain in Git."
        )));
    }
    Ok(historical_rewrites)
}

fn imported_from_git(
    root: &Path,
    document: &GovernanceDocument,
    revision: &str,
) -> Result<GovernanceDocument, DecapodError> {
    let committed_paths = immutable_archive_git(
        root,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            revision,
            "--",
            ".decapod/governance",
        ],
    )?;
    if committed_paths
        .lines()
        .filter(|path| recognized_legacy_path(path))
        .any(|path| !document.legacy_digests.contains_key(path))
    {
        return Err(invalid(
            "GOVERNANCE_UNARCHIVED_WORK: inherited legacy evidence is missing; restore it before starting a compact new PR",
        ));
    }
    let mut imported = GovernanceDocument::default();
    for (path, expected) in &document.legacy_digests {
        if !recognized_legacy_path(path) {
            return Err(invalid("Unsafe legacy proof reference"));
        }
        let output = crate::core::entrypoint_integrity::history_git(
            root,
            &["show", &format!("{revision}:{path}")],
        )
        .ok_or_else(|| {
            invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE: cannot read committed legacy evidence")
        })?;
        if !output.status.success() || bytes_digest(&output.stdout) != *expected {
            return Err(invalid(format!(
                "GOVERNANCE_UNARCHIVED_WORK: {path} differs from committed legacy evidence"
            )));
        }
        let value: Value =
            serde_json::from_slice(&output.stdout).map_err(|e| invalid(e.to_string()))?;
        if let Some((section, _)) = LEGACY.iter().find(|(_, legacy)| legacy == path) {
            set_section(&mut imported, section, value)?;
        } else {
            let id = value["id"]
                .as_str()
                .ok_or_else(|| invalid("Legacy pass ID missing"))?
                .to_string();
            imported.recursive_passes.insert(id, value);
        }
        imported
            .legacy_digests
            .insert(path.clone(), expected.clone());
    }
    validate_document(&imported)?;
    Ok(imported)
}

/// Archive decisions read local immutable objects, never a caller-selected
/// repository, replacement object, or lazy-fetched remote substitute.
fn immutable_archive_git(root: &Path, args: &[&str]) -> Result<String, DecapodError> {
    let output = crate::core::entrypoint_integrity::history_git(root, args).ok_or_else(|| {
        invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE: cannot read immutable archive evidence")
    })?;
    if !output.status.success() {
        return Err(invalid(
            "GOVERNANCE_GIT_PROOF_UNAVAILABLE: inspect immutable repository history and retry",
        ));
    }
    String::from_utf8(output.stdout)
        .map(|value| value.trim().to_string())
        .map_err(|_| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE: invalid archive evidence encoding"))
}

pub(crate) fn recoverable_in_git(
    root: &Path,
    document: &GovernanceDocument,
) -> Result<(), DecapodError> {
    crate::core::entrypoint_integrity::ensure_ungrafted(root)
        .map_err(|error| invalid(format!("GOVERNANCE_GIT_PROOF_UNAVAILABLE: {error}")))?;
    // Pin the actual repository HEAD once so every canonical/legacy read is
    // about the same immutable predecessor rather than independently moving refs.
    let revision = immutable_archive_git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let archived = match immutable_archive_git(
        root,
        &["show", &format!("{revision}:{GOVERNANCE_PATH}")],
    ) {
        Ok(content) => parse(content.as_bytes())?,
        Err(_) if !document.legacy_digests.is_empty() => {
            imported_from_git(root, document, &revision)?
        }
        Err(_) => {
            let is_empty = serde_json::to_value(document).map_err(|e| invalid(e.to_string()))?
                == serde_json::to_value(GovernanceDocument::default())
                    .map_err(|e| invalid(e.to_string()))?;
            let inherited_legacy = immutable_archive_git(
                root,
                &[
                    "ls-tree",
                    "-r",
                    "--name-only",
                    &revision,
                    "--",
                    ".decapod/governance",
                ],
            )
            .is_ok_and(|paths| paths.lines().any(recognized_legacy_path));
            if is_empty && !inherited_legacy {
                return Ok(());
            }
            return Err(invalid(
                "GOVERNANCE_UNARCHIVED_WORK: no committed source can preserve the complete current document",
            ));
        }
    };
    if digest(&serde_json::to_value(archived).map_err(|e| invalid(e.to_string()))?)?
        != digest(&serde_json::to_value(document).map_err(|e| invalid(e.to_string()))?)?
    {
        return Err(invalid(
            "GOVERNANCE_UNARCHIVED_WORK: commit the prior work before starting a compact new PR",
        ));
    }
    Ok(())
}

/// Captured current task context, never inferred from the inherited PR journal.
pub struct BranchWorkContext {
    pub title: String,
    pub intent: String,
    pub todo_ids: Vec<String>,
    pub scope: Vec<String>,
}

/// Initialize only a proven fresh branch from its accepted base. An active
/// change ID is durable across invocations, branch renames, and rebases.
/// Callers must enforce normal session and isolated-workspace mutation gates.
pub fn initialize_workbranch(
    root: &Path,
    base_ref: &str,
    context: Option<&BranchWorkContext>,
) -> Result<Option<GovernanceDocument>, DecapodError> {
    initialize_workbranch_at(root, base_ref, context, None)
}

pub(crate) fn initialize_workbranch_at(
    root: &Path,
    base_ref: &str,
    context: Option<&BranchWorkContext>,
    created_base: Option<&str>,
) -> Result<Option<GovernanceDocument>, DecapodError> {
    let branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    let target = normalized_base_label(base_ref);
    if matches!(branch.as_str(), "main" | "master") || branch == target {
        return Ok(None);
    }
    require_branch_local_governance(root)?;
    with_lock(root, || {
        let loaded = load(root)?;
        let previous = loaded.clone().unwrap_or_default();
        let head = git(root, &["rev-parse", "HEAD"])?;
        let base = git(
            root,
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{commit}}", created_base.unwrap_or(base_ref)),
            ],
        )?;
        let accepted = git(root, &["show", &format!("{base}:{GOVERNANCE_PATH}")])
            .ok()
            .map(|text| parse(text.as_bytes()))
            .transpose()?;
        let reflog = git(
            root,
            &[
                "reflog",
                "show",
                "--format=%H %gs",
                &format!("refs/heads/{branch}"),
            ],
        )?;
        let created_at_head = created_base.map_or_else(
            || {
                reflog.lines().last().is_some_and(|entry| {
                    entry.starts_with(&format!("{head} branch: Created from "))
                })
            },
            |created| created == head,
        );
        let starts_at_base = created_at_head
            && Command::new("git")
                .args(["merge-base", "--is-ancestor", &head, &base])
                .current_dir(root)
                .status()
                .map_err(DecapodError::IoError)?
                .success();
        let inherited = if starts_at_base {
            git(root, &["show", &format!("{head}:{GOVERNANCE_PATH}")])
                .ok()
                .map(|text| parse(text.as_bytes()))
                .transpose()?
        } else {
            accepted
        };
        if starts_at_base && loaded.is_none() && inherited.is_some() {
            return Err(invalid(
                "GOVERNANCE_UNARCHIVED_WORK: inherited governance is missing from this worktree; restore the accepted document before initialization",
            ));
        }
        if let Some(change) = &previous.change {
            if inherited
                .as_ref()
                .and_then(|doc| doc.change.as_ref())
                .map(|c| &c.id)
                != Some(&change.id)
            {
                if normalized_base_label(&change.target_base) != target {
                    return Err(invalid(
                        "GOVERNANCE_PR_TARGET_MISMATCH: active workstream target changed; existing journal was preserved",
                    ));
                }
                verify_base_binding(root, &previous, &base, &head, Some(target))?;
                return Ok(Some(previous));
            }
        } else if !starts_at_base {
            // Bootstrap repositories and existing explicit workflows keep their
            // current document until an actual branch-start boundary is known.
            return Ok(Some(previous));
        }
        if !starts_at_base {
            // At an unchanged accepted base, a missing creation reflog is not
            // evidence of a fresh branch. Require an explicit fork commit
            // instead of silently admitting an unproven initialization.
            if created_base.is_none() && context.is_some() && reflog.is_empty() && head == base {
                return Err(invalid(
                    "GOVERNANCE_BRANCH_CREATION_PROOF_REQUIRED: pass the captured fork commit when the branch creation reflog is unavailable",
                ));
            }
            // Existing branches with their own commits retain their journal.
            // Neither a missing reflog nor inherited acceptance can erase work.
            return Ok(Some(previous));
        }
        if previous.change.is_none() && context.is_none() {
            return Ok(Some(previous));
        }
        let context = context.ok_or_else(|| invalid(
            "GOVERNANCE_WORK_CONTEXT_REQUIRED: claim the current task, then rerun workspace ensure or agent.init; inherited governance was preserved"
        ))?;
        if context.title.trim().is_empty()
            || context.intent.trim().is_empty()
            || context.todo_ids.is_empty()
        {
            return Err(invalid(
                "GOVERNANCE_WORK_CONTEXT_REQUIRED: current task title, intent, and identity are required",
            ));
        }
        begin_pr_from_context(
            root,
            &format!("change_{}", crate::core::ulid::new_ulid()),
            base_ref,
            Some(&head),
            Some(context),
        )
        .map(Some)
    })
}

pub fn begin_pr(
    root: &Path,
    change_id: &str,
    base_ref: &str,
) -> Result<GovernanceDocument, DecapodError> {
    begin_pr_from_context(root, change_id, base_ref, None, None)
}

fn begin_pr_from_context(
    root: &Path,
    change_id: &str,
    base_ref: &str,
    captured_base: Option<&str>,
    context: Option<&BranchWorkContext>,
) -> Result<GovernanceDocument, DecapodError> {
    if change_id.trim().is_empty() {
        return Err(invalid("A stable PR change ID is required"));
    }
    with_lock(root, || {
        let previous = load(root)?.unwrap_or_default();
        if let Some(change) = &previous.change
            && change.id == change_id
        {
            if normalized_base_label(&change.target_base) != normalized_base_label(base_ref) {
                return Err(invalid(
                    "GOVERNANCE_PR_IDENTITY_CONFLICT: the same PR ID cannot silently change its target base",
                ));
            }
            return Ok(previous);
        }
        recoverable_in_git(root, &previous)?;
        let base_commit = git(
            root,
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{commit}}", captured_base.unwrap_or(base_ref)),
            ],
        )?;
        if let Some(old_change) = &previous.change {
            let accepted_text = git(root, &["show", &format!("{base_commit}:{GOVERNANCE_PATH}")])
                .map_err(|_| {
                invalid("GOVERNANCE_PR_NOT_ACCEPTED: previous PR record is absent from target base")
            })?;
            let accepted = parse(accepted_text.as_bytes())?;
            if accepted.change.as_ref().map(|change| change.id.as_str())
                != Some(old_change.id.as_str())
                || digest(&serde_json::to_value(&accepted).map_err(|e| invalid(e.to_string()))?)?
                    != digest(
                        &serde_json::to_value(&previous).map_err(|e| invalid(e.to_string()))?,
                    )?
            {
                return Err(invalid(
                    "GOVERNANCE_PR_NOT_ACCEPTED: merge/accept the previous record into its target base before starting a compact new PR",
                ));
            }
            if normalized_base_label(&old_change.target_base) != normalized_base_label(base_ref) {
                return Err(invalid(
                    "GOVERNANCE_PR_TARGET_CHANGED: start from the accepted target, do not relabel unrelated base history",
                ));
            }
        }
        let mut baseline = previous.baseline.clone();
        baseline.accepted_commit = Some(base_commit.clone());
        baseline.release = git(root, &["describe", "--tags", "--exact-match", &base_commit]).ok();
        for (id, claim) in &previous.claims {
            if matches!(claim.status.as_str(), "open" | "blocked") {
                baseline.unresolved.insert(
                    format!("claim:{id}"),
                    serde_json::to_value(claim).map_err(|e| invalid(e.to_string()))?,
                );
            }
        }
        if let Some(plan) = get_section(&previous, "plan")? {
            for field in [
                "unknowns",
                "human_questions",
                "unresolved_contradictions",
                "deferred_questions",
            ] {
                if let Some(items) = plan.get(field).and_then(Value::as_array) {
                    for item in items {
                        if item.as_str().is_some_and(|s| !s.trim().is_empty()) {
                            baseline
                                .unresolved
                                .insert(format!("plan:{}", &digest(item)?[7..23]), item.clone());
                        }
                    }
                }
            }
        }
        if let Some(trajectory) = get_section(&previous, "trajectory")? {
            for field in ["unresolved_assumptions", "blockers"] {
                if let Some(items) = trajectory.get(field).and_then(Value::as_array) {
                    for item in items {
                        baseline.unresolved.insert(
                            format!("trajectory:{}", &digest(item)?[7..23]),
                            item.clone(),
                        );
                    }
                }
            }
        }
        if let Some(plan) = get_section(&previous, "plan")?
            && let Some(reviews) = plan.get("spec_reviews").and_then(Value::as_array)
        {
            for review in reviews {
                if review.get("disposition").and_then(Value::as_str) == Some("requires_decision") {
                    baseline.unresolved.insert(
                        format!(
                            "spec-review:{}",
                            review["path"].as_str().unwrap_or("unknown")
                        ),
                        review.clone(),
                    );
                }
            }
        }
        if let Some(ledger) = &previous.legacy_claims {
            if let Some(claims) = ledger.get("claims").and_then(Value::as_array) {
                for claim in claims {
                    if let Some(questions) = claim.get("open_questions").and_then(Value::as_array) {
                        for question in questions {
                            if matches!(
                                question.get("status").and_then(Value::as_str),
                                Some("open" | "deferred")
                            ) {
                                baseline.unresolved.insert(
                                    format!(
                                        "claim:{}:question:{}",
                                        claim["id"].as_str().unwrap_or("unknown"),
                                        question["id"].as_str().unwrap_or("unknown")
                                    ),
                                    question.clone(),
                                );
                            }
                        }
                    }
                }
            }
            for field in ["review_policy", "new_capability_rule", "change_control"] {
                if let Some(value) = ledger.pointer(&format!("/governance/{field}")) {
                    baseline.policy.insert(field.into(), value.clone());
                }
            }
        }
        let mut document = GovernanceDocument {
            baseline,
            change: Some(ChangeIdentity {
                id: change_id.into(),
                base_commit,
                target_base: base_ref.into(),
            }),
            legacy_digests: previous.legacy_digests,
            epochs: previous.epochs,
            ..Default::default()
        };
        if let Some(context) = context {
            let template = parse(include_bytes!("../../../assets/templates/governance.json"))?;
            let mut plan = get_section(&template, "plan")?
                .ok_or_else(|| invalid("Branch template requires a draft plan"))?;
            plan["title"] = json!(context.title);
            plan["intent"] = json!(context.intent);
            plan["todo_ids"] = json!(context.todo_ids);
            plan["updated_at"] = json!(crate::core::time::now_epoch_z());
            set_section(&mut document, "plan", plan)?;
            let trajectory = crate::core::trajectory::fresh_trajectory(
                root,
                crate::core::trajectory::TrajectoryInit {
                    run_id: format!("branch_{}", crate::core::ulid::new_ulid()),
                    task_id: (context.todo_ids.len() == 1).then(|| context.todo_ids[0].clone()),
                    intent_id: Some(format!("intent:{change_id}")),
                    original_intent: context.intent.clone(),
                    derived_intent: context.intent.clone(),
                    active_boundaries: vec!["Current claimed task and isolated work branch".into()],
                    repo_scope: context.scope.clone(),
                    destination: Some("pull request".into()),
                    current_phase: Some("intent".into()),
                    next_transitions: vec!["Refine plan and declare falsifiable checks".into()],
                    blockers: vec![],
                },
            )?;
            set_section(
                &mut document,
                "trajectory",
                serde_json::to_value(trajectory).map_err(|e| invalid(e.to_string()))?,
            )?;
        }
        prune_epochs(&mut document)?;
        save(root, &document)?;
        Ok(document)
    })
}

pub fn record_claim(
    root: &Path,
    id: &str,
    statement: &str,
    falsifier: &str,
    status: &str,
    mut proof_refs: Vec<String>,
) -> Result<GovernanceDocument, DecapodError> {
    proof_refs.sort();
    proof_refs.dedup();
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before recording claims"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before recording claims"));
        }
        // Preserve existing accountability metadata, criterion revisions, challenges,
        // and corrections so paraphrasing or re-recording a claim can never silently
        // erase an open challenge or re-admit invalidated proof (#2036).
        let mut claim = document.claims.get(id).cloned().unwrap_or_default();
        claim.statement = statement.into();
        claim.falsifier = falsifier.into();
        claim.status = status.into();
        claim.proof_refs = proof_refs;
        validate_claim(id, &claim)?;
        document.claims.insert(id.into(), claim);
        save(root, &document)?;
        Ok(document)
    })
}

/// Record a claim with explicit accepted-outcome, derived-duty, candidate-interpretation,
/// predeclared-criteria, admissible-falsifier, and evidence-producer accountability (#2036).
pub fn record_claim_accountable(
    root: &Path,
    mut input: AccountableClaimInput,
) -> Result<GovernanceDocument, DecapodError> {
    input.proof_refs.sort();
    input.proof_refs.dedup();
    input.derived_duties.sort();
    input.derived_duties.dedup();
    input.admissible_falsifiers.sort();
    input.admissible_falsifiers.dedup();
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before recording claims"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before recording claims"));
        }
        let mut claim = document.claims.get(&input.id).cloned().unwrap_or_default();
        claim.statement = input.statement;
        claim.falsifier = input.falsifier;
        claim.status = input.status;
        claim.proof_refs = input.proof_refs;
        if input.accepted_user_outcome.is_some() {
            claim.accepted_user_outcome = input.accepted_user_outcome;
        }
        if !input.derived_duties.is_empty() {
            claim.derived_duties = input.derived_duties;
        }
        if input.candidate_interpretation.is_some() {
            claim.candidate_interpretation = input.candidate_interpretation;
        }
        if !input.acceptance_criteria.is_empty() {
            claim.acceptance_criteria = input.acceptance_criteria;
            if claim.criterion_version.is_none() {
                claim.criterion_version = Some(1);
            }
        }
        if input.criterion_authority.is_some() {
            claim.criterion_authority = input.criterion_authority;
        }
        if !input.admissible_falsifiers.is_empty() {
            claim.admissible_falsifiers = input.admissible_falsifiers;
        }
        if input.evidence_producer.is_some() {
            claim.evidence_producer = input.evidence_producer;
        }
        if input.candidate_revision.is_some() {
            claim.candidate_revision = input.candidate_revision;
        }
        validate_claim(&input.id, &claim)?;
        document.claims.insert(input.id, claim);
        save(root, &document)?;
        Ok(document)
    })
}

/// Apply a versioned discovery-driven revision to a claim's acceptance criteria (#2036).
/// Rejects unauthorized agent-only rewrites of human/policy criteria, increments
/// `criterion_version`, moves all prior `proof_refs` into `invalidated_proof_refs`,
/// and downgrades `supported` claims to `open` until fresh proof is recorded.
pub fn revise_claim_criteria(
    root: &Path,
    claim_id: &str,
    updated_criteria: Vec<String>,
    authority: &str,
    impact: &str,
) -> Result<GovernanceDocument, DecapodError> {
    if updated_criteria.is_empty()
        || updated_criteria.iter().any(|c| c.trim().is_empty())
        || authority.trim().is_empty()
        || impact.trim().is_empty()
    {
        return Err(invalid(
            "INVALID_CRITERION_REVISION: criterion revision requires non-empty updated_criteria, authority, and impact",
        ));
    }
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before revising claim criteria"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before revising claim criteria"));
        }
        let claim = document
            .claims
            .get_mut(claim_id)
            .ok_or_else(|| invalid(format!("Unknown claim '{claim_id}'")))?;
        let existing_protected = matches!(
            claim.criterion_authority.as_deref(),
            Some("human_accepted" | "accepted_base_policy")
        );
        let new_protected = matches!(authority, "human_accepted" | "accepted_base_policy");
        if existing_protected && !new_protected {
            return Err(invalid(format!(
                "UNAUTHORIZED_CRITERION_REWRITE: claim '{claim_id}' criteria carry protected authority '{:?}' and cannot be rewritten under '{authority}'",
                claim.criterion_authority
            )));
        }
        let next_version = claim.criterion_version.unwrap_or(1).saturating_add(1);
        let invalidated_proof_refs = std::mem::take(&mut claim.proof_refs);
        let previous_criteria =
            std::mem::replace(&mut claim.acceptance_criteria, updated_criteria.clone());
        claim.criterion_version = Some(next_version);
        claim.criterion_authority = Some(authority.to_string());
        claim.criteria_revisions.push(ClaimCriterionRevision {
            version: next_version,
            authority: authority.to_string(),
            impact: impact.to_string(),
            previous_criteria,
            updated_criteria,
            invalidated_proof_refs,
            recorded_at: crate::core::time::now_epoch_z(),
        });
        if claim.status == "supported" {
            claim.status = "open".to_string();
        }
        validate_claim(claim_id, claim)?;
        save(root, &document)?;
        Ok(document)
    })
}

/// Open a challenge or counterexample against an active claim (#2036).
/// Invalidates current pre-challenge `proof_refs` (preserving them in the challenge's
/// `invalidated_proof_refs` history) and blocks the claim until resolved by independent
/// evidence or a recorded correction + fresh retest on an updated candidate revision.
#[allow(clippy::too_many_arguments)]
pub fn challenge_claim(
    root: &Path,
    claim_id: &str,
    challenge_id: &str,
    challenger: &str,
    independent_of_author: bool,
    reason: &str,
    counterexample_ref: Option<String>,
    challenged_candidate_revision: &str,
) -> Result<GovernanceDocument, DecapodError> {
    if challenge_id.trim().is_empty()
        || challenger.trim().is_empty()
        || reason.trim().is_empty()
        || challenged_candidate_revision.trim().is_empty()
    {
        return Err(invalid(
            "INVALID_CLAIM_CHALLENGE: challenge requires non-empty challenge_id, challenger, reason, and challenged_candidate_revision",
        ));
    }
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before challenging claims"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before challenging claims"));
        }
        let claim = document
            .claims
            .get_mut(claim_id)
            .ok_or_else(|| invalid(format!("Unknown claim '{claim_id}'")))?;
        if claim
            .challenges
            .iter()
            .any(|c| c.challenge_id == challenge_id)
        {
            return Err(invalid(format!(
                "DUPLICATE_CLAIM_CHALLENGE: challenge '{challenge_id}' already exists on claim '{claim_id}'"
            )));
        }
        let invalidated_proof_refs = std::mem::take(&mut claim.proof_refs);
        claim.challenges.push(ClaimChallenge {
            challenge_id: challenge_id.to_string(),
            challenger: challenger.to_string(),
            independent_of_author,
            reason: reason.to_string(),
            counterexample_ref,
            challenged_candidate_revision: challenged_candidate_revision.to_string(),
            challenged_criterion_version: claim.criterion_version,
            status: ClaimChallengeStatus::Open,
            invalidated_proof_refs,
            resolution_evidence_ref: None,
            resolved_by_correction_id: None,
            missing_fact: None,
        });
        claim.status = "blocked".to_string();
        validate_claim(claim_id, claim)?;
        save(root, &document)?;
        Ok(document)
    })
}

/// Resolve an open claim challenge with fresh independent reconciling/disproving evidence (#2036).
/// Critique prose or stale invalidated proof refs cannot clear the challenge.
pub fn resolve_claim_challenge_with_evidence(
    root: &Path,
    claim_id: &str,
    challenge_id: &str,
    resolution_evidence_ref: &str,
    evidence_producer: &str,
) -> Result<GovernanceDocument, DecapodError> {
    if resolution_evidence_ref.trim().is_empty() || evidence_producer.trim().is_empty() {
        return Err(invalid(
            "MISSING_INDEPENDENT_EVIDENCE: resolving a claim challenge requires non-empty resolution_evidence_ref and evidence_producer",
        ));
    }
    if matches!(
        evidence_producer.to_ascii_lowercase().as_str(),
        "critique_prose" | "author_assertion" | "model_summary"
    ) {
        return Err(invalid(
            "UNSUPPORTED_EVIDENCE_PRODUCER: critique prose or self-assertion cannot resolve a claim challenge without independent executed evidence",
        ));
    }
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before resolving claim challenges"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before resolving claim challenges"));
        }
        let claim = document
            .claims
            .get_mut(claim_id)
            .ok_or_else(|| invalid(format!("Unknown claim '{claim_id}'")))?;
        let invalidated = claim.all_invalidated_proof_refs();
        if invalidated.contains(resolution_evidence_ref) {
            return Err(invalid(format!(
                "STALE_INVALIDATED_PROOF_REF: evidence ref '{resolution_evidence_ref}' was previously invalidated and cannot resolve challenge '{challenge_id}'"
            )));
        }
        let challenge = claim
            .challenges
            .iter_mut()
            .find(|c| c.challenge_id == challenge_id)
            .ok_or_else(|| {
                invalid(format!(
                    "Unknown challenge '{challenge_id}' on claim '{claim_id}'"
                ))
            })?;
        challenge.status = ClaimChallengeStatus::ResolvedByIndependentEvidence;
        challenge.resolution_evidence_ref = Some(resolution_evidence_ref.to_string());
        if !claim
            .proof_refs
            .iter()
            .any(|r| r == resolution_evidence_ref)
        {
            claim.proof_refs.push(resolution_evidence_ref.to_string());
            claim.proof_refs.sort();
            claim.proof_refs.dedup();
        }
        claim.evidence_producer = Some(evidence_producer.to_string());
        if !claim.has_open_challenges() {
            claim.status = "supported".to_string();
        }
        validate_claim(claim_id, claim)?;
        save(root, &document)?;
        Ok(document)
    })
}

/// Record a correction on a new candidate revision plus fresh retest proof refs
/// to supersede an open challenge (#2036). Stale pre-correction proof refs or
/// unchanged candidate revisions are rejected.
#[allow(clippy::too_many_arguments)]
pub fn correct_and_retest_claim(
    root: &Path,
    claim_id: &str,
    correction_id: &str,
    addresses_challenge_id: &str,
    corrected_candidate_revision: &str,
    summary: &str,
    mut retest_proof_refs: Vec<String>,
    evidence_producer: Option<String>,
) -> Result<GovernanceDocument, DecapodError> {
    retest_proof_refs.sort();
    retest_proof_refs.dedup();
    if correction_id.trim().is_empty()
        || addresses_challenge_id.trim().is_empty()
        || corrected_candidate_revision.trim().is_empty()
        || summary.trim().is_empty()
        || retest_proof_refs.is_empty()
        || retest_proof_refs.iter().any(|r| r.trim().is_empty())
    {
        return Err(invalid(
            "INVALID_CLAIM_CORRECTION: correction requires non-empty correction_id, challenge id, corrected_candidate_revision, summary, and fresh retest_proof_refs",
        ));
    }
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before correcting claims"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before correcting claims"));
        }
        let claim = document
            .claims
            .get_mut(claim_id)
            .ok_or_else(|| invalid(format!("Unknown claim '{claim_id}'")))?;
        if claim
            .corrections
            .iter()
            .any(|c| c.correction_id == correction_id)
        {
            return Err(invalid(format!(
                "DUPLICATE_CLAIM_CORRECTION: correction '{correction_id}' already exists on claim '{claim_id}'"
            )));
        }
        let invalidated = claim.all_invalidated_proof_refs();
        if retest_proof_refs.iter().any(|r| invalidated.contains(r)) {
            return Err(invalid(format!(
                "STALE_PRE_CORRECTION_PROOF: retest_proof_refs for correction '{correction_id}' cannot reuse invalidated pre-correction proof references"
            )));
        }
        let previous_candidate_revision = {
            let challenge = claim
                .challenges
                .iter()
                .find(|c| c.challenge_id == addresses_challenge_id)
                .ok_or_else(|| {
                    invalid(format!(
                        "Unknown challenge '{addresses_challenge_id}' on claim '{claim_id}'"
                    ))
                })?;
            if challenge.challenged_candidate_revision == corrected_candidate_revision {
                return Err(invalid(format!(
                    "UNCHANGED_CANDIDATE_REVISION: correction '{correction_id}' must reference a new candidate revision distinct from challenged revision '{}'",
                    challenge.challenged_candidate_revision
                )));
            }
            challenge.challenged_candidate_revision.clone()
        };
        claim.corrections.push(ClaimCorrection {
            correction_id: correction_id.to_string(),
            addresses_challenge_id: addresses_challenge_id.to_string(),
            previous_candidate_revision,
            corrected_candidate_revision: corrected_candidate_revision.to_string(),
            summary: summary.to_string(),
            retest_proof_refs: retest_proof_refs.clone(),
            evidence_producer: evidence_producer.clone(),
        });
        if let Some(challenge) = claim
            .challenges
            .iter_mut()
            .find(|c| c.challenge_id == addresses_challenge_id)
        {
            challenge.status = ClaimChallengeStatus::SupersededByCorrectionAndRetest;
            challenge.resolved_by_correction_id = Some(correction_id.to_string());
        }
        claim.candidate_revision = Some(corrected_candidate_revision.to_string());
        claim.proof_refs = retest_proof_refs;
        if let Some(producer) = evidence_producer {
            claim.evidence_producer = Some(producer);
        }
        if !claim.has_open_challenges() {
            claim.status = "supported".to_string();
        }
        validate_claim(claim_id, claim)?;
        save(root, &document)?;
        Ok(document)
    })
}

/// Mark a claim challenge as irreducibly unresolved with the exact missing fact
/// so unknown questions are never tested away or reported as supported (#2036).
pub fn mark_claim_challenge_unresolved(
    root: &Path,
    claim_id: &str,
    challenge_id: &str,
    missing_fact: &str,
) -> Result<GovernanceDocument, DecapodError> {
    if missing_fact.trim().is_empty() {
        return Err(invalid(
            "INVALID_CLAIM_CHALLENGE: marking a challenge unresolved requires an explicit missing_fact",
        ));
    }
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before updating claim challenges"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before updating claim challenges"));
        }
        let claim = document
            .claims
            .get_mut(claim_id)
            .ok_or_else(|| invalid(format!("Unknown claim '{claim_id}'")))?;
        let challenge = claim
            .challenges
            .iter_mut()
            .find(|c| c.challenge_id == challenge_id)
            .ok_or_else(|| {
                invalid(format!(
                    "Unknown challenge '{challenge_id}' on claim '{claim_id}'"
                ))
            })?;
        challenge.status = ClaimChallengeStatus::UnresolvedMissingFact;
        challenge.missing_fact = Some(missing_fact.to_string());
        claim.status = "blocked".to_string();
        validate_claim(claim_id, claim)?;
        save(root, &document)?;
        Ok(document)
    })
}

pub fn resolve_obligation(
    root: &Path,
    id: &str,
    resolution: &str,
    mut proof_refs: Vec<String>,
) -> Result<GovernanceDocument, DecapodError> {
    if resolution.trim().is_empty()
        || proof_refs.is_empty()
        || proof_refs.iter().any(|r| r.trim().is_empty())
    {
        return Err(invalid(
            "Obligation resolution requires a substantive answer and supporting proof reference",
        ));
    }
    proof_refs.sort();
    proof_refs.dedup();
    with_lock(root, || {
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before resolving obligations"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before resolving obligations"));
        }
        if id.starts_with("history-recovery:") {
            let archived =
                immutable_archive_git(root, &["show", &format!("HEAD:{GOVERNANCE_PATH}")])
                    .ok()
                    .and_then(|text| parse(text.as_bytes()).ok());
            if archived
                .as_ref()
                .and_then(|prior| prior.baseline.unresolved.get(id))
                != document.baseline.unresolved.get(id)
                || !document.baseline.unresolved.contains_key(id)
            {
                return Err(invalid(
                    "HISTORY_RECOVERY_NOT_ARCHIVED: checkpoint and commit the present-time gap observation before resolving this obligation; no historical proof was created",
                ));
            }
        }
        let obligation = document
            .baseline
            .unresolved
            .remove(id)
            .ok_or_else(|| invalid("Unknown or already resolved obligation"))?;
        document.resolutions.insert(
            id.into(),
            ObligationResolution {
                obligation_digest: digest(&obligation)?,
                resolution: resolution.into(),
                proof_refs,
            },
        );
        prune_epochs(&mut document)?;
        save(root, &document)?;
        Ok(document)
    })
}

fn material_path(path: &str) -> bool {
    path != GOVERNANCE_PATH && !path.starts_with(".decapod/governance/")
}

/// Use Git object IDs and modes so the index and immutable commit use identical input bytes.
fn tree_material(root: &Path, revision: Option<&str>) -> Result<Value, DecapodError> {
    let args = if let Some(revision) = revision {
        vec!["ls-tree", "-rz", "--full-tree", revision]
    } else {
        vec!["ls-files", "--stage", "-z"]
    };
    let output = crate::core::entrypoint_integrity::history_git(root, &args).ok_or_else(|| {
        invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE: cannot inspect immutable material")
    })?;
    if !output.status.success() {
        return Err(invalid("Cannot inspect material Git tree"));
    }
    let mut files = BTreeMap::new();
    for entry in output.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let entry = std::str::from_utf8(entry)
            .map_err(|_| invalid("Non-UTF-8 Git path is unsupported by governance proof"))?;
        let (metadata, path) = entry
            .split_once('\t')
            .ok_or_else(|| invalid("Malformed Git tree entry"))?;
        if !material_path(path) {
            continue;
        }
        let columns: Vec<_> = metadata.split_whitespace().collect();
        if columns.len() != 3 {
            return Err(invalid("Malformed Git object metadata"));
        }
        let (mode, object) = if revision.is_some() {
            (columns[0], columns[2])
        } else {
            if columns[2] != "0" {
                return Err(invalid("Resolve index conflicts before checkpointing"));
            }
            (columns[0], columns[1])
        };
        files.insert(path.to_string(), format!("{mode}:{object}"));
    }
    serde_json::to_value(files).map_err(|e| invalid(e.to_string()))
}

pub fn material_digest(
    root: &Path,
    document: &GovernanceDocument,
    revision: Option<&str>,
) -> Result<String, DecapodError> {
    let mut material = serde_json::Map::new();
    for section in ["plan", "trajectory", "claims", "jev"] {
        material.insert(
            section.into(),
            get_section(document, section)?.unwrap_or(Value::Null),
        );
    }
    material.insert(
        "baseline".into(),
        serde_json::to_value(&document.baseline).map_err(|e| invalid(e.to_string()))?,
    );
    material.insert(
        "change".into(),
        serde_json::to_value(&document.change).map_err(|e| invalid(e.to_string()))?,
    );
    material.insert(
        "recursive_passes".into(),
        serde_json::to_value(&document.recursive_passes).map_err(|e| invalid(e.to_string()))?,
    );
    material.insert(
        "resolutions".into(),
        serde_json::to_value(&document.resolutions).map_err(|e| invalid(e.to_string()))?,
    );
    // Epoch metadata is normalized proof material, not the generated receipt.
    // Bind its content so a stable epoch reference cannot be silently retargeted.
    material.insert(
        "epochs".into(),
        serde_json::to_value(&document.epochs).map_err(|e| invalid(e.to_string()))?,
    );
    material.insert("tree".into(), tree_material(root, revision)?);
    digest(&Value::Object(material))
}

fn require_staged_material(root: &Path) -> Result<(), DecapodError> {
    let changed = git(root, &["diff", "--name-only"])?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard"])?;
    if changed.lines().chain(untracked.lines()).any(material_path) {
        return Err(invalid(
            "GOVERNANCE_UNSTAGED_MATERIAL: stage authored code/spec changes before checkpoint; stage governance.json after checkpoint",
        ));
    }
    Ok(())
}

pub fn checkpoint(
    root: &Path,
    id: &str,
    summary: &str,
    mut proof_refs: Vec<String>,
) -> Result<GovernanceDocument, DecapodError> {
    if id.trim().is_empty() || summary.trim().is_empty() {
        return Err(invalid("A checkpoint needs an ID and substantive summary"));
    }
    proof_refs.sort();
    proof_refs.dedup();
    with_lock(root, || {
        // A cooperating writer's atomic publication temporarily creates an
        // untracked sibling file. Inspect authored material only after that
        // writer releases the same lock that protects the checkpoint update.
        require_staged_material(root)?;
        let mut document =
            load(root)?.ok_or_else(|| invalid("Begin a PR before recording checkpoints"))?;
        if document.change.is_none() {
            return Err(invalid("Begin a PR before recording checkpoints"));
        }
        let checkpoint = Checkpoint {
            id: id.into(),
            summary: summary.into(),
            input_digest: material_digest(root, &document, None)?,
            proof_refs,
        };
        if let Some(existing) = document.checkpoints.iter().find(|entry| entry.id == id) {
            let mut existing_refs = existing.proof_refs.clone();
            existing_refs.sort();
            existing_refs.dedup();
            if existing.summary == checkpoint.summary
                && existing.input_digest == checkpoint.input_digest
                && existing_refs == checkpoint.proof_refs
            {
                return Ok(document);
            }
            return Err(invalid(format!(
                "GOVERNANCE_CHECKPOINT_ID_CONFLICT: checkpoint '{id}' already binds different material, summary, or proof references; preserve it and record the current work with a new ID"
            )));
        }
        document.checkpoints.push(checkpoint);
        save(root, &document)?;
        Ok(document)
    })
}

/// Record present observation of unprovable source history in a fresh workstream.
/// This is custody of a gap, never a waiver or a retrospective checkpoint.
pub(crate) fn record_history_recovery(
    root: &Path,
    source_ref: &str,
    reason: &str,
    actor: &str,
) -> Result<GovernanceDocument, DecapodError> {
    if source_ref.trim().is_empty()
        || source_ref.len() > 1024
        || source_ref.starts_with('-')
        || reason.trim().is_empty()
        || reason.len() > 4096
        || actor.trim().is_empty()
        || actor == "unknown"
    {
        return Err(invalid(
            "HISTORY_RECOVERY_CONTEXT_REQUIRED: established actor and bounded substantive reason required",
        ));
    }
    with_lock(root, || {
        let mut document = load(root)?.ok_or_else(|| {
            invalid(
                "HISTORY_RECOVERY_WORKSPACE_REQUIRED: establish the fresh task and workspace first",
            )
        })?;
        let change = document
            .change
            .as_ref()
            .ok_or_else(|| invalid("GOVERNANCE_PR_IDENTITY_MISSING"))?;
        let current_head =
            immutable_archive_git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        let source = immutable_archive_git(
            root,
            &["rev-parse", "--verify", &format!("{source_ref}^{{commit}}")],
        )?;
        let source_text =
            immutable_archive_git(root, &["show", &format!("{source}:{GOVERNANCE_PATH}")])?;
        let source_document = parse(source_text.as_bytes())?;
        let source_change = source_document
            .change
            .as_ref()
            .ok_or_else(|| invalid("GOVERNANCE_PR_IDENTITY_MISSING: recovery source"))?;
        if source_change.id == change.id
            || normalized_base_label(&source_change.target_base)
                != normalized_base_label(&change.target_base)
        {
            return Err(invalid(
                "HISTORY_RECOVERY_IDENTITY_CONFLICT: recovery requires a distinct workstream against the same accepted target",
            ));
        }
        let source_base = crate::core::entrypoint_integrity::history_git(
            root,
            &[
                "merge-base",
                "--is-ancestor",
                &source_change.base_commit,
                &change.base_commit,
            ],
        )
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
        if !source_base.status.success() {
            return Err(invalid(
                "HISTORY_RECOVERY_SOURCE_BASE_UNACCEPTED: the source workstream must start from actual accepted ancestry",
            ));
        }
        let accepted_source = crate::core::entrypoint_integrity::history_git(
            root,
            &["merge-base", "--is-ancestor", &source, &change.base_commit],
        )
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
        match accepted_source.status.code() {
            Some(1) => (),
            Some(0) => {
                return Err(invalid(
                    "HISTORY_RECOVERY_SOURCE_ALREADY_ACCEPTED: this source is already in the accepted baseline; no unaccepted history is being reconstructed",
                ));
            }
            _ => return Err(invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE")),
        }
        let report = inspect_checkpoint_history(
            root,
            &source_change.base_commit,
            &source,
            Some(&source_change.target_base),
        )?;
        if report.history_proven
            || report
                .findings
                .iter()
                .any(|finding| finding.disposition == HistoryDisposition::Unavailable)
        {
            return Err(invalid(
                "HISTORY_RECOVERY_NOT_APPLICABLE: source must have observed historical evidence gaps, not valid or unavailable proof",
            ));
        }
        let id = format!("history-recovery:{source}");
        let source_tree =
            immutable_archive_git(root, &["rev-parse", &format!("{source}^{{tree}}")])?;
        let exception_judgment = historical_exception::evaluate_observation_exception(
            root,
            &change.base_commit,
            &source,
            &source_tree,
            &change.base_commit,
        );
        let recovery_disposition = if exception_judgment.exception_authorized
            && exception_judgment.policy_permits_exceptional_admission
        {
            "exceptional_admission_authorized"
        } else {
            "reauthor_and_obtain_fresh_proof"
        };
        let observation = json!({
            "schema":"decapod.history-recovery.v1",
            "source_commit":source,
            "source_tree":source_tree,
            "source_governance_blob":immutable_archive_git(root, &["rev-parse", &format!("{source}:{GOVERNANCE_PATH}")])?,
            "destination_change":change.id,
            "destination_base":change.base_commit,
            "actor":actor,
            "authority": if exception_judgment.exception_authorized {
                "offline_ed25519_historical_exception"
            } else {
                "current_task_custody_only"
            },
            "reason":reason.trim(),
            "history_proven":false,
            "historical_proof":"not_proven",
            "exception_authorized":exception_judgment.exception_authorized,
            "policy_permits_exceptional_admission":exception_judgment.policy_permits_exceptional_admission,
            "exception_identity_assurance":exception_judgment.identity_assurance,
            "recovery":recovery_disposition,
            "assessment":report,
        });
        if let Some(prior) = document.baseline.unresolved.get(&id) {
            if prior == &observation {
                return Ok(document);
            }
            return Err(invalid(
                "HISTORY_RECOVERY_CONFLICT: prior observation binds different context; it was preserved",
            ));
        }
        if document.resolutions.contains_key(&id) {
            return Err(invalid(
                "HISTORY_RECOVERY_ALREADY_RECORDED: preserve the archived observation and its resolution",
            ));
        }
        if current_head != change.base_commit {
            return Err(invalid(
                "HISTORY_RECOVERY_FRESH_BASE_REQUIRED: preserve the failed branch and create a fresh claimed workspace from the accepted target; this command does not reset or rewrite history",
            ));
        }
        document.baseline.unresolved.insert(id, observation);
        save(root, &document)?;
        Ok(document)
    })
}

fn normalized_base_label(reference: &str) -> &str {
    reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("refs/remotes/origin/"))
        .or_else(|| reference.strip_prefix("origin/"))
        .unwrap_or(reference)
}

fn verify_base_binding(
    root: &Path,
    document: &GovernanceDocument,
    base_ref: &str,
    head_ref: &str,
    target_base: Option<&str>,
) -> Result<(), DecapodError> {
    let change = document
        .change
        .as_ref()
        .ok_or_else(|| invalid("GOVERNANCE_PR_IDENTITY_MISSING"))?;
    if let Some(target) = target_base
        && normalized_base_label(&change.target_base) != normalized_base_label(target)
    {
        return Err(invalid(
            "GOVERNANCE_PR_TARGET_MISMATCH: document target differs from captured publication base",
        ));
    }
    for descendant in [base_ref, head_ref] {
        let status = crate::core::entrypoint_integrity::history_git(
            root,
            &[
                "merge-base",
                "--is-ancestor",
                &change.base_commit,
                descendant,
            ],
        )
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?
        .status;
        if !status.success() {
            return Err(invalid(
                "GOVERNANCE_PR_BASE_MISMATCH: recorded base must be an ancestor of the verified base and head",
            ));
        }
    }
    if document.baseline.accepted_commit.as_deref() != Some(&change.base_commit) {
        return Err(invalid("Governance accepted baseline and PR base differ"));
    }
    if let Ok(content) = git(root, &["show", &format!("{base_ref}:{GOVERNANCE_PATH}")]) {
        let baseline = parse(content.as_bytes())?;
        // A continuing branch may inherit the accepted change label.
        // Provenance, not a globally unique label, establishes the boundary.
        if let Some(prior) = baseline.change.as_ref()
            && prior.id == change.id
            && (prior.base_commit != change.base_commit
                || normalized_base_label(&prior.target_base)
                    != normalized_base_label(&change.target_base))
        {
            return Err(invalid(
                "GOVERNANCE_ACCEPTED_IDENTITY_CONFLICT: inherited change provenance differs from accepted base",
            ));
        }
    }
    Ok(())
}

/// Admit current publication material on a branch that inherits its accepted
/// change label, without claiming historical checkpoint proof it does not have.
///
/// The exact accepted base and candidate head remain bound by immutable Git,
/// current spec reviews and the independent validation/CI graph. The accepted
/// checkpoint catalog may be extended but cannot be erased or rewritten.
/// New workstreams still require strict per-commit checkpoints.
pub fn verify_pr_continuation_for_target(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
    target_base: &str,
) -> Result<(), DecapodError> {
    let base = git(
        root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )?;
    let head = git(
        root,
        &["rev-parse", "--verify", &format!("{head_ref}^{{commit}}")],
    )?;
    if base == head {
        return Err(invalid(
            "GOVERNANCE_EMPTY_CHANGE: no candidate delta against accepted base",
        ));
    }
    let ancestor = crate::core::entrypoint_integrity::history_git(
        root,
        &["merge-base", "--is-ancestor", &base, &head],
    )
    .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
    if !ancestor.status.success() {
        return Err(invalid(
            "GOVERNANCE_PR_BASE_MISMATCH: accepted base is not an ancestor",
        ));
    }
    let base_doc = git(root, &["show", &format!("{base}:{GOVERNANCE_PATH}")])
        .ok()
        .map(|bytes| parse(bytes.as_bytes()))
        .transpose()?;
    let head_doc = parse(git(root, &["show", &format!("{head}:{GOVERNANCE_PATH}")])?.as_bytes())?;
    verify_base_binding(root, &head_doc, &base, &head, Some(target_base))?;
    if let (Some(accepted), Some(current)) = (
        base_doc.as_ref().and_then(|doc| doc.change.as_ref()),
        head_doc.change.as_ref(),
    ) && accepted.id == current.id
    {
        let prior = base_doc
            .as_ref()
            .ok_or_else(|| invalid("GOVERNANCE_ACCEPTED_BASE_MISSING"))?;
        if prior.checkpoints.len() > head_doc.checkpoints.len()
            || prior
                .checkpoints
                .iter()
                .zip(&head_doc.checkpoints)
                .any(|(a, b)| {
                    a.id != b.id
                        || a.input_digest != b.input_digest
                        || a.summary != b.summary
                        || a.proof_refs != b.proof_refs
                })
        {
            return Err(invalid(
                "GOVERNANCE_ACCEPTED_CHECKPOINT_CHANGED: accepted checkpoint evidence must remain immutable",
            ));
        }
        if serde_json::to_value(&prior.baseline).map_err(|e| invalid(e.to_string()))?
            != serde_json::to_value(&head_doc.baseline).map_err(|e| invalid(e.to_string()))?
        {
            return Err(invalid(
                "GOVERNANCE_ACCEPTED_BASELINE_CHANGED: accepted policy and unresolved obligations must be preserved",
            ));
        }
        return Ok(());
    }
    verify_pr_checkpoints_inner(root, &base, &head, Some(target_base))
}

pub fn verify_pr_checkpoints_for_target(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
    target_base: &str,
) -> Result<(), DecapodError> {
    verify_pr_checkpoints_inner(root, base_ref, head_ref, Some(target_base))
}

pub fn verify_pr_checkpoints(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<(), DecapodError> {
    let named = if base_ref.bytes().all(|b| b.is_ascii_hexdigit()) {
        None
    } else {
        Some(base_ref)
    };
    verify_pr_checkpoints_inner(root, base_ref, head_ref, named)
}

pub fn verify_staged_checkpoint(root: &Path) -> Result<(), DecapodError> {
    require_staged_material(root)?;
    let content = git(root, &["show", &format!(":{GOVERNANCE_PATH}")]).map_err(|_| {
        invalid("GOVERNANCE_CHECKPOINT_MISSING: stage governance.json after recording a checkpoint")
    })?;
    let document = parse(content.as_bytes())?;
    let change = document
        .change
        .as_ref()
        .ok_or_else(|| invalid("GOVERNANCE_PR_IDENTITY_MISSING"))?;
    let previous = git(root, &["show", &format!("HEAD:{GOVERNANCE_PATH}")])
        .ok()
        .map(|text| parse(text.as_bytes()))
        .transpose()?;
    let mut previous_ids = BTreeSet::new();
    if let Some(previous) = previous.filter(|prior| {
        prior
            .change
            .as_ref()
            .is_some_and(|prior| prior.id == change.id)
    }) {
        for old in previous.checkpoints {
            previous_ids.insert(old.id.clone());
            if !document.checkpoints.iter().any(|entry| {
                entry.id == old.id
                    && entry.input_digest == old.input_digest
                    && entry.summary == old.summary
                    && entry.proof_refs == old.proof_refs
            }) {
                return Err(invalid(
                    "GOVERNANCE_CHECKPOINT_HISTORY_CHANGED: restore prior checkpoints before committing",
                ));
            }
        }
    }
    let expected = material_digest(root, &document, None)?;
    if !document
        .checkpoints
        .iter()
        .any(|entry| entry.input_digest == expected && !previous_ids.contains(&entry.id))
    {
        return Err(invalid(
            "GOVERNANCE_CHECKPOINT_MISSING: run govern artifacts checkpoint with a new ID after staging material, then stage governance.json; no commit was created",
        ));
    }
    Ok(())
}

#[path = "governance_document/checkpoint_history.rs"]
pub mod checkpoint_history;
pub(crate) use checkpoint_history::observed_edit_checkpoints;
pub use checkpoint_history::{
    CheckpointHistoryReport, GovernanceHistoryNode, GovernanceHistoryReplayReport,
    GovernanceHistoryRevisionStatus, HistoryDisposition, HistoryFinding, HistoryObligation,
    ParsedCommitCheckpointTrailer, checkpoint_trailer, inspect_checkpoint_history,
    parse_commit_checkpoint_trailers, replay_governance_history,
};
#[path = "governance_document/merge_reconcile.rs"]
pub mod merge_reconcile;
pub(crate) use merge_reconcile::preview_reconcile_merge;
pub use merge_reconcile::{
    ConsolidateWorkstreamsRequest, ReconcileMergeOptions, ReconcileMergeOutcome, reconcile_merge,
    reconcile_merge_with_options,
};

#[path = "governance_document/scope_reconciliation.rs"]
mod scope_reconciliation;
pub use scope_reconciliation::{ScopeReconciliationReport, reconcile_scope_projections};

#[path = "governance_document/historical_exception.rs"]
pub mod historical_exception;
pub use historical_exception::{
    AuthorizedHistoricalException, HistoricalExceptionContext, HistoricalExceptionDecision,
    HistoricalExceptionPublicationJudgment, HistoricalExceptionSigners,
    verify_historical_exceptions,
};

#[path = "governance_document/semantic_integrity.rs"]
pub mod semantic_integrity;
pub use semantic_integrity::{
    SemanticIntegrityFinding, SemanticIntegrityReport, detect_governance_theater_diff,
    validate_semantic_governance_integrity, validate_semantic_governance_json,
};

fn verify_pr_checkpoints_inner(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
    target_base: Option<&str>,
) -> Result<(), DecapodError> {
    inspect_checkpoint_history(root, base_ref, head_ref, target_base)?.require_proven()
}

#[cfg(test)]
#[path = "../../../tests/unit/core/governance_document_tests.rs"]
mod tests;
