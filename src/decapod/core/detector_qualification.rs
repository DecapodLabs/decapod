//! Reusable required-detector qualification, observed-coverage accounting, and
//! privacy-safe review-finding / rejected-hypothesis tracking (`#2147`).
//!
//! A clean validation or audit result is meaningful only when the relevant
//! observation mechanism actually executed, inspected its required scope, and
//! was qualified to detect the condition it claims to check.
//!
//! Design invariants:
//! - Deterministic detector evidence (`EvidenceClass::DeterministicDetector`) is
//!   kept strictly separate from advisory model review (`EvidenceClass::AdvisoryModelReview`).
//! - Checked, unchecked, excluded, and unknown scope remain explicit and distinct.
//! - A genuinely empty applicable subject or explicitly authorized exclusion is
//!   distinct from an omitted required check, misconfigured root, skipped material
//!   scope, unexpectedly empty scan, failed control, or interrupted execution.
//! - Qualification reuses cached receipts ONLY when `(detector_id, detector_version,
//!   ruleset_digest, coverage_mode_digest, binary_version)` match exactly.
//! - Candidate or detector-applicability changes withdraw stale acceptance;
//!   unchanged valid evidence remains usable.
//! - Public receipts, logs, and notes never echo raw secret values or private
//!   deny-list literals.

use crate::core::fs_permissions;
use crate::core::readiness_evidence::MaterialIdentity;
use crate::core::validation_runtime::Blocker;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DETECTOR_QUALIFICATION_SCHEMA: &str = "decapod.detector-qualification.v1";
pub const DETECTOR_QUALIFICATION_SCHEMA_VERSION: &str = "1.0.0";
pub const DEFAULT_QUALIFICATION_CACHE_REL_PATH: &str =
    ".decapod/data/detector-qualification-cache.json";
const MAX_CACHE_BYTES: usize = 256 * 1024;
const MAX_CACHE_ENTRIES: usize = 128;
const MAX_SCOPE_NOTES: usize = 256;
const MAX_NOTE_BYTES: usize = 512;

/// Separates deterministic detector observations from advisory model review.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceClass {
    DeterministicDetector,
    AdvisoryModelReview,
}

/// Exact candidate identity bound to a detector evidence record.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CandidateBinding {
    pub repository: String,
    pub base_revision: String,
    pub head_revision: String,
    pub tree_digest: String,
    pub configuration_digest: String,
}

impl CandidateBinding {
    pub fn from_material_identity(identity: &MaterialIdentity) -> Self {
        Self {
            repository: identity.repository.clone(),
            base_revision: identity.accepted_base_revision.clone(),
            head_revision: identity.head_revision.clone(),
            tree_digest: identity.tree_digest.clone(),
            configuration_digest: identity.configuration_digest.clone(),
        }
    }

    pub fn digest(&self) -> String {
        let payload = format!(
            "repo={}\nbase={}\nhead={}\ntree={}\ncfg={}",
            self.repository,
            self.base_revision,
            self.head_revision,
            self.tree_digest,
            self.configuration_digest
        );
        sha256_prefixed(payload.as_bytes())
    }
}

/// Distinct scope observation buckets required by `#2147`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScopeBucket {
    Checked,
    Unchecked,
    Excluded,
    Unknown,
}

/// Privacy-safe note describing an excluded, unchecked, or unknown unit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeUnitNote {
    pub unit_id: String,
    pub bucket: ScopeBucket,
    pub reason_code: String,
    pub detail: String,
}

impl ScopeUnitNote {
    pub fn new(
        unit_id: impl Into<String>,
        bucket: ScopeBucket,
        reason_code: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            unit_id: sanitize_public_text(&unit_id.into()),
            bucket,
            reason_code: sanitize_public_text(&reason_code.into()),
            detail: sanitize_public_text(&detail.into()),
        }
    }
}

/// Explicit accounting of declared subject vs observed/unchecked/excluded/unknown scope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeAccounting {
    pub declared_subject: String,
    pub declared_unit_count: usize,
    pub observed_unit_count: usize,
    pub observed_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked_units: Vec<ScopeUnitNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_units: Vec<ScopeUnitNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown_units: Vec<ScopeUnitNote>,
    pub genuinely_empty_subject: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_subject_reason: Option<String>,
    pub bounded_coverage_note: String,
}

impl ScopeAccounting {
    pub fn new(declared_subject: impl Into<String>, declared_unit_count: usize) -> Self {
        Self {
            declared_subject: sanitize_public_text(&declared_subject.into()),
            declared_unit_count,
            observed_unit_count: 0,
            observed_bytes: 0,
            unchecked_units: Vec::new(),
            excluded_units: Vec::new(),
            unknown_units: Vec::new(),
            genuinely_empty_subject: false,
            empty_subject_reason: None,
            bounded_coverage_note:
                "Bounded to declared applicable scope only; does not establish absolute absence of defects."
                    .to_string(),
        }
    }

    pub fn push_unchecked(
        &mut self,
        unit_id: impl Into<String>,
        reason_code: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.unchecked_units.len() < MAX_SCOPE_NOTES {
            self.unchecked_units.push(ScopeUnitNote::new(
                unit_id,
                ScopeBucket::Unchecked,
                reason_code,
                detail,
            ));
        }
    }

    pub fn push_excluded(
        &mut self,
        unit_id: impl Into<String>,
        reason_code: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.excluded_units.len() < MAX_SCOPE_NOTES {
            self.excluded_units.push(ScopeUnitNote::new(
                unit_id,
                ScopeBucket::Excluded,
                reason_code,
                detail,
            ));
        }
    }

    pub fn push_unknown(
        &mut self,
        unit_id: impl Into<String>,
        reason_code: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.unknown_units.len() < MAX_SCOPE_NOTES {
            self.unknown_units.push(ScopeUnitNote::new(
                unit_id,
                ScopeBucket::Unknown,
                reason_code,
                detail,
            ));
        }
    }

    pub fn has_incomplete_or_unknown(&self) -> bool {
        !self.unchecked_units.is_empty() || !self.unknown_units.is_empty()
    }
}

