//! Harness-native discovery matrix, conflict-safe host manifest management,
//! health/skew inspection, and cross-host continuity verification (#875).
//!
//! Separates instruction-only compatibility, discovered tool access,
//! cooperative lifecycle hooks, and independently enforced OS/forge boundaries
//! across Codex, Claude Code, Antigravity, OpenCode, Grok Build, and pi.
//! Never overwrites user-authored host configuration, never claims unverified
//! vendor bundling, and never automatically trusts arbitrary skills (#672).

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

pub const HARNESS_INTEGRATION_MATRIX_SCHEMA_VERSION: &str = "decapod.harness-integration-matrix.v1";
pub const HARNESS_MANIFEST_SCHEMA_VERSION: &str = "decapod.harness-manifest.v1";
pub const HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION: &str = "decapod.harness-switch-continuity.v1";

/// Named agent harnesses tracked in the exact-version integration matrix (#875).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    Codex,
    ClaudeCode,
    Antigravity,
    OpenCode,
    GrokBuild,
    Pi,
}

impl HarnessKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude_code",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::GrokBuild => "grok_build",
            Self::Pi => "pi",
        }
    }
}

/// Truthful capability classification preventing instruction-only compatibility
/// from being conflated with native tool discovery or independent enforcement.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HarnessSupportTier {
    InstructionOnly,
    DiscoveredToolAccess,
    CooperativeLifecycleHooks,
    IndependentlyEnforcedBoundary,
    Untested,
    Unsupported,
}

/// Independent enforcement status reported separately for tool availability,
/// cooperative lifecycle hooks, and OS/forge boundaries (#875).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EnforcementStatus {
    Available,
    Disabled,
    MissingBinary,
    Untested,
    Unsupported,
}

/// Exact-version integration matrix row for one supported or tracked host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessIntegrationRow {
    pub harness: HarnessKind,
    pub pinned_host_version: Option<String>,
    pub support_tier: HarnessSupportTier,
    pub discovery_mechanism: String,
    pub tool_availability: EnforcementStatus,
    pub cooperative_hook_enforcement: EnforcementStatus,
    pub os_or_forge_enforcement: EnforcementStatus,
    pub known_bypass_paths: Vec<String>,
    pub vendor_prebundled: bool,
    pub automatic_arbitrary_skill_trust: bool,
    pub live_host_verified: bool,
}

/// Versioned integration matrix across all six tracked harnesses (#875).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessIntegrationMatrix {
    pub schema_version: String,
    pub decapod_version: String,
    pub rows: Vec<HarnessIntegrationRow>,
}

