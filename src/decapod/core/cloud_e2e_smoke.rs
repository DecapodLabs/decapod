//! Credential-gated Cloud E2E smoke contract and filesystem zero-SQLite
//! guarantee verifier across init, login, RPC, todo, and workspace flows (#2037).
//!
//! Ensures a `[repo].backend = "cloud"` repository never creates local SQLite
//! artifacts (`.decapod/data/decapod.db`, `todo.db`, WAL/SHM sidecars), rejects
//! insecure/non-HTTPS API origins and raw JSON handoff dumps during interactive
//! sign-in, and truthfully distinguishes missing live credentials from verified
//! live Cloud execution.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const CLOUD_E2E_SMOKE_SCHEMA_VERSION: &str = "decapod.cloud-e2e-smoke.v1";
pub const DEFAULT_CLOUD_API_ORIGIN: &str = "https://api.decapodlabs.ai";

/// Required phases of the Cloud E2E lifecycle smoke verification (#2037).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CloudE2ePhase {
    InitCloudBackend,
    InteractiveAuthAndActivation,
    WorkspaceAndAgentInit,
    CloudTodoRoundTrip,
    WorkspaceEnsureCloud,
}

impl CloudE2ePhase {
    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::InitCloudBackend,
            Self::InteractiveAuthAndActivation,
            Self::WorkspaceAndAgentInit,
            Self::CloudTodoRoundTrip,
            Self::WorkspaceEnsureCloud,
        ]
    }
}

/// Filesystem audit result confirming zero local SQLite files under `.decapod/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ZeroSqliteAudit {
    pub clean: bool,
    pub forbidden_sqlite_paths: Vec<PathBuf>,
}

/// Outcome of a single observed E2E smoke step.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudE2eStepObservation {
    pub phase: CloudE2ePhase,
    pub exit_code: i32,
    pub raw_json_handoff_dumped: bool,
    pub zero_sqlite_audit: ZeroSqliteAudit,
    pub remote_readback_id: Option<String>,
}

/// Truthful disposition separating missing live credentials from verified live E2E.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloudE2eDisposition {
    VerifiedLive,
    SkippedMissingCredentials,
    Failed,
}

/// Typed fail-closed blocker codes for Cloud E2E zero-SQLite smoke checks (#2037).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CloudE2eBlockerCode {
    InsecureOrInvalidCloudOrigin,
    BackendNotCloud,
    LocalSqliteArtifactCreated,
    RawJsonHandoffDumpedInInteractiveFlow,
    RequiredPhaseMissing,
    StepExitedNonZero,
    RemoteReadbackMissing,
}

/// Input evaluated by the credential-gated Cloud E2E smoke verifier (#2037).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudE2eSmokeInput {
    pub live_credentials_present: bool,
    pub cloud_api_origin: String,
    pub configured_backend: String,
    pub steps: Vec<CloudE2eStepObservation>,
}

/// Deterministic report for the credential-gated Cloud E2E smoke check (#2037).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudE2eSmokeReport {
    pub schema_version: String,
    pub binary_version: String,
    pub disposition: CloudE2eDisposition,
    pub live_cloud_verified: bool,
    pub zero_sqlite_preserved: bool,
    pub cloud_api_origin: String,
    pub verified_phases: Vec<CloudE2ePhase>,
    pub missing_phases: Vec<CloudE2ePhase>,
    pub blockers: Vec<CloudE2eBlockerCode>,
    pub report_digest: String,
}

#[must_use]
fn is_forbidden_sqlite_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".db")
        || lower.ends_with(".db-wal")
        || lower.ends_with(".db-shm")
        || lower.ends_with(".sqlite")
        || lower.ends_with(".sqlite3")
}

/// Recursively scan `<repo_root>/.decapod` for any forbidden local SQLite
/// databases or WAL/SHM sidecars (`decapod.db`, `todo.db`, etc.) (#2037).
#[must_use]
pub fn scan_forbidden_local_sqlite_files(repo_root: &Path) -> ZeroSqliteAudit {
    let decapod_dir = repo_root.join(".decapod");
    let mut forbidden = Vec::new();
    if decapod_dir.is_dir() {
        let mut stack = vec![decapod_dir];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().and_then(|n| n.to_str()) == Some("workspaces") {
                        continue;
                    }
                    stack.push(path);
                } else if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_forbidden_sqlite_filename)
                {
                    forbidden.push(path);
                }
            }
        }
    }
    forbidden.sort();
    ZeroSqliteAudit {
        clean: forbidden.is_empty(),
        forbidden_sqlite_paths: forbidden,
    }
}