/// Deterministic outcome of executing an applicable detector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DetectorExecutionOutcome {
    Clean,
    ViolationDetected {
        finding_count: usize,
        summary: String,
    },
    UnexpectedlyEmpty {
        reason: String,
    },
    IncompleteScope {
        skipped_count: usize,
        reason: String,
    },
    QualificationFailed {
        reason: String,
    },
    Interrupted {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
    NotApplicable {
        reason: String,
    },
}

/// Exact applicability key governing qualification reuse.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct QualificationKey {
    pub detector_id: String,
    pub detector_version: String,
    pub ruleset_digest: String,
    pub coverage_mode_digest: String,
    pub binary_version: String,
}

impl QualificationKey {
    pub fn new(
        detector_id: impl Into<String>,
        detector_version: impl Into<String>,
        ruleset_digest: impl Into<String>,
        coverage_mode_digest: impl Into<String>,
    ) -> Self {
        Self {
            detector_id: detector_id.into(),
            detector_version: detector_version.into(),
            ruleset_digest: ruleset_digest.into(),
            coverage_mode_digest: coverage_mode_digest.into(),
            binary_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    pub fn digest(&self) -> String {
        let canonical = format!(
            "detector_id={}\ndetector_version={}\nruleset_digest={}\ncoverage_mode_digest={}\nbinary_version={}",
            self.detector_id,
            self.detector_version,
            self.ruleset_digest,
            self.coverage_mode_digest,
            self.binary_version,
        );
        sha256_prefixed(canonical.as_bytes())
    }
}

/// Observed results of running the real detector traversal/matching path on
/// disposable synthetic positive (known-bad) and clean controls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlRunResult {
    pub positive_control_detected: bool,
    pub clean_control_clean: bool,
    pub positive_control_observed_units: usize,
    pub clean_control_observed_units: usize,
    pub control_summary: String,
}

impl ControlRunResult {
    pub fn passed(&self) -> bool {
        self.positive_control_detected
            && self.clean_control_clean
            && self.positive_control_observed_units > 0
            && self.clean_control_observed_units > 0
    }
}

/// Durable, privacy-safe receipt proving a detector passed synthetic known-bad
/// positive and clean controls under exact version/ruleset/coverage conditions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QualificationControlReceipt {
    pub key: QualificationKey,
    pub qualification_digest: String,
    pub positive_control_detected: bool,
    pub clean_control_clean: bool,
    pub positive_control_observed_units: usize,
    pub clean_control_observed_units: usize,
    pub reused_from_cache: bool,
    pub qualified_at_epoch_s: u64,
    pub control_summary: String,
}

impl QualificationControlReceipt {
    pub fn from_run(key: QualificationKey, run: ControlRunResult) -> Self {
        let qualification_digest = key.digest();
        Self {
            key,
            qualification_digest,
            positive_control_detected: run.positive_control_detected,
            clean_control_clean: run.clean_control_clean,
            positive_control_observed_units: run.positive_control_observed_units,
            clean_control_observed_units: run.clean_control_observed_units,
            reused_from_cache: false,
            qualified_at_epoch_s: now_epoch_s(),
            control_summary: sanitize_public_text(&run.control_summary),
        }
    }

