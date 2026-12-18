//! Dactyl pilot fresh Cloud sign-in, session custody reuse, and mixed-worktree routing verifier (#1859).
//!
//! Encodes the `#1859` (DecapodLabs/dactyl#135) acceptance contract:
//! - Records the exact installed released Decapod CLI version.
//! - Verifies a fresh session initiates GitHub sign-in and resumes with a server-authorized
//!   Dactyl project (never trusting client-declared project IDs).
//! - Verifies a fresh subsequent process reuses scoped session custody.
//! - Verifies Cloud denial returns an explicit typed error and leaves the canonical local
//!   SQLite store byte-identical (SHA-256 verified).
//! - Verifies `#1777` mixed-worktree routing: a Cloud-configured worktree routes to Cloud
//!   without mutating a Local root store, while a Local worktree routes locally.
//! - Rejects any evidence payload containing credentials, bearer/refresh tokens, or OAuth
//!   callback URLs.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

/// Schema version for `#1859` Dactyl pilot sign-in and task routing verification reports.
pub const DACTYL_PILOT_ROUTING_SCHEMA_VERSION: &str = "decapod.dactyl-pilot-routing.v1";

/// Effective backend resolved for a worktree invocation under `#1777` mixed-worktree routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeBackendRoute {
    Local,
    Cloud,
}

/// Sensitive substrings that must never appear in `#1859` pilot evidence or diagnostics.
const FORBIDDEN_EVIDENCE_MARKERS: &[&str] = &[
    "Bearer ",
    "bearer ",
    "dpc_at_",
    "dpc_rt_",
    "gho_",
    "ghp_",
    "ghu_",
    "github_pat_",
    "access_token=",
    "refresh_token=",
    "code=",
    "callback_url",
    "/auth/callback",
    "/oauth/callback",
    "otpauth://",
];

/// Returns `true` if `text` contains any credential, bearer/refresh token, or OAuth callback URL.
pub fn contains_pilot_sensitive_material(text: &str) -> bool {
    FORBIDDEN_EVIDENCE_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
}

/// Compute lowercase hex SHA-256 digest of a file, or `None` if the file does not exist.
pub fn sha256_file_if_present(path: &Path) -> std::io::Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(Some(hex))
}

/// Mixed-worktree routing check covering `#1777` (Cloud worktree off Local root & vice versa).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixedWorktreeRoutingObservation {
    pub main_root_backend: WorktreeBackendRoute,
    pub worktree_configured_backend: WorktreeBackendRoute,
    pub observed_effective_route: WorktreeBackendRoute,
    pub main_root_local_store_sha256_before: Option<String>,
    pub main_root_local_store_sha256_after: Option<String>,
}

/// Input describing a Dactyl pilot sign-in, session reuse, denial, and routing verification run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DactylPilotObservation {
    pub cli_version: String,
    pub fresh_session_initiated_github_signin: bool,
    pub completion_resumed_server_authorized_project: bool,
    pub server_authorized_project_id: String,
    pub new_process_reused_scoped_custody: bool,
    pub cloud_denial_returned_explicit_error: bool,
    pub cloud_denial_error_code: String,
    pub canonical_local_store_sha256_before: Option<String>,
    pub canonical_local_store_sha256_after: Option<String>,
    pub mixed_worktree: MixedWorktreeRoutingObservation,
    pub redacted_evidence_notes: Vec<String>,
}

/// Verdict emitted by `evaluate_dactyl_pilot_routing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DactylPilotVerdict {
    Passed,
    Failed,
}

/// Machine-readable report produced by `evaluate_dactyl_pilot_routing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DactylPilotReport {
    pub schema_version: String,
    pub cli_version: String,
    pub verdict: DactylPilotVerdict,
    pub local_store_unmutated: bool,
    pub mixed_worktree_routing_verified: bool,
    pub evidence_hygiene_verified: bool,
    pub blockers: Vec<String>,
}

/// Evaluate all `#1859` Dactyl pilot sign-in, session reuse, denial non-mutation,
/// `#1777` mixed-worktree routing, and credential/callback redaction invariants.
pub fn evaluate_dactyl_pilot_routing(obs: &DactylPilotObservation) -> DactylPilotReport {
    let mut blockers = Vec::new();

    if obs.cli_version.trim().is_empty() {
        blockers.push("PILOT_CLI_VERSION_MISSING".to_string());
    }
    if !obs.fresh_session_initiated_github_signin {
        blockers.push("PILOT_FRESH_GITHUB_SIGNIN_NOT_OBSERVED".to_string());
    }
    if !obs.completion_resumed_server_authorized_project
        || obs.server_authorized_project_id.trim().is_empty()
    {
        blockers.push("PILOT_SERVER_AUTHORIZED_PROJECT_RESUME_FAILED".to_string());
    }
    if !obs.new_process_reused_scoped_custody {
        blockers.push("PILOT_NEW_PROCESS_CUSTODY_REUSE_FAILED".to_string());
    }
    if !obs.cloud_denial_returned_explicit_error || obs.cloud_denial_error_code.trim().is_empty() {
        blockers.push("PILOT_CLOUD_DENIAL_EXPLICIT_ERROR_MISSING".to_string());
    }

    let local_store_unmutated =
        obs.canonical_local_store_sha256_before == obs.canonical_local_store_sha256_after;
    if !local_store_unmutated {
        blockers.push("PILOT_CANONICAL_LOCAL_STORE_MUTATED_ON_CLOUD_DENIAL".to_string());
    }

    let mw = &obs.mixed_worktree;
    let route_matches = mw.observed_effective_route == mw.worktree_configured_backend;
    let root_store_preserved =
        mw.main_root_local_store_sha256_before == mw.main_root_local_store_sha256_after;
    let mixed_worktree_routing_verified = route_matches && root_store_preserved;
    if !route_matches {
        blockers.push("PILOT_MIXED_WORKTREE_ROUTE_MISMATCH".to_string());
    }
    if !root_store_preserved {
        blockers.push("PILOT_MIXED_WORKTREE_ROOT_SQLITE_MUTATED".to_string());
    }

    let mut evidence_hygiene_verified = true;
    if contains_pilot_sensitive_material(&obs.cloud_denial_error_code)
        || contains_pilot_sensitive_material(&obs.server_authorized_project_id)
        || obs
            .redacted_evidence_notes
            .iter()
            .any(|note| contains_pilot_sensitive_material(note))
    {
        evidence_hygiene_verified = false;
        blockers.push("PILOT_CREDENTIAL_OR_CALLBACK_URL_EXPOSED".to_string());
    }

    let verdict = if blockers.is_empty() {
        DactylPilotVerdict::Passed
    } else {
        DactylPilotVerdict::Failed
    };

    DactylPilotReport {
        schema_version: DACTYL_PILOT_ROUTING_SCHEMA_VERSION.to_string(),
        cli_version: obs.cli_version.clone(),
        verdict,
        local_store_unmutated,
        mixed_worktree_routing_verified,
        evidence_hygiene_verified,
        blockers,
    }
}