/// Build the canonical, truthful harness integration matrix for the current
/// Decapod binary. Untested live hosts remain explicitly `live_host_verified = false`,
/// OS/forge enforcement is never conflated with cooperative hooks, and arbitrary
/// skill auto-trust is unconditionally disabled (#672 / #875).
#[must_use]
pub fn default_harness_integration_matrix() -> HarnessIntegrationMatrix {
    let common_bypasses = vec![
        "direct shell commands or raw git invocations outside cooperative hooks".to_owned(),
        "unprotected remote branches or disabled forge rulesets".to_owned(),
    ];
    HarnessIntegrationMatrix {
        schema_version: HARNESS_INTEGRATION_MATRIX_SCHEMA_VERSION.to_owned(),
        decapod_version: env!("CARGO_PKG_VERSION").to_owned(),
        rows: vec![
            HarnessIntegrationRow {
                harness: HarnessKind::Codex,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::DiscoveredToolAccess,
                discovery_mechanism: "AGENTS.md/CODEX.md + project-local MCP server entry"
                    .to_owned(),
                tool_availability: EnforcementStatus::Available,
                cooperative_hook_enforcement: EnforcementStatus::Unsupported,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses.clone(),
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
            HarnessIntegrationRow {
                harness: HarnessKind::ClaudeCode,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::CooperativeLifecycleHooks,
                discovery_mechanism:
                    "CLAUDE.md + project-local MCP server entry + cooperative PreToolUse hooks"
                        .to_owned(),
                tool_availability: EnforcementStatus::Available,
                cooperative_hook_enforcement: EnforcementStatus::Available,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses.clone(),
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
            HarnessIntegrationRow {
                harness: HarnessKind::Antigravity,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::DiscoveredToolAccess,
                discovery_mechanism: "GEMINI.md + project-local MCP server entry".to_owned(),
                tool_availability: EnforcementStatus::Available,
                cooperative_hook_enforcement: EnforcementStatus::Unsupported,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses.clone(),
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
            HarnessIntegrationRow {
                harness: HarnessKind::OpenCode,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::Untested,
                discovery_mechanism: "AGENTS.md + project-local plugin manifest (untested live)"
                    .to_owned(),
                tool_availability: EnforcementStatus::Untested,
                cooperative_hook_enforcement: EnforcementStatus::Untested,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses.clone(),
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
            HarnessIntegrationRow {
                harness: HarnessKind::GrokBuild,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::InstructionOnly,
                discovery_mechanism: "AGENTS.md instruction contract (no native host package)"
                    .to_owned(),
                tool_availability: EnforcementStatus::Untested,
                cooperative_hook_enforcement: EnforcementStatus::Unsupported,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses.clone(),
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
            HarnessIntegrationRow {
                harness: HarnessKind::Pi,
                pinned_host_version: None,
                support_tier: HarnessSupportTier::Untested,
                discovery_mechanism: "AGENTS.md + typed extension/RPC package (untested live)"
                    .to_owned(),
                tool_availability: EnforcementStatus::Untested,
                cooperative_hook_enforcement: EnforcementStatus::Untested,
                os_or_forge_enforcement: EnforcementStatus::Untested,
                known_bypass_paths: common_bypasses,
                vendor_prebundled: false,
                automatic_arbitrary_skill_trust: false,
                live_host_verified: false,
            },
        ],
    }
}

/// Action performed by conflict-safe host manifest installation/update/removal.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManifestMutationAction {
    Installed,
    Updated,
    Unchanged,
    Removed,
    RemovedFileDeleted,
}

/// Auditable receipt of a conflict-safe host manifest write or removal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessManifestReceipt {
    pub schema_version: String,
    pub harness: HarnessKind,
    pub action: ManifestMutationAction,
    pub preserved_user_keys: Vec<String>,
    pub previous_sha256: Option<String>,
    pub current_sha256: Option<String>,
}

/// Diagnostic health classification of an installed project-local host manifest.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HarnessHealthState {
    Healthy,
    VersionSkew,
    MissingBinary,
    DisabledIntegration,
    NotInstalled,
    CorruptManifest,
}

/// Structured inspection report for project-local host packaging health (#875).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessHealthReport {
    pub state: HarnessHealthState,
    pub installed_decapod_version: Option<String>,
    pub expected_decapod_version: String,
    pub configured_binary_path: Option<String>,
    pub binary_present: bool,
    pub enabled: bool,
    pub detail: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), DecapodError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
    }
    let tmp = path.with_extension("decapod.tmp");
    std::fs::write(&tmp, bytes).map_err(DecapodError::IoError)?;
    std::fs::rename(&tmp, path).map_err(DecapodError::IoError)?;
    Ok(())
}