    pub fn is_valid_for(&self, expected: &QualificationKey) -> bool {
        self.key == *expected
            && self.qualification_digest == expected.digest()
            && self.positive_control_detected
            && self.clean_control_clean
            && self.positive_control_observed_units > 0
            && self.clean_control_observed_units > 0
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct QualificationCacheFile {
    schema: String,
    schema_version: String,
    entries: BTreeMap<String, QualificationControlReceipt>,
}

/// Qualify a detector using its real traversal/matching path on disposable
/// synthetic positive and clean controls, reusing a verified cached receipt
/// only when `key` (detector_id, version, ruleset, coverage mode, binary) matches.
pub fn qualify_or_reuse<F>(
    cache_path: Option<&Path>,
    key: &QualificationKey,
    run_controls: F,
) -> Result<QualificationControlReceipt, String>
where
    F: FnOnce() -> Result<ControlRunResult, String>,
{
    let digest = key.digest();
    if let Some(path) = cache_path
        && let Some(mut cached) = read_cache_entry(path, &digest)
        && cached.is_valid_for(key)
    {
        cached.reused_from_cache = true;
        return Ok(cached);
    }

    let run = run_controls()?;
    let receipt = QualificationControlReceipt::from_run(key.clone(), run);
    if receipt.is_valid_for(key)
        && let Some(path) = cache_path
    {
        let _ = write_cache_entry(path, &digest, &receipt);
    }
    Ok(receipt)
}

pub fn default_cache_path(repo_root: &Path) -> PathBuf {
    let governance_root = crate::core::store::find_governance_root(repo_root);
    governance_root.join(DEFAULT_QUALIFICATION_CACHE_REL_PATH)
}

const DETECTOR_CACHE_META_NS: &str = "detector_qualification";
const DETECTOR_CACHE_META_KEY: &str = "cache";

fn sidecar_store_root_for_cache_path(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    if parent.file_name().and_then(|s| s.to_str()) == Some("data")
        && parent
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            == Some(".decapod")
        && crate::core::state_runtime::is_state_store_root(parent)
    {
        return Some(parent.to_path_buf());
    }
    None
}

fn read_cache_entry(path: &Path, digest: &str) -> Option<QualificationControlReceipt> {
    if let Some(store_root) = sidecar_store_root_for_cache_path(path) {
        let db_path = crate::core::state_runtime::witness_db_path_for_store(&store_root);
        let ws =
            crate::core::witness_store::HostWitnessStore::open_isolated_if_exists(&db_path)
                .ok()??;
        let raw = ws
            .read_host_meta(DETECTOR_CACHE_META_NS, DETECTOR_CACHE_META_KEY)
            .ok()??;
        if raw.len() > MAX_CACHE_BYTES {
            return None;
        }
        let parsed: QualificationCacheFile = serde_json::from_str(&raw).ok()?;
        if parsed.schema != DETECTOR_QUALIFICATION_SCHEMA
            || parsed.schema_version != DETECTOR_QUALIFICATION_SCHEMA_VERSION
        {
            return None;
        }
        return parsed.entries.get(digest).cloned();
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_CACHE_BYTES as u64 {
        return None;
    }
    let file = fs_permissions::open_private_file(path, OpenOptions::new().read(true)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_CACHE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CACHE_BYTES {
        return None;
    }
    let parsed: QualificationCacheFile = serde_json::from_slice(&bytes).ok()?;
    if parsed.schema != DETECTOR_QUALIFICATION_SCHEMA
        || parsed.schema_version != DETECTOR_QUALIFICATION_SCHEMA_VERSION
    {
        return None;
    }
    parsed.entries.get(digest).cloned()
}

fn write_cache_entry(
    path: &Path,
    digest: &str,
    receipt: &QualificationControlReceipt,
) -> std::io::Result<()> {
    if let Some(store_root) = sidecar_store_root_for_cache_path(path) {
        let ws = crate::core::witness_store::HostWitnessStore::open_for_store(&store_root)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let mut cache = ws
            .read_host_meta(DETECTOR_CACHE_META_NS, DETECTOR_CACHE_META_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<QualificationCacheFile>(&raw).ok())
            .unwrap_or_default();
        cache.schema = DETECTOR_QUALIFICATION_SCHEMA.to_string();
        cache.schema_version = DETECTOR_QUALIFICATION_SCHEMA_VERSION.to_string();
        let mut stored = receipt.clone();
        stored.reused_from_cache = false;
        cache.entries.insert(digest.to_string(), stored);
        while cache.entries.len() > MAX_CACHE_ENTRIES {
            if let Some(oldest_key) = cache.entries.keys().next().cloned() {
                cache.entries.remove(&oldest_key);
            } else {
                break;
            }
        }
        let encoded = serde_json::to_string(&cache).map_err(std::io::Error::other)?;
        if encoded.len() > MAX_CACHE_BYTES {
            return Ok(());
        }
        ws.write_host_meta(DETECTOR_CACHE_META_NS, DETECTOR_CACHE_META_KEY, &encoded)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        return Ok(());
    }
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    fs_permissions::ensure_private_dir(parent)?;
    let mut cache = if path.is_file() {
        let file = fs_permissions::open_private_file(path, OpenOptions::new().read(true))?;
        let mut bytes = Vec::new();
        file.take(MAX_CACHE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        serde_json::from_slice::<QualificationCacheFile>(&bytes).unwrap_or_default()
    } else {
        QualificationCacheFile::default()
    };
    cache.schema = DETECTOR_QUALIFICATION_SCHEMA.to_string();
    cache.schema_version = DETECTOR_QUALIFICATION_SCHEMA_VERSION.to_string();
    let mut stored = receipt.clone();
    stored.reused_from_cache = false;
    cache.entries.insert(digest.to_string(), stored);
    while cache.entries.len() > MAX_CACHE_ENTRIES {
        if let Some(oldest_key) = cache.entries.keys().next().cloned() {
            cache.entries.remove(&oldest_key);
        } else {
            break;
        }
    }
    let encoded = serde_json::to_vec_pretty(&cache).map_err(std::io::Error::other)?;
    if encoded.len() > MAX_CACHE_BYTES {
        return Ok(());
    }
    let tmp_path = parent.join(format!(
        ".detector-qualification-cache.{}.{}.tmp",
        std::process::id(),
        now_epoch_s()
    ));
    let mut tmp = fs_permissions::open_private_file(
        &tmp_path,
        OpenOptions::new().create_new(true).write(true),
    )?;
    tmp.write_all(&encoded)?;
    tmp.sync_all()?;
    drop(tmp);
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Reasons why previously recorded detector evidence is withdrawn/stale.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum DetectorStalenessReason {
    CandidateChanged {
        field: String,
        recorded: String,
        current: String,
    },
    DetectorVersionChanged {
        recorded: String,
        current: String,
    },
    RulesetChanged {
        recorded: String,
        current: String,
    },
    EvidenceClassNotDeterministic,
    OutcomeDoesNotPermitCleanReadiness,
}

/// Candidate-bound evidence record for a single detector execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectorEvidenceRecord {
    pub schema: String,
    pub schema_version: String,
    pub evidence_class: EvidenceClass,
    pub detector_id: String,
    pub detector_version: String,
    pub ruleset_digest: String,
    pub coverage_mode_digest: String,
    pub required: bool,
    pub safety_critical: bool,
    pub candidate_binding: CandidateBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification: Option<QualificationControlReceipt>,
    pub scope: ScopeAccounting,
    pub outcome: DetectorExecutionOutcome,
    pub permits_clean_readiness: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
}

/// Inputs required to construct and evaluate a canonical `DetectorEvidenceRecord`.
#[derive(Debug, Clone)]
pub struct DetectorEvaluationInput {
    pub detector_id: String,
    pub detector_version: String,
    pub ruleset_digest: String,
    pub coverage_mode_digest: String,
    pub required: bool,
    pub safety_critical: bool,
    pub candidate_binding: CandidateBinding,
    pub qualification: Option<QualificationControlReceipt>,
    pub scope: ScopeAccounting,
    pub raw_outcome: DetectorExecutionOutcome,
}

impl DetectorEvidenceRecord {
    /// Enforce all `#2147` assurance invariants on a detector run so that a
    /// false-clean output (failed controls, skipped/unknown scope, unexpectedly
    /// empty inspection, interruption, or unverified omission) can NEVER set
    /// `permits_clean_readiness = true`.
    pub fn evaluate(input: DetectorEvaluationInput) -> Self {
        let mut blockers = Vec::new();
        let expected_key = QualificationKey::new(
            input.detector_id.clone(),
            input.detector_version.clone(),
            input.ruleset_digest.clone(),
            input.coverage_mode_digest.clone(),
        );

        let mut effective_outcome = input.raw_outcome;

        // 1. Qualification gate for required safety-critical detectors (unless genuinely NotApplicable).
        if input.required
            && input.safety_critical
            && !matches!(
                effective_outcome,
                DetectorExecutionOutcome::NotApplicable { .. }
                    | DetectorExecutionOutcome::Interrupted { .. }
                    | DetectorExecutionOutcome::Unavailable { .. }
            )
        {
            match input.qualification.as_ref() {
                None => {
                    let reason = format!(
                        "required safety-critical detector '{}' has no qualification control receipt",
                        input.detector_id
                    );
                    blockers.push(format!("DETECTOR_QUALIFICATION_FAILED: {reason}"));
                    effective_outcome = DetectorExecutionOutcome::QualificationFailed { reason };
                }
                Some(receipt) if !receipt.is_valid_for(&expected_key) => {
                    let reason = format!(
                        "detector '{}' failed positive/clean control qualification or mismatched applicability key (positive_detected={}, clean_clean={}, pos_units={}, clean_units={})",
                        input.detector_id,
                        receipt.positive_control_detected,
                        receipt.clean_control_clean,
                        receipt.positive_control_observed_units,
                        receipt.clean_control_observed_units,
                    );
                    blockers.push(format!("DETECTOR_QUALIFICATION_FAILED: {reason}"));
                    effective_outcome = DetectorExecutionOutcome::QualificationFailed { reason };
                }
                Some(_) => {}
            }
        }

        // 2. Scope completeness and unexpectedly-empty checks.
        if matches!(effective_outcome, DetectorExecutionOutcome::Clean) {
            if input.scope.has_incomplete_or_unknown() {
                let skipped_count =
                    input.scope.unchecked_units.len() + input.scope.unknown_units.len();
                let first_reason = input
                    .scope
                    .unchecked_units
                    .first()
                    .or_else(|| input.scope.unknown_units.first())
                    .map(|n| format!("{}: {}", n.reason_code, n.detail))
                    .unwrap_or_else(|| "material scope unchecked or unknown".to_string());
                let reason = format!(
                    "detector '{}' skipped or left unknown {skipped_count} unit(s): {first_reason}",
                    input.detector_id
                );
                blockers.push(format!("DETECTOR_INCOMPLETE_SCOPE: {reason}"));
                effective_outcome = DetectorExecutionOutcome::IncompleteScope {
                    skipped_count,
                    reason,
                };
            } else if input.scope.observed_unit_count == 0 && !input.scope.genuinely_empty_subject {
                let reason = format!(
                    "detector '{}' inspected 0 units against non-empty declared subject '{}' (declared_units={})",
                    input.detector_id,
                    input.scope.declared_subject,
                    input.scope.declared_unit_count
                );
                blockers.push(format!("DETECTOR_UNEXPECTEDLY_EMPTY: {reason}"));
                effective_outcome = DetectorExecutionOutcome::UnexpectedlyEmpty { reason };
            }
        } else if matches!(
            effective_outcome,
            DetectorExecutionOutcome::NotApplicable { .. }
        ) && !input.scope.genuinely_empty_subject
        {
            let reason = format!(
                "detector '{}' reported not_applicable without proving a genuinely empty subject",
                input.detector_id
            );
            blockers.push(format!("DETECTOR_UNEXPECTEDLY_EMPTY: {reason}"));
            effective_outcome = DetectorExecutionOutcome::UnexpectedlyEmpty { reason };
        }

        // 3. Map non-clean outcomes to actionable blockers.
        let permits_clean_readiness = match &effective_outcome {
            DetectorExecutionOutcome::Clean => blockers.is_empty(),
            DetectorExecutionOutcome::NotApplicable { .. } => {
                input.scope.genuinely_empty_subject
                    && input
                        .scope
                        .empty_subject_reason
                        .as_deref()
                        .is_some_and(|r| !r.trim().is_empty())
                    && blockers.is_empty()
            }
            DetectorExecutionOutcome::ViolationDetected {
                finding_count,
                summary,
            } => {
                if input.required {
                    blockers.push(format!(
                        "DETECTOR_VIOLATION_DETECTED: '{}' found {finding_count} violation(s): {}",
                        input.detector_id,
                        sanitize_public_text(summary)
                    ));
                }
                !input.required
            }
            DetectorExecutionOutcome::UnexpectedlyEmpty { reason } => {
                if input.required && blockers.is_empty() {
                    blockers.push(format!("DETECTOR_UNEXPECTEDLY_EMPTY: {reason}"));
                }
                !input.required
            }
            DetectorExecutionOutcome::IncompleteScope { reason, .. } => {
                if input.required && blockers.is_empty() {
                    blockers.push(format!("DETECTOR_INCOMPLETE_SCOPE: {reason}"));
                }
                !input.required
            }
            DetectorExecutionOutcome::QualificationFailed { reason } => {
                if input.required && blockers.is_empty() {
                    blockers.push(format!("DETECTOR_QUALIFICATION_FAILED: {reason}"));
                }
                !input.required
            }
            DetectorExecutionOutcome::Interrupted { reason } => {
                if input.required {
                    blockers.push(format!(
                        "DETECTOR_INTERRUPTED: '{}' interrupted before completing scope: {}",
                        input.detector_id,
                        sanitize_public_text(reason)
                    ));
                }
                !input.required
            }
            DetectorExecutionOutcome::Unavailable { reason } => {
                if input.required {
                    blockers.push(format!(
                        "DETECTOR_UNAVAILABLE: '{}' unavailable: {}",
                        input.detector_id,
                        sanitize_public_text(reason)
                    ));
                }
                !input.required
            }
        };

        Self {
            schema: DETECTOR_QUALIFICATION_SCHEMA.to_string(),
            schema_version: DETECTOR_QUALIFICATION_SCHEMA_VERSION.to_string(),
            evidence_class: EvidenceClass::DeterministicDetector,
            detector_id: input.detector_id,
            detector_version: input.detector_version,
            ruleset_digest: input.ruleset_digest,
            coverage_mode_digest: input.coverage_mode_digest,
            required: input.required,
            safety_critical: input.safety_critical,
            candidate_binding: input.candidate_binding,
            qualification: input.qualification,
            scope: input.scope,
            outcome: effective_outcome,
            permits_clean_readiness,
            blockers,
        }
    }

    /// Verify that this evidence record remains applicable to the current
    /// candidate and detector version/ruleset. Any mismatch withdraws acceptance.
    pub fn verify_applicability(
        &self,
        current_binding: &CandidateBinding,
        current_detector_version: &str,
        current_ruleset_digest: &str,
    ) -> Result<(), DetectorStalenessReason> {
        if self.evidence_class != EvidenceClass::DeterministicDetector {
            return Err(DetectorStalenessReason::EvidenceClassNotDeterministic);
        }
        if self.candidate_binding.repository != current_binding.repository {
            return Err(DetectorStalenessReason::CandidateChanged {
                field: "repository".to_string(),
                recorded: self.candidate_binding.repository.clone(),
                current: current_binding.repository.clone(),
            });
        }
        if self.candidate_binding.base_revision != current_binding.base_revision {
            return Err(DetectorStalenessReason::CandidateChanged {
                field: "base_revision".to_string(),
                recorded: self.candidate_binding.base_revision.clone(),
                current: current_binding.base_revision.clone(),
            });
        }
        if self.candidate_binding.head_revision != current_binding.head_revision {
            return Err(DetectorStalenessReason::CandidateChanged {
                field: "head_revision".to_string(),
                recorded: self.candidate_binding.head_revision.clone(),
                current: current_binding.head_revision.clone(),
            });
        }
        if self.candidate_binding.tree_digest != current_binding.tree_digest {
            return Err(DetectorStalenessReason::CandidateChanged {
                field: "tree_digest".to_string(),
                recorded: self.candidate_binding.tree_digest.clone(),
                current: current_binding.tree_digest.clone(),
            });
        }
        if self.candidate_binding.configuration_digest != current_binding.configuration_digest {
            return Err(DetectorStalenessReason::CandidateChanged {
                field: "configuration_digest".to_string(),
                recorded: self.candidate_binding.configuration_digest.clone(),
                current: current_binding.configuration_digest.clone(),
            });
        }
        if self.detector_version != current_detector_version {
            return Err(DetectorStalenessReason::DetectorVersionChanged {
                recorded: self.detector_version.clone(),
                current: current_detector_version.to_string(),
            });
        }
        if self.ruleset_digest != current_ruleset_digest {
            return Err(DetectorStalenessReason::RulesetChanged {
                recorded: self.ruleset_digest.clone(),
                current: current_ruleset_digest.to_string(),
            });
        }
        if !self.permits_clean_readiness {
            return Err(DetectorStalenessReason::OutcomeDoesNotPermitCleanReadiness);
        }
        Ok(())
    }

    pub fn to_blockers(&self) -> Vec<Blocker> {
        if self.permits_clean_readiness {
            return Vec::new();
        }
        let code = match self.outcome {
            DetectorExecutionOutcome::QualificationFailed { .. } => "DETECTOR_QUALIFICATION_FAILED",
            DetectorExecutionOutcome::UnexpectedlyEmpty { .. } => "DETECTOR_UNEXPECTEDLY_EMPTY",
            DetectorExecutionOutcome::IncompleteScope { .. } => "DETECTOR_INCOMPLETE_SCOPE",
            DetectorExecutionOutcome::Interrupted { .. } => "DETECTOR_INTERRUPTED",
            DetectorExecutionOutcome::Unavailable { .. } => "DETECTOR_UNAVAILABLE",
            DetectorExecutionOutcome::ViolationDetected { .. } => "DETECTOR_VIOLATION_DETECTED",
            DetectorExecutionOutcome::Clean | DetectorExecutionOutcome::NotApplicable { .. } => {
                "DETECTOR_READINESS_BLOCKED"
            }
        };
        if self.blockers.is_empty() {
            vec![Blocker::new(
                code,
                format!(
                    "required detector '{}' did not establish clean readiness",
                    self.detector_id
                ),
            )]
        } else {
            self.blockers
                .iter()
                .map(|detail| Blocker::new(code, detail.clone()))
                .collect()
        }
    }
}

/// Disposition of a structured review finding, kept separate from deterministic
/// detector proof.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindingDisposition {
    Open,
    ConfirmedByIndependentEvidence,
    RefutedByIndependentEvidence,
    RejectedHypothesis,
    NeedsMissingFact,
}

/// Review finding bound to exact source/criterion, cited evidence, disposition,
/// remaining missing fact, and affected proof.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewFindingRecord {
    pub finding_id: String,
    pub source_criterion: String,
    pub candidate_digest: String,
    pub criterion_digest: String,
    pub cited_evidence: Vec<String>,
    pub disposition: FindingDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_missing_fact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected_proof: Option<String>,
    pub evidence_class: EvidenceClass,
}

/// Retained rejected hypothesis so unchanged claims need not be repeatedly refiled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectedHypothesisRecord {
    pub hypothesis_key: String,
    pub source_criterion: String,
    pub candidate_digest: String,
    pub criterion_digest: String,
    pub rejection_reason: String,
    pub refuting_evidence_refs: Vec<String>,
    pub rejected_at_epoch_s: u64,
}

/// Input to evaluate an incoming review finding or evidence-based challenge.
#[derive(Debug, Clone)]
pub struct ChallengeInput {
    pub finding_id: String,
    pub source_criterion: String,
    pub candidate_digest: String,
    pub criterion_digest: String,
    pub cited_independent_evidence: Vec<String>,
    pub is_fresh_model_context_only: bool,
    pub affected_proof: Option<String>,
    pub remaining_missing_fact: Option<String>,
}

/// Outcome of adjudicating a review finding or evidence-based challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChallengeAdjudication {
    SuppressedUnchangedHypothesis {
        hypothesis_key: String,
        prior_rejection_reason: String,
        prior_evidence_refs: Vec<String>,
    },
    RejectedInsufficientEvidence {
        reason: String,
    },
    Confirmed {
        finding_id: String,
        cited_evidence: Vec<String>,
    },
    RefutedAndRetained {
        hypothesis_key: String,
        rejection_reason: String,
    },
    ReopenedOnChangedSubjectOrEvidence {
        finding_id: String,
        reason: String,
    },
}

/// Bounded in-memory/serializable ledger of review findings and retained
/// rejected hypotheses. Never substitutes for deterministic detector proof.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewFindingLedger {
    pub findings: Vec<ReviewFindingRecord>,
    pub rejected_hypotheses: BTreeMap<String, RejectedHypothesisRecord>,
}

