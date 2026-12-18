//! Buildkite-vs-native full-suite validation parity and CI-only selector verifier (#779).
//!
//! Encodes `#779` (including the 2026-10-14 same-workbranch contract reconciliation):
//! - Newly adopted repositories default `validation_buildkite_preflights = false`, which
//!   activates the native full-suite proof path (never disabling compile/test/CI proof).
//! - Setting `validation_buildkite_preflights = true` selects Buildkite execution over the
//!   same shared required-suite plan on the exact current workbranch commit; GitHub Actions
//!   results neither satisfy nor block the Buildkite profile.
//! - Requires a verified CI-only selector (rejecting bare `bk preflight` or any selector
//!   that could invoke release/deploy paths) plus exact source SHA, material digest, base SHA,
//!   and custody artifact verification (a green job label alone is never proof).
//! - Rechecks current accepted target tip so any accepted-target advance invalidates stale
//!   merge-parity proof.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Schema version for `#779` Buildkite-vs-native parity reports.
pub const BUILDKITE_NATIVE_PARITY_SCHEMA_VERSION: &str = "decapod.buildkite-native-parity.v1";

/// Selected validation execution backend from `.decapod/config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationProviderSelection {
    /// `validation_buildkite_preflights = false` (default for newly adopted repositories).
    NativeFullSuite,
    /// `validation_buildkite_preflights = true`.
    BuildkitePreflight,
}

/// Resolve the default validation provider for a repository config toggle.
pub fn resolve_validation_provider(
    validation_buildkite_preflights: Option<bool>,
) -> ValidationProviderSelection {
    if validation_buildkite_preflights.unwrap_or(false) {
        ValidationProviderSelection::BuildkitePreflight
    } else {
        ValidationProviderSelection::NativeFullSuite
    }
}

/// Input describing a Buildkite or native full-suite validation execution record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationParityObservation {
    pub validation_buildkite_preflights: Option<bool>,
    pub provider_executed: ValidationProviderSelection,
    pub candidate_commit_sha: String,
    pub material_digest: String,
    pub accepted_target_sha_at_run: String,
    pub current_accepted_target_sha: String,
    pub same_workbranch_used: bool,
    pub required_suite_checks: Vec<String>,
    pub verified_custody_checks: Vec<String>,
    /// True only when a reviewed CI-only selector ran (false for bare `bk preflight` or release/deploy paths).
    pub ci_only_selector_verified: bool,
    /// True if release or deploy jobs could be triggered by this validation invocation.
    pub release_or_deploy_path_reachable: bool,
    /// True if validation relied solely on a green provider label without verified custody artifacts.
    pub green_label_only_without_custody: bool,
    /// True if GitHub Actions status was substituted for Buildkite proof when Buildkite was enabled.
    pub substituted_github_actions_for_buildkite: bool,
    /// True if native mode disabled compile/test/CI proof when `validation_buildkite_preflights = false`.
    pub native_disabled_compile_or_test_proof: bool,
}

/// Verdict emitted by `evaluate_buildkite_native_parity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationParityVerdict {
    NativeFullSuiteProven,
    BuildkiteFullSuiteProven,
    ParityBlocked,
}

/// Machine-readable report emitted by `evaluate_buildkite_native_parity`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationParityReport {
    pub schema_version: String,
    pub expected_provider: ValidationProviderSelection,
    pub verdict: ValidationParityVerdict,
    pub missing_required_checks: Vec<String>,
    pub merge_parity_current: bool,
    pub blockers: Vec<String>,
}

fn is_40_hex(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Evaluate `#779` Buildkite-vs-native full-suite validation parity fail-closed.
pub fn evaluate_buildkite_native_parity(
    obs: &ValidationParityObservation,
) -> ValidationParityReport {
    let expected_provider = resolve_validation_provider(obs.validation_buildkite_preflights);
    let mut blockers = Vec::new();

    if obs.provider_executed != expected_provider {
        blockers.push("VALIDATION_PROVIDER_CONFIG_MISMATCH".to_string());
    }
    if !is_40_hex(&obs.candidate_commit_sha) {
        blockers.push("VALIDATION_CANDIDATE_SHA_INVALID".to_string());
    }
    if obs.material_digest.trim().is_empty() {
        blockers.push("VALIDATION_MATERIAL_DIGEST_MISSING".to_string());
    }
    if !is_40_hex(&obs.accepted_target_sha_at_run) || !is_40_hex(&obs.current_accepted_target_sha) {
        blockers.push("VALIDATION_ACCEPTED_TARGET_SHA_INVALID".to_string());
    }

    let merge_parity_current = obs.accepted_target_sha_at_run == obs.current_accepted_target_sha;
    if !merge_parity_current {
        blockers.push("VALIDATION_STALE_ACCEPTED_TARGET_DRIFT".to_string());
    }
    if !obs.same_workbranch_used {
        blockers.push("VALIDATION_WORKBRANCH_CONTINUITY_BROKEN".to_string());
    }
    if !obs.ci_only_selector_verified {
        blockers.push("VALIDATION_CI_ONLY_SELECTOR_UNVERIFIED".to_string());
    }
    if obs.release_or_deploy_path_reachable {
        blockers.push("VALIDATION_RELEASE_OR_DEPLOY_PATH_FORBIDDEN".to_string());
    }
    if obs.green_label_only_without_custody {
        blockers.push("VALIDATION_GREEN_LABEL_WITHOUT_CUSTODY_FORBIDDEN".to_string());
    }
    if expected_provider == ValidationProviderSelection::BuildkitePreflight
        && obs.substituted_github_actions_for_buildkite
    {
        blockers.push("BUILDKITE_PROFILE_CANNOT_ACCEPT_GITHUB_ACTIONS_SUBSTITUTE".to_string());
    }
    if expected_provider == ValidationProviderSelection::NativeFullSuite
        && obs.native_disabled_compile_or_test_proof
    {
        blockers.push("NATIVE_PROFILE_CANNOT_DISABLE_FULL_SUITE_PROOF".to_string());
    }

    let verified: BTreeSet<&str> = obs
        .verified_custody_checks
        .iter()
        .map(String::as_str)
        .collect();
    let missing_required_checks: Vec<String> = obs
        .required_suite_checks
        .iter()
        .filter(|check| !verified.contains(check.as_str()))
        .cloned()
        .collect();
    if obs.required_suite_checks.is_empty() {
        blockers.push("VALIDATION_REQUIRED_SUITE_EMPTY".to_string());
    } else if !missing_required_checks.is_empty() {
        blockers.push(format!(
            "VALIDATION_REQUIRED_CHECKS_MISSING:count={}",
            missing_required_checks.len()
        ));
    }

    let verdict = if !blockers.is_empty() {
        ValidationParityVerdict::ParityBlocked
    } else {
        match expected_provider {
            ValidationProviderSelection::NativeFullSuite => {
                ValidationParityVerdict::NativeFullSuiteProven
            }
            ValidationProviderSelection::BuildkitePreflight => {
                ValidationParityVerdict::BuildkiteFullSuiteProven
            }
        }
    };

    ValidationParityReport {
        schema_version: BUILDKITE_NATIVE_PARITY_SCHEMA_VERSION.to_string(),
        expected_provider,
        verdict,
        missing_required_checks,
        merge_parity_current,
        blockers,
    }
}