/// Conflict-safely install or update Decapod's managed `mcpServers.decapod`
/// entry inside a project-local JSON host manifest without modifying any
/// user-authored keys or sibling server definitions (#875).
pub fn install_or_update_harness_manifest(
    config_path: &Path,
    harness: HarnessKind,
    binary_path: &Path,
    enabled: bool,
) -> Result<HarnessManifestReceipt, DecapodError> {
    let previous_bytes = if config_path.exists() {
        Some(std::fs::read(config_path).map_err(DecapodError::IoError)?)
    } else {
        None
    };
    let previous_sha256 = previous_bytes.as_deref().map(sha256_hex);

    let mut root_obj: Map<String, Value> = match &previous_bytes {
        Some(raw) => match serde_json::from_slice::<Value>(raw) {
            Ok(Value::Object(obj)) => obj,
            _ => {
                return Err(DecapodError::ValidationError(
                    "HARNESS_CONFIG_CONFLICT: existing host manifest is not a valid JSON object; refusing to overwrite authored configuration"
                        .into(),
                ));
            }
        },
        None => Map::new(),
    };

    let preserved_user_keys: Vec<String> = root_obj
        .keys()
        .filter(|k| k.as_str() != "mcpServers")
        .cloned()
        .collect();

    let servers_val = root_obj
        .entry("mcpServers".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let servers_obj = servers_val.as_object_mut().ok_or_else(|| {
        DecapodError::ValidationError(
            "HARNESS_CONFIG_CONFLICT: existing 'mcpServers' field is not a JSON object".into(),
        )
    })?;

    let existed = servers_obj.contains_key("decapod");
    let decapod_entry = json!({
        "command": binary_path.to_string_lossy(),
        "args": ["mcp", "serve"],
        "enabled": enabled,
        "decapod_managed": {
            "schema_version": HARNESS_MANIFEST_SCHEMA_VERSION,
            "harness": harness.as_str(),
            "decapod_version": env!("CARGO_PKG_VERSION"),
            "automatic_arbitrary_skill_trust": false,
        }
    });
    servers_obj.insert("decapod".to_owned(), decapod_entry);

    let serialized = serde_json::to_vec_pretty(&Value::Object(root_obj)).map_err(|e| {
        DecapodError::ValidationError(format!("HARNESS_MANIFEST_SERIALIZE_FAILED: {e}"))
    })?;
    let current_sha256 = sha256_hex(&serialized);

    let action = if previous_sha256.as_deref() == Some(current_sha256.as_str()) {
        ManifestMutationAction::Unchanged
    } else {
        atomic_write_bytes(config_path, &serialized)?;
        if existed {
            ManifestMutationAction::Updated
        } else {
            ManifestMutationAction::Installed
        }
    };

    Ok(HarnessManifestReceipt {
        schema_version: HARNESS_MANIFEST_SCHEMA_VERSION.to_owned(),
        harness,
        action,
        preserved_user_keys,
        previous_sha256,
        current_sha256: Some(current_sha256),
    })
}

/// Safely remove ONLY Decapod's managed `mcpServers.decapod` entry, preserving
/// every user-authored key and sibling MCP server. Deletes the manifest file
/// only if it becomes completely empty after removing Decapod's entry (#875).
pub fn remove_harness_manifest(
    config_path: &Path,
    harness: HarnessKind,
) -> Result<HarnessManifestReceipt, DecapodError> {
    if !config_path.exists() {
        return Ok(HarnessManifestReceipt {
            schema_version: HARNESS_MANIFEST_SCHEMA_VERSION.to_owned(),
            harness,
            action: ManifestMutationAction::Unchanged,
            preserved_user_keys: vec![],
            previous_sha256: None,
            current_sha256: None,
        });
    }

    let previous_bytes = std::fs::read(config_path).map_err(DecapodError::IoError)?;
    let previous_sha256 = Some(sha256_hex(&previous_bytes));

    let mut root_obj = match serde_json::from_slice::<Value>(&previous_bytes) {
        Ok(Value::Object(obj)) => obj,
        _ => {
            return Err(DecapodError::ValidationError(
                "HARNESS_CONFIG_CONFLICT: refusing to remove Decapod entry from non-JSON-object host config"
                    .into(),
            ));
        }
    };

    let mut removed = false;
    if let Some(Value::Object(servers)) = root_obj.get_mut("mcpServers") {
        removed = servers.remove("decapod").is_some();
        if servers.is_empty() {
            root_obj.remove("mcpServers");
        }
    }

    if !removed {
        return Ok(HarnessManifestReceipt {
            schema_version: HARNESS_MANIFEST_SCHEMA_VERSION.to_owned(),
            harness,
            action: ManifestMutationAction::Unchanged,
            preserved_user_keys: root_obj.keys().cloned().collect(),
            previous_sha256: previous_sha256.clone(),
            current_sha256: previous_sha256,
        });
    }

    if root_obj.is_empty() {
        std::fs::remove_file(config_path).map_err(DecapodError::IoError)?;
        return Ok(HarnessManifestReceipt {
            schema_version: HARNESS_MANIFEST_SCHEMA_VERSION.to_owned(),
            harness,
            action: ManifestMutationAction::RemovedFileDeleted,
            preserved_user_keys: vec![],
            previous_sha256,
            current_sha256: None,
        });
    }

    let preserved_user_keys: Vec<String> = root_obj.keys().cloned().collect();
    let serialized = serde_json::to_vec_pretty(&Value::Object(root_obj)).map_err(|e| {
        DecapodError::ValidationError(format!("HARNESS_MANIFEST_SERIALIZE_FAILED: {e}"))
    })?;
    let current_sha256 = sha256_hex(&serialized);
    atomic_write_bytes(config_path, &serialized)?;

    Ok(HarnessManifestReceipt {
        schema_version: HARNESS_MANIFEST_SCHEMA_VERSION.to_owned(),
        harness,
        action: ManifestMutationAction::Removed,
        preserved_user_keys,
        previous_sha256,
        current_sha256: Some(current_sha256),
    })
}

/// Inspect a project-local host manifest for missing binary, version skew,
/// disabled integration, or corruption without mutating disk (#875).
#[must_use]
pub fn inspect_harness_health(
    config_path: &Path,
    expected_decapod_version: &str,
) -> HarnessHealthReport {
    if !config_path.exists() {
        return HarnessHealthReport {
            state: HarnessHealthState::NotInstalled,
            installed_decapod_version: None,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path: None,
            binary_present: false,
            enabled: false,
            detail: "project-local harness manifest not found".to_owned(),
        };
    }

    let Ok(raw) = std::fs::read(config_path) else {
        return HarnessHealthReport {
            state: HarnessHealthState::CorruptManifest,
            installed_decapod_version: None,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path: None,
            binary_present: false,
            enabled: false,
            detail: "failed to read harness manifest".to_owned(),
        };
    };

    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&raw) else {
        return HarnessHealthReport {
            state: HarnessHealthState::CorruptManifest,
            installed_decapod_version: None,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path: None,
            binary_present: false,
            enabled: false,
            detail: "harness manifest is not a valid JSON object".to_owned(),
        };
    };

    let Some(decapod) = root
        .get("mcpServers")
        .and_then(Value::as_object)
        .and_then(|m| m.get("decapod"))
        .and_then(Value::as_object)
    else {
        return HarnessHealthReport {
            state: HarnessHealthState::NotInstalled,
            installed_decapod_version: None,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path: None,
            binary_present: false,
            enabled: false,
            detail: "mcpServers.decapod entry absent".to_owned(),
        };
    };

    let configured_binary_path = decapod
        .get("command")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let enabled = decapod
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let installed_decapod_version = decapod
        .get("decapod_managed")
        .and_then(Value::as_object)
        .and_then(|m| m.get("decapod_version"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let binary_present = configured_binary_path
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file());

    if !enabled {
        return HarnessHealthReport {
            state: HarnessHealthState::DisabledIntegration,
            installed_decapod_version,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path,
            binary_present,
            enabled: false,
            detail: "mcpServers.decapod is explicitly disabled".to_owned(),
        };
    }

    if !binary_present {
        return HarnessHealthReport {
            state: HarnessHealthState::MissingBinary,
            installed_decapod_version,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path,
            binary_present: false,
            enabled: true,
            detail: "configured decapod executable path does not exist".to_owned(),
        };
    }

    if installed_decapod_version.as_deref() != Some(expected_decapod_version) {
        return HarnessHealthReport {
            state: HarnessHealthState::VersionSkew,
            installed_decapod_version,
            expected_decapod_version: expected_decapod_version.to_owned(),
            configured_binary_path,
            binary_present: true,
            enabled: true,
            detail: "installed manifest decapod_version differs from active binary".to_owned(),
        };
    }

    HarnessHealthReport {
        state: HarnessHealthState::Healthy,
        installed_decapod_version,
        expected_decapod_version: expected_decapod_version.to_owned(),
        configured_binary_path,
        binary_present: true,
        enabled: true,
        detail: "project-local harness manifest matches active binary".to_owned(),
    }
}

/// Canonical task custody and intent state preserved across host switching (#875).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanonicalTaskContinuity {
    pub task_id: String,
    pub intent_id: String,
    pub intent_revision: String,
    pub custody_generation: u64,
    pub pending_obligations: BTreeSet<String>,
    pub proof_refs: BTreeSet<String>,
}