impl ReviewFindingLedger {
    pub fn hypothesis_key(
        source_criterion: &str,
        candidate_digest: &str,
        criterion_digest: &str,
    ) -> String {
        sha256_prefixed(
            format!(
                "criterion={source_criterion}\ncandidate={candidate_digest}\ncriterion_digest={criterion_digest}"
            )
            .as_bytes(),
        )
    }

    /// Record a rejected/refuted hypothesis with independent refuting evidence
    /// so unchanged claims are not repeatedly refiled.
    pub fn record_rejected_hypothesis(
        &mut self,
        source_criterion: impl Into<String>,
        candidate_digest: impl Into<String>,
        criterion_digest: impl Into<String>,
        rejection_reason: impl Into<String>,
        refuting_evidence_refs: Vec<String>,
    ) -> Result<RejectedHypothesisRecord, String> {
        let evidence: Vec<String> = refuting_evidence_refs
            .into_iter()
            .map(|e| sanitize_public_text(&e))
            .filter(|e| !e.trim().is_empty())
            .collect();
        if evidence.is_empty() {
            return Err(
                "refuting a hypothesis requires at least one cited independent evidence reference"
                    .to_string(),
            );
        }
        let source_criterion = sanitize_public_text(&source_criterion.into());
        let candidate_digest = candidate_digest.into();
        let criterion_digest = criterion_digest.into();
        let rejection_reason = sanitize_public_text(&rejection_reason.into());
        let key = Self::hypothesis_key(&source_criterion, &candidate_digest, &criterion_digest);
        let record = RejectedHypothesisRecord {
            hypothesis_key: key.clone(),
            source_criterion,
            candidate_digest,
            criterion_digest,
            rejection_reason,
            refuting_evidence_refs: evidence,
            rejected_at_epoch_s: now_epoch_s(),
        };
        self.rejected_hypotheses.insert(key, record.clone());
        Ok(record)
    }