/// Evaluate a credential-gated Cloud E2E smoke run across all 5 phases (#2037).
///
/// - When `live_credentials_present == false`, returns
///   `CloudE2eDisposition::SkippedMissingCredentials` with `live_cloud_verified = false`
///   (unless a local SQLite artifact was already leaked in any observed step!).
/// - When `live_credentials_present == true`, verifies HTTPS Cloud origin,
///   `backend = "cloud"`, all 5 required phases present with `exit_code == 0`,
///   zero raw JSON handoff dumps, remote readback IDs on Cloud todo operations,
///   and `zero_sqlite_audit.clean == true` on every step.
#[must_use]
pub fn evaluate_cloud_e2e_smoke(input: &CloudE2eSmokeInput) -> CloudE2eSmokeReport {
    let mut blockers = BTreeSet::new();

    let any_sqlite_leak = input.steps.iter().any(|s| !s.zero_sqlite_audit.clean);
    if any_sqlite_leak {
        blockers.insert(CloudE2eBlockerCode::LocalSqliteArtifactCreated);
    }

    if !input.live_credentials_present && blockers.is_empty() {
        let missing_phases = CloudE2ePhase::all().to_vec();
        let digest_input = serde_json::json!({
            "schema_version": CLOUD_E2E_SMOKE_SCHEMA_VERSION,
            "disposition": CloudE2eDisposition::SkippedMissingCredentials,
            "cloud_api_origin": input.cloud_api_origin,
        });
        return CloudE2eSmokeReport {
            schema_version: CLOUD_E2E_SMOKE_SCHEMA_VERSION.to_owned(),
            binary_version: env!("CARGO_PKG_VERSION").to_owned(),
            disposition: CloudE2eDisposition::SkippedMissingCredentials,
            live_cloud_verified: false,
            zero_sqlite_preserved: true,
            cloud_api_origin: input.cloud_api_origin.clone(),
            verified_phases: vec![],
            missing_phases,
            blockers: vec![],
            report_digest: format!("{:x}", Sha256::digest(digest_input.to_string().as_bytes())),
        };
    }

    let origin_ok = input.cloud_api_origin.starts_with("https://")
        && !input.cloud_api_origin.contains('@')
        && !input.cloud_api_origin.contains(' ');
    if !origin_ok {
        blockers.insert(CloudE2eBlockerCode::InsecureOrInvalidCloudOrigin);
    }
    if !input.configured_backend.eq_ignore_ascii_case("cloud") {
        blockers.insert(CloudE2eBlockerCode::BackendNotCloud);
    }

    let mut verified = BTreeSet::new();
    for step in &input.steps {
        if step.exit_code != 0 {
            blockers.insert(CloudE2eBlockerCode::StepExitedNonZero);
            continue;
        }
        if step.raw_json_handoff_dumped {
            blockers.insert(CloudE2eBlockerCode::RawJsonHandoffDumpedInInteractiveFlow);
            continue;
        }
        if !step.zero_sqlite_audit.clean {
            blockers.insert(CloudE2eBlockerCode::LocalSqliteArtifactCreated);
            continue;
        }
        if step.phase == CloudE2ePhase::CloudTodoRoundTrip
            && step
                .remote_readback_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
        {
            blockers.insert(CloudE2eBlockerCode::RemoteReadbackMissing);
            continue;
        }
        verified.insert(step.phase);
    }

    let missing_phases: Vec<CloudE2ePhase> = CloudE2ePhase::all()
        .into_iter()
        .filter(|p| !verified.contains(p))
        .collect();
    if !missing_phases.is_empty() {
        blockers.insert(CloudE2eBlockerCode::RequiredPhaseMissing);
    }

    let blockers_vec: Vec<CloudE2eBlockerCode> = blockers.into_iter().collect();
    let live_cloud_verified = blockers_vec.is_empty();
    let disposition = if live_cloud_verified {
        CloudE2eDisposition::VerifiedLive
    } else {
        CloudE2eDisposition::Failed
    };
    let verified_phases: Vec<CloudE2ePhase> = verified.into_iter().collect();

    let digest_input = serde_json::json!({
        "schema_version": CLOUD_E2E_SMOKE_SCHEMA_VERSION,
        "disposition": disposition,
        "cloud_api_origin": input.cloud_api_origin,
        "verified_phases": verified_phases,
        "missing_phases": missing_phases,
        "blockers": blockers_vec,
    });
    let report_digest = format!("{:x}", Sha256::digest(digest_input.to_string().as_bytes()));

    CloudE2eSmokeReport {
        schema_version: CLOUD_E2E_SMOKE_SCHEMA_VERSION.to_owned(),
        binary_version: env!("CARGO_PKG_VERSION").to_owned(),
        disposition,
        live_cloud_verified,
        zero_sqlite_preserved: !any_sqlite_leak,
        cloud_api_origin: input.cloud_api_origin.clone(),
        verified_phases,
        missing_phases,
        blockers: blockers_vec,
        report_digest,
    }
}