/// Host-switch handoff request evaluated before admitting a new harness to
/// continue an existing governed task (#875).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessSwitchRequest {
    pub from_harness: HarnessKind,
    pub to_harness: HarnessKind,
    pub canonical: CanonicalTaskContinuity,
    pub incoming_intent_revision: String,
    pub incoming_custody_generation: u64,
    pub incoming_pending_obligations: BTreeSet<String>,
    pub incoming_proof_refs: BTreeSet<String>,
}

/// Typed host-switch rejection reasons ensuring stale host context never overwrites
/// canonical intent, obligations, custody, or proof references.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HarnessSwitchBlockerCode {
    StaleIntentRevision,
    StaleCustodyGeneration,
    PendingObligationDropped,
    ProofReferenceDropped,
}

/// Deterministic continuity verdict across a host switch (#875).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HarnessSwitchVerdict {
    pub schema_version: String,
    pub from_harness: HarnessKind,
    pub to_harness: HarnessKind,
    pub admitted: bool,
    pub preserved_canonical: CanonicalTaskContinuity,
    pub blockers: Vec<HarnessSwitchBlockerCode>,
    pub continuity_digest: String,
}

/// Verify that switching from one agent harness to another preserves canonical
/// intent, pending obligations, custody generation, and proof references while
/// failing closed on stale or incomplete incoming host state (#875).
#[must_use]
pub fn evaluate_harness_switch(request: &HarnessSwitchRequest) -> HarnessSwitchVerdict {
    let mut blockers = BTreeSet::new();
    if request.incoming_intent_revision != request.canonical.intent_revision {
        blockers.insert(HarnessSwitchBlockerCode::StaleIntentRevision);
    }
    if request.incoming_custody_generation < request.canonical.custody_generation {
        blockers.insert(HarnessSwitchBlockerCode::StaleCustodyGeneration);
    }
    if !request
        .canonical
        .pending_obligations
        .is_subset(&request.incoming_pending_obligations)
    {
        blockers.insert(HarnessSwitchBlockerCode::PendingObligationDropped);
    }
    if !request
        .canonical
        .proof_refs
        .is_subset(&request.incoming_proof_refs)
    {
        blockers.insert(HarnessSwitchBlockerCode::ProofReferenceDropped);
    }

    let blockers_vec: Vec<HarnessSwitchBlockerCode> = blockers.into_iter().collect();
    let admitted = blockers_vec.is_empty();
    let digest_json = json!({
        "schema_version": HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION,
        "from_harness": request.from_harness.as_str(),
        "to_harness": request.to_harness.as_str(),
        "admitted": admitted,
        "canonical": request.canonical,
        "blockers": blockers_vec,
    });
    let continuity_digest = sha256_hex(digest_json.to_string().as_bytes());

    HarnessSwitchVerdict {
        schema_version: HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION.to_owned(),
        from_harness: request.from_harness,
        to_harness: request.to_harness,
        admitted,
        preserved_canonical: request.canonical.clone(),
        blockers: blockers_vec,
        continuity_digest,
    }
}