    /// Evaluate a review finding or evidence-based challenge:
    /// - Suppresses unchanged refiled hypotheses unless new independent evidence arrives.
    /// - Rejects `is_fresh_model_context_only` claims as non-proof (fresh model context
    ///   alone is never independent proof).
    /// - Confirms or reopens findings when backed by independently scoped evidence.
    pub fn evaluate_challenge(
        &mut self,
        challenge: ChallengeInput,
        refute_reason: Option<String>,
    ) -> ChallengeAdjudication {
        let key = Self::hypothesis_key(
            &challenge.source_criterion,
            &challenge.candidate_digest,
            &challenge.criterion_digest,
        );
        let clean_evidence: Vec<String> = challenge
            .cited_independent_evidence
            .iter()
            .map(|e| sanitize_public_text(e))
            .filter(|e| !e.trim().is_empty())
            .collect();

        if challenge.is_fresh_model_context_only {
            if let Some(prior) = self.rejected_hypotheses.get(&key) {
                return ChallengeAdjudication::SuppressedUnchangedHypothesis {
                    hypothesis_key: key,
                    prior_rejection_reason: prior.rejection_reason.clone(),
                    prior_evidence_refs: prior.refuting_evidence_refs.clone(),
                };
            }
            return ChallengeAdjudication::RejectedInsufficientEvidence {
                reason: "fresh model context alone is not independent proof; supply cited independent evidence"
                    .to_string(),
            };
        }

        if let Some(prior) = self.rejected_hypotheses.get(&key).cloned() {
            let has_new_evidence = clean_evidence
                .iter()
                .any(|e| !prior.refuting_evidence_refs.contains(e));
            if !has_new_evidence {
                return ChallengeAdjudication::SuppressedUnchangedHypothesis {
                    hypothesis_key: key,
                    prior_rejection_reason: prior.rejection_reason,
                    prior_evidence_refs: prior.refuting_evidence_refs,
                };
            }
            let finding = ReviewFindingRecord {
                finding_id: challenge.finding_id.clone(),
                source_criterion: sanitize_public_text(&challenge.source_criterion),
                candidate_digest: challenge.candidate_digest,
                criterion_digest: challenge.criterion_digest,
                cited_evidence: clean_evidence,
                disposition: FindingDisposition::ConfirmedByIndependentEvidence,
                remaining_missing_fact: challenge
                    .remaining_missing_fact
                    .as_deref()
                    .map(sanitize_public_text),
                affected_proof: challenge
                    .affected_proof
                    .as_deref()
                    .map(sanitize_public_text),
                evidence_class: EvidenceClass::AdvisoryModelReview,
            };
            self.findings.push(finding);
            return ChallengeAdjudication::ReopenedOnChangedSubjectOrEvidence {
                finding_id: challenge.finding_id,
                reason: "new independently scoped evidence provided against prior hypothesis"
                    .to_string(),
            };
        }

        if clean_evidence.is_empty() {
            return ChallengeAdjudication::RejectedInsufficientEvidence {
                reason: "evidence-based challenge requires non-empty cited independent evidence"
                    .to_string(),
            };
        }

        if let Some(reason) = refute_reason {
            let clean_reason = sanitize_public_text(&reason);
            let _ = self.record_rejected_hypothesis(
                challenge.source_criterion.clone(),
                challenge.candidate_digest.clone(),
                challenge.criterion_digest.clone(),
                clean_reason.clone(),
                clean_evidence.clone(),
            );
            self.findings.push(ReviewFindingRecord {
                finding_id: challenge.finding_id,
                source_criterion: sanitize_public_text(&challenge.source_criterion),
                candidate_digest: challenge.candidate_digest,
                criterion_digest: challenge.criterion_digest,
                cited_evidence: clean_evidence,
                disposition: FindingDisposition::RefutedByIndependentEvidence,
                remaining_missing_fact: challenge
                    .remaining_missing_fact
                    .as_deref()
                    .map(sanitize_public_text),
                affected_proof: challenge
                    .affected_proof
                    .as_deref()
                    .map(sanitize_public_text),
                evidence_class: EvidenceClass::AdvisoryModelReview,
            });
            return ChallengeAdjudication::RefutedAndRetained {
                hypothesis_key: key,
                rejection_reason: clean_reason,
            };
        }

        self.findings.push(ReviewFindingRecord {
            finding_id: challenge.finding_id.clone(),
            source_criterion: sanitize_public_text(&challenge.source_criterion),
            candidate_digest: challenge.candidate_digest,
            criterion_digest: challenge.criterion_digest,
            cited_evidence: clean_evidence.clone(),
            disposition: FindingDisposition::ConfirmedByIndependentEvidence,
            remaining_missing_fact: challenge
                .remaining_missing_fact
                .as_deref()
                .map(sanitize_public_text),
            affected_proof: challenge
                .affected_proof
                .as_deref()
                .map(sanitize_public_text),
            evidence_class: EvidenceClass::AdvisoryModelReview,
        });
        ChallengeAdjudication::Confirmed {
            finding_id: challenge.finding_id,
            cited_evidence: clean_evidence,
        }
    }

    /// Advisory review findings can never replace or waive deterministic detector proof.
    pub fn substitutes_for_deterministic_detector_proof(&self) -> bool {
        false
    }
}

pub fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Redact any accidental credential-shaped material and bound length so public
/// receipts, logs, and scope notes never leak raw sensitive values.
pub fn sanitize_public_text(raw: &str) -> String {
    let trimmed = raw.trim();
    let bounded = if trimmed.len() > MAX_NOTE_BYTES {
        let mut end = MAX_NOTE_BYTES;
        while !trimmed.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...[truncated]", &trimmed[..end])
    } else {
        trimmed.to_string()
    };
    if crate::core::gatekeeper::contains_secret_material(&bounded) {
        "[redacted sensitive material]".to_string()
    } else {
        bounded
    }
}

fn now_epoch_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn sample_binding() -> CandidateBinding {
        CandidateBinding {
            repository: "DecapodLabs/decapod".to_string(),
            base_revision: "1".repeat(40),
            head_revision: "2".repeat(40),
            tree_digest: "sha256:aaa".to_string(),
            configuration_digest: "sha256:bbb".to_string(),
        }
    }

    fn passing_qualification(key: &QualificationKey) -> QualificationControlReceipt {
        QualificationControlReceipt::from_run(
            key.clone(),
            ControlRunResult {
                positive_control_detected: true,
                clean_control_clean: true,
                positive_control_observed_units: 1,
                clean_control_observed_units: 1,
                control_summary: "synthetic known-bad caught; clean control passed".to_string(),
            },
        )
    }

    #[test]
    fn qualification_cache_reuses_exact_key_and_invalidates_on_ruleset_change() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache.json");
        let calls = AtomicUsize::new(0);
        let key_v1 = QualificationKey::new("gatekeeper.safety", "1.1.0", "sha256:r1", "sha256:m1");

        let first = qualify_or_reuse(Some(&cache), &key_v1, || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(ControlRunResult {
                positive_control_detected: true,
                clean_control_clean: true,
                positive_control_observed_units: 2,
                clean_control_observed_units: 1,
                control_summary: "controls passed".to_string(),
            })
        })
        .unwrap();
        assert!(!first.reused_from_cache);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let second = qualify_or_reuse(Some(&cache), &key_v1, || {
            calls.fetch_add(1, Ordering::SeqCst);
            unreachable!("exact unchanged key must reuse cached qualification")
        })
        .unwrap();
        assert!(second.reused_from_cache);
        assert_eq!(second.qualification_digest, first.qualification_digest);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let key_v2 = QualificationKey::new("gatekeeper.safety", "1.1.0", "sha256:r2", "sha256:m1");
        let third = qualify_or_reuse(Some(&cache), &key_v2, || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(ControlRunResult {
                positive_control_detected: true,
                clean_control_clean: true,
                positive_control_observed_units: 2,
                clean_control_observed_units: 1,
                control_summary: "fresh controls passed for r2".to_string(),
            })
        })
        .unwrap();
        assert!(!third.reused_from_cache);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn false_clean_cannot_pass_when_empty_incomplete_interrupted_or_unqualified() {
        let key = QualificationKey::new("gatekeeper.safety", "1.1.0", "sha256:r1", "sha256:m1");
        let binding = sample_binding();

        // 1. Unexpectedly empty coverage
        let empty_scope = ScopeAccounting::new("staged:3", 3);
        let rec = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: key.detector_id.clone(),
            detector_version: key.detector_version.clone(),
            ruleset_digest: key.ruleset_digest.clone(),
            coverage_mode_digest: key.coverage_mode_digest.clone(),
            required: true,
            safety_critical: true,
            candidate_binding: binding.clone(),
            qualification: Some(passing_qualification(&key)),
            scope: empty_scope,
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        assert!(!rec.permits_clean_readiness);
        assert!(matches!(
            rec.outcome,
            DetectorExecutionOutcome::UnexpectedlyEmpty { .. }
        ));

        // 2. Incomplete scope (skipped material unit)
        let mut inc_scope = ScopeAccounting::new("staged:2", 2);
        inc_scope.observed_unit_count = 1;
        inc_scope.observed_bytes = 64;
        inc_scope.push_unchecked("src/missing.rs", "missing_file", "not found under root");
        let rec = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: key.detector_id.clone(),
            detector_version: key.detector_version.clone(),
            ruleset_digest: key.ruleset_digest.clone(),
            coverage_mode_digest: key.coverage_mode_digest.clone(),
            required: true,
            safety_critical: true,
            candidate_binding: binding.clone(),
            qualification: Some(passing_qualification(&key)),
            scope: inc_scope,
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        assert!(!rec.permits_clean_readiness);
        assert!(matches!(
            rec.outcome,
            DetectorExecutionOutcome::IncompleteScope {
                skipped_count: 1,
                ..
            }
        ));

        // 3. Failed positive control
        let mut ok_scope = ScopeAccounting::new("staged:1", 1);
        ok_scope.observed_unit_count = 1;
        ok_scope.observed_bytes = 32;
        let bad_qual = QualificationControlReceipt::from_run(
            key.clone(),
            ControlRunResult {
                positive_control_detected: false,
                clean_control_clean: true,
                positive_control_observed_units: 1,
                clean_control_observed_units: 1,
                control_summary: "positive control missed".to_string(),
            },
        );
        let rec = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: key.detector_id.clone(),
            detector_version: key.detector_version.clone(),
            ruleset_digest: key.ruleset_digest.clone(),
            coverage_mode_digest: key.coverage_mode_digest.clone(),
            required: true,
            safety_critical: true,
            candidate_binding: binding.clone(),
            qualification: Some(bad_qual),
            scope: ok_scope.clone(),
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        assert!(!rec.permits_clean_readiness);
        assert!(matches!(
            rec.outcome,
            DetectorExecutionOutcome::QualificationFailed { .. }
        ));

        // 4. Interrupted run
        let rec = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: key.detector_id.clone(),
            detector_version: key.detector_version.clone(),
            ruleset_digest: key.ruleset_digest.clone(),
            coverage_mode_digest: key.coverage_mode_digest.clone(),
            required: true,
            safety_critical: true,
            candidate_binding: binding.clone(),
            qualification: Some(passing_qualification(&key)),
            scope: ok_scope,
            raw_outcome: DetectorExecutionOutcome::Interrupted {
                reason: "budget deadline reached".to_string(),
            },
        });
        assert!(!rec.permits_clean_readiness);
        assert!(matches!(
            rec.outcome,
            DetectorExecutionOutcome::Interrupted { .. }
        ));
    }

    #[test]
    fn changed_candidate_or_ruleset_withdraws_acceptance_while_unchanged_remains_usable() {
        let key = QualificationKey::new("gatekeeper.safety", "1.1.0", "sha256:r1", "sha256:m1");
        let binding = sample_binding();
        let mut scope = ScopeAccounting::new("staged:1", 1);
        scope.observed_unit_count = 1;
        scope.observed_bytes = 128;
        let rec = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: key.detector_id.clone(),
            detector_version: key.detector_version.clone(),
            ruleset_digest: key.ruleset_digest.clone(),
            coverage_mode_digest: key.coverage_mode_digest.clone(),
            required: true,
            safety_critical: true,
            candidate_binding: binding.clone(),
            qualification: Some(passing_qualification(&key)),
            scope,
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        assert!(rec.permits_clean_readiness);
        assert!(
            rec.verify_applicability(&binding, "1.1.0", "sha256:r1")
                .is_ok()
        );

        let mut moved_head = binding.clone();
        moved_head.head_revision = "3".repeat(40);
        assert!(matches!(
            rec.verify_applicability(&moved_head, "1.1.0", "sha256:r1"),
            Err(DetectorStalenessReason::CandidateChanged { ref field, .. }) if field == "head_revision"
        ));
        assert!(matches!(
            rec.verify_applicability(&binding, "1.2.0", "sha256:r1"),
            Err(DetectorStalenessReason::DetectorVersionChanged { .. })
        ));
        assert!(matches!(
            rec.verify_applicability(&binding, "1.1.0", "sha256:r2"),
            Err(DetectorStalenessReason::RulesetChanged { .. })
        ));
    }

    #[test]
    fn review_finding_ledger_retains_rejected_hypotheses_and_rejects_fresh_model_context_only() {
        let mut ledger = ReviewFindingLedger::default();
        assert!(!ledger.substitutes_for_deterministic_detector_proof());

        // Refute hypothesis with cited independent evidence.
        let refuted = ledger.evaluate_challenge(
            ChallengeInput {
                finding_id: "F-1".to_string(),
                source_criterion: "docs/security-assurance-matrix.md#secret-scan".to_string(),
                candidate_digest: "sha256:cand1".to_string(),
                criterion_digest: "sha256:crit1".to_string(),
                cited_independent_evidence: vec!["receipt:gatekeeper-clean-01".to_string()],
                is_fresh_model_context_only: false,
                affected_proof: Some("gatekeeper.safety".to_string()),
                remaining_missing_fact: None,
            },
            Some("Runtime env var provenance verified in AST".to_string()),
        );
        assert!(matches!(
            refuted,
            ChallengeAdjudication::RefutedAndRetained { .. }
        ));

        // Re-submitting same unchanged hypothesis is suppressed.
        let suppressed = ledger.evaluate_challenge(
            ChallengeInput {
                finding_id: "F-2".to_string(),
                source_criterion: "docs/security-assurance-matrix.md#secret-scan".to_string(),
                candidate_digest: "sha256:cand1".to_string(),
                criterion_digest: "sha256:crit1".to_string(),
                cited_independent_evidence: vec!["receipt:gatekeeper-clean-01".to_string()],
                is_fresh_model_context_only: false,
                affected_proof: Some("gatekeeper.safety".to_string()),
                remaining_missing_fact: None,
            },
            None,
        );
        assert!(matches!(
            suppressed,
            ChallengeAdjudication::SuppressedUnchangedHypothesis { .. }
        ));

        // Fresh model context alone is rejected (never independent proof).
        let fresh_only = ledger.evaluate_challenge(
            ChallengeInput {
                finding_id: "F-3".to_string(),
                source_criterion: "docs/security-assurance-matrix.md#other".to_string(),
                candidate_digest: "sha256:cand1".to_string(),
                criterion_digest: "sha256:crit2".to_string(),
                cited_independent_evidence: vec![],
                is_fresh_model_context_only: true,
                affected_proof: Some("gatekeeper.safety".to_string()),
                remaining_missing_fact: None,
            },
            None,
        );
        assert!(matches!(
            fresh_only,
            ChallengeAdjudication::RejectedInsufficientEvidence { .. }
        ));

        // Independently scoped new evidence reopens the hypothesis.
        let reopened = ledger.evaluate_challenge(
            ChallengeInput {
                finding_id: "F-4".to_string(),
                source_criterion: "docs/security-assurance-matrix.md#secret-scan".to_string(),
                candidate_digest: "sha256:cand1".to_string(),
                criterion_digest: "sha256:crit1".to_string(),
                cited_independent_evidence: vec!["counterexample:ce-009".to_string()],
                is_fresh_model_context_only: false,
                affected_proof: Some("gatekeeper.safety".to_string()),
                remaining_missing_fact: None,
            },
            None,
        );
        assert!(matches!(
            reopened,
            ChallengeAdjudication::ReopenedOnChangedSubjectOrEvidence { .. }
        ));
    }

    #[test]
    fn sanitize_public_text_redacts_synthetic_credential_shapes() {
        let synthetic = format!("leaked token={}{}", "AKIA", "X".repeat(16));
        let sanitized = sanitize_public_text(&synthetic);
        assert_eq!(sanitized, "[redacted sensitive material]");
        assert!(!sanitized.contains("AKIA"));
    }
}
