//! Bounded Optional Capability Discovery (`DecapodLabs/decapod#2769`).
//!
//! Surfaces opt-in, dismissible, strictly bounded optional capability hints in
//! `decapod capabilities`, `core/capability_contract.rs`, and `decapod discover`.
//!
//! Hard boundaries:
//! - Strictly advisory: `affects_policy = false`, `affects_proof = false`,
//!   `affects_validation = false`, `grants_readiness = false`.
//! - Never injects full catalogs (`HARD_MAX_OPTIONAL_HINTS = 5`, default `3`).
//! - Sanitizes every untrusted string (strips ANSI escapes, control characters,
//!   Unicode bidi overrides, rejects plaintext secrets, validates HTTPS-only URLs).
//! - Automatically suppressed in CI (`CI`, `GITHUB_ACTIONS`, `BUILDKITE`, ...),
//!   headless/noninteractive mode (`DECAPOD_HEADLESS=1`, `DECAPOD_NONINTERACTIVE=1`),
//!   or when opt-in is disabled.
//! - Respects both project-level (`.decapod/config.toml`) and user-level
//!   (`<marketplace_home>/dismissals.json`) dismissals and offline mode (zero egress).

use crate::core::extension_sdk::validate_extension_egress_host;
use crate::core::host_identity::detect_is_ci;
use crate::core::marketplace::InstalledPluginState;
use crate::core::secret_registry::detect_plaintext_secret_violation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const OPTIONAL_CAPABILITIES_SCHEMA: &str = "decapod.optional-capabilities.v1";
pub const DEFAULT_MAX_OPTIONAL_HINTS: usize = 3;
pub const HARD_MAX_OPTIONAL_HINTS: usize = 5;

const MAX_ID_BYTES: usize = 96;
const MAX_DISPLAY_NAME_BYTES: usize = 80;
const MAX_SUMMARY_BYTES: usize = 180;
const MAX_ACTION_HINT_BYTES: usize = 160;
const MAX_URL_BYTES: usize = 256;

/// Explicit 6-state machine for optional capability availability (`#2769`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionalCapabilityState {
    Installed,
    Available,
    Restorable,
    Incompatible,
    Unavailable,
    Unknown,
}

impl OptionalCapabilityState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::Available => "available",
            Self::Restorable => "restorable",
            Self::Incompatible => "incompatible",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        }
    }
}

/// Opt-in project configuration under `[capabilities]` in `.decapod/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalDiscoveryConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_max_hints")]
    pub max_hints: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed_ids: Vec<String>,
    #[serde(default)]
    pub offline: bool,
}

fn default_max_hints() -> usize {
    DEFAULT_MAX_OPTIONAL_HINTS
}

impl Default for OptionalDiscoveryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_hints: DEFAULT_MAX_OPTIONAL_HINTS,
            dismissed_ids: Vec::new(),
            offline: false,
        }
    }
}

impl OptionalDiscoveryConfig {
    pub fn is_default(&self) -> bool {
        !self.enabled
            && self.max_hints == DEFAULT_MAX_OPTIONAL_HINTS
            && self.dismissed_ids.is_empty()
            && !self.offline
    }
}

/// Sanitized, bounded optional capability hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalCapabilityHint {
    pub capability_id: String,
    pub display_name: String,
    pub summary: String,
    pub state: OptionalCapabilityState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_signal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_hint: Option<String>,
    pub grants_readiness: bool,
}

/// Bounded optional capability discovery envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalCapabilityDiscoveryReport {
    pub schema: String,
    pub opt_in_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed_reason: Option<String>,
    pub offline_mode: bool,
    pub affects_policy: bool,
    pub affects_proof: bool,
    pub affects_validation: bool,
    pub grants_readiness: bool,
    pub max_hints: usize,
    pub truncated_catalog_omitted: bool,
    pub dismissed_count: usize,
    pub hints: Vec<OptionalCapabilityHint>,
}

/// Raw candidate input before sanitization, filtering, and bounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCapabilityCandidate {
    pub capability_id: String,
    pub display_name: String,
    pub summary: String,
    pub state: OptionalCapabilityState,
    pub matched_signal: Option<String>,
    pub listing_url: Option<String>,
    pub action_hint: Option<String>,
}

/// Evaluation context for optional capability discovery.
#[derive(Debug, Clone)]
pub struct OptionalDiscoveryContext {
    pub opt_in_enabled: bool,
    pub is_ci: bool,
    pub is_noninteractive: bool,
    pub offline_mode: bool,
    pub max_hints: usize,
    pub project_dismissed_ids: BTreeSet<String>,
    pub user_dismissed_ids: BTreeSet<String>,
}

impl OptionalDiscoveryContext {
    pub fn from_env_and_config(
        project_cfg: Option<&OptionalDiscoveryConfig>,
        explicit_opt_in: bool,
        user_dismissals_store: Option<&Path>,
    ) -> Self {
        let env_opt_in = std::env::var("DECAPOD_OPTIONAL_CAPABILITIES")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let is_noninteractive = std::env::var("DECAPOD_HEADLESS")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            || std::env::var("DECAPOD_NONINTERACTIVE")
                .ok()
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let env_offline = std::env::var("DECAPOD_OFFLINE")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

        let opt_in_enabled =
            explicit_opt_in || env_opt_in || project_cfg.is_some_and(|c| c.enabled);
        let offline_mode = env_offline || project_cfg.is_some_and(|c| c.offline);
        let max_hints = project_cfg
            .map(|c| c.max_hints)
            .unwrap_or(DEFAULT_MAX_OPTIONAL_HINTS)
            .clamp(1, HARD_MAX_OPTIONAL_HINTS);

        let project_dismissed_ids: BTreeSet<String> = project_cfg
            .map(|c| c.dismissed_ids.iter().cloned().collect())
            .unwrap_or_default();
        let user_dismissed_ids = user_dismissals_store
            .map(load_user_dismissals)
            .unwrap_or_default();

        Self {
            opt_in_enabled,
            is_ci: detect_is_ci(),
            is_noninteractive,
            offline_mode,
            max_hints,
            project_dismissed_ids,
            user_dismissed_ids,
        }
    }
}

/// Sanitize untrusted capability display strings:
/// - Strips ANSI CSI/OSC escape sequences
/// - Strips Unicode bidirectional override characters
/// - Normalizes control characters & whitespace to single ASCII spaces
/// - Truncates cleanly on UTF-8 boundary to `max_bytes`
/// - Returns `None` if empty or if plaintext secret material is detected
pub fn sanitize_untrusted_text(raw: &str, max_bytes: usize) -> Option<String> {
    if detect_plaintext_secret_violation("optional_capability_hint", raw).is_err() {
        return None;
    }
    let mut cleaned = String::with_capacity(raw.len().min(max_bytes));
    let mut chars = raw.chars().peekable();
    let mut prev_space = true;

    while let Some(c) = chars.next() {
        // Strip ANSI escape sequences (`ESC [ ... final_byte` or `ESC ] ... BEL/ST`)
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    let _ = chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        // Strip Unicode bidi control/override characters (Trojan Source class)
        if matches!(
            c,
            '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
        ) {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            if !prev_space && cleaned.len() < max_bytes {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }
        let clen = c.len_utf8();
        if cleaned.len() + clen > max_bytes {
            break;
        }
        cleaned.push(c);
        prev_space = false;
    }

    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Validate an optional verified listing URL: HTTPS-only canonical FQDN,
/// no userinfo/fragments/control chars, bounded length.
pub fn sanitize_listing_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_URL_BYTES
        || trimmed.contains('#')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let rest = trimmed.strip_prefix("https://")?;
    let authority = rest.split(['/', '?']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return None;
    }
    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return None,
        None => authority,
    };
    validate_extension_egress_host(host).ok()?;
    Some(trimmed.to_string())
}

/// Evaluate bounded optional capability hints from local/remote candidates.
pub fn evaluate_optional_capabilities(
    ctx: &OptionalDiscoveryContext,
    candidates: &[RawCapabilityCandidate],
) -> OptionalCapabilityDiscoveryReport {
    let bound = ctx.max_hints.clamp(1, HARD_MAX_OPTIONAL_HINTS);
    if ctx.is_ci {
        return suppressed_report(ctx, bound, "ci_environment");
    }
    if ctx.is_noninteractive {
        return suppressed_report(ctx, bound, "noninteractive_headless");
    }
    if !ctx.opt_in_enabled {
        return suppressed_report(ctx, bound, "opt_in_disabled");
    }
    if ctx.project_dismissed_ids.contains("*") || ctx.user_dismissed_ids.contains("*") {
        return suppressed_report(ctx, bound, "all_dismissed");
    }

    let mut hints = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut dismissed_count = 0usize;
    let mut truncated = false;

    for cand in candidates {
        let Some(id) = sanitize_untrusted_text(&cand.capability_id, MAX_ID_BYTES) else {
            continue;
        };
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        if ctx.project_dismissed_ids.contains(&id) || ctx.user_dismissed_ids.contains(&id) {
            dismissed_count += 1;
            continue;
        }
        let Some(display_name) =
            sanitize_untrusted_text(&cand.display_name, MAX_DISPLAY_NAME_BYTES)
        else {
            continue;
        };
        let Some(summary) = sanitize_untrusted_text(&cand.summary, MAX_SUMMARY_BYTES) else {
            continue;
        };
        let matched_signal = cand
            .matched_signal
            .as_deref()
            .and_then(|s| sanitize_untrusted_text(s, 64));
        let listing_url = cand.listing_url.as_deref().and_then(sanitize_listing_url);
        let action_hint = cand
            .action_hint
            .as_deref()
            .and_then(|s| sanitize_untrusted_text(s, MAX_ACTION_HINT_BYTES));

        // Offline honesty: remote availability cannot be asserted offline;
        // locally installed plugins remain `installed`, others degrade honestly.
        let effective_state = if ctx.offline_mode
            && matches!(
                cand.state,
                OptionalCapabilityState::Available | OptionalCapabilityState::Restorable
            ) {
            OptionalCapabilityState::Unavailable
        } else {
            cand.state
        };

        if hints.len() >= bound {
            truncated = true;
            break;
        }
        hints.push(OptionalCapabilityHint {
            capability_id: id,
            display_name,
            summary,
            state: effective_state,
            matched_signal,
            listing_url,
            action_hint,
            grants_readiness: false,
        });
    }

    OptionalCapabilityDiscoveryReport {
        schema: OPTIONAL_CAPABILITIES_SCHEMA.to_string(),
        opt_in_enabled: true,
        suppressed_reason: None,
        offline_mode: ctx.offline_mode,
        affects_policy: false,
        affects_proof: false,
        affects_validation: false,
        grants_readiness: false,
        max_hints: bound,
        truncated_catalog_omitted: truncated,
        dismissed_count,
        hints,
    }
}

fn suppressed_report(
    ctx: &OptionalDiscoveryContext,
    bound: usize,
    reason: &str,
) -> OptionalCapabilityDiscoveryReport {
    OptionalCapabilityDiscoveryReport {
        schema: OPTIONAL_CAPABILITIES_SCHEMA.to_string(),
        opt_in_enabled: ctx.opt_in_enabled,
        suppressed_reason: Some(reason.to_string()),
        offline_mode: ctx.offline_mode,
        affects_policy: false,
        affects_proof: false,
        affects_validation: false,
        grants_readiness: false,
        max_hints: bound,
        truncated_catalog_omitted: false,
        dismissed_count: 0,
        hints: Vec::new(),
    }
}

/// Build zero-egress local capability candidates from installed plugins and
/// discovered repository signals (used by `decapod discover` and `decapod capabilities`).
pub fn build_local_signal_candidates(
    installed: &[InstalledPluginState],
    discovered_signals: &BTreeSet<String>,
) -> Vec<RawCapabilityCandidate> {
    let mut out = Vec::new();
    let mut installed_ids = BTreeSet::new();

    for plugin in installed {
        installed_ids.insert(plugin.extension_id.clone());
        let state = if plugin.revoked {
            OptionalCapabilityState::Incompatible
        } else {
            OptionalCapabilityState::Installed
        };
        out.push(RawCapabilityCandidate {
            capability_id: plugin.extension_id.clone(),
            display_name: plugin.listing_id.clone(),
            summary: format!(
                "Installed optional plugin version {} (advisory only, grants_readiness=false).",
                plugin.active_version
            ),
            state,
            matched_signal: Some("local_store".to_string()),
            listing_url: None,
            action_hint: Some("decapod marketplace status".to_string()),
        });
    }

    // Bounded local signal-to-capability suggestions (zero network calls;
    // marked `unknown` when no remote catalog has been queried!).
    let signal_map: &[(&str, &str, &str, &str)] = &[
        (
            "terraform",
            "decapod.ext.iac-terraform",
            "Terraform Observation Adapter",
            "Optional read-only infrastructure graph observer for Terraform definitions.",
        ),
        (
            "kubernetes",
            "decapod.ext.k8s-observer",
            "Kubernetes Manifest Observer",
            "Optional read-only observer for Kubernetes and ArgoCD workload manifests.",
        ),
        (
            "openapi",
            "decapod.ext.openapi-observer",
            "OpenAPI Contract Observer",
            "Optional read-only observer for OpenAPI specification drift inspection.",
        ),
        (
            "github_actions",
            "decapod.ext.ci-workflow-observer",
            "CI Workflow Observer",
            "Optional read-only observer for CI workflow supply-chain surfaces.",
        ),
    ];

    for (signal, cap_id, name, summary) in signal_map {
        if discovered_signals.contains(*signal) && !installed_ids.contains(*cap_id) {
            out.push(RawCapabilityCandidate {
                capability_id: (*cap_id).to_string(),
                display_name: (*name).to_string(),
                summary: (*summary).to_string(),
                state: OptionalCapabilityState::Unknown,
                matched_signal: Some((*signal).to_string()),
                listing_url: None,
                action_hint: Some(format!("decapod marketplace search --query {signal}")),
            });
        }
    }

    out
}

// ============================================================================
// User-level dismissal persistence (`<marketplace_home>/dismissals.json`)
// ============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UserDismissalsFile {
    dismissed_ids: BTreeSet<String>,
}

fn dismissals_path(store_root: &Path) -> PathBuf {
    store_root.join("dismissals.json")
}

pub fn load_user_dismissals(store_root: &Path) -> BTreeSet<String> {
    fs::read(dismissals_path(store_root))
        .ok()
        .and_then(|b| serde_json::from_slice::<UserDismissalsFile>(&b).ok())
        .map(|f| f.dismissed_ids)
        .unwrap_or_default()
}

pub fn dismiss_user_capability(
    store_root: &Path,
    capability_id: &str,
) -> Result<BTreeSet<String>, String> {
    let cleaned = sanitize_untrusted_text(capability_id, MAX_ID_BYTES)
        .ok_or_else(|| "CAPABILITY_DISMISS_INVALID_ID".to_string())?;
    let mut ids = load_user_dismissals(store_root);
    ids.insert(cleaned);
    save_user_dismissals(store_root, &ids)?;
    Ok(ids)
}

pub fn undismiss_user_capability(
    store_root: &Path,
    capability_id: &str,
) -> Result<BTreeSet<String>, String> {
    let cleaned = sanitize_untrusted_text(capability_id, MAX_ID_BYTES)
        .ok_or_else(|| "CAPABILITY_DISMISS_INVALID_ID".to_string())?;
    let mut ids = load_user_dismissals(store_root);
    ids.remove(&cleaned);
    save_user_dismissals(store_root, &ids)?;
    Ok(ids)
}

fn save_user_dismissals(store_root: &Path, ids: &BTreeSet<String>) -> Result<(), String> {
    fs::create_dir_all(store_root).map_err(|e| format!("DISMISSALS_MKDIR_FAILED: {e}"))?;
    let path = dismissals_path(store_root);
    let data = serde_json::to_vec_pretty(&UserDismissalsFile {
        dismissed_ids: ids.clone(),
    })
    .map_err(|e| format!("DISMISSALS_SERIALIZE_FAILED: {e}"))?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("DISMISSALS_WRITE_FAILED: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("DISMISSALS_RENAME_FAILED: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_candidates(count: usize) -> Vec<RawCapabilityCandidate> {
        let states = [
            OptionalCapabilityState::Installed,
            OptionalCapabilityState::Available,
            OptionalCapabilityState::Restorable,
            OptionalCapabilityState::Incompatible,
            OptionalCapabilityState::Unavailable,
            OptionalCapabilityState::Unknown,
        ];
        (0..count)
            .map(|i| RawCapabilityCandidate {
                capability_id: format!("cap.sample.{i}"),
                display_name: format!("Sample Capability {i}"),
                summary: format!("Advisory capability summary {i}"),
                state: states[i % states.len()],
                matched_signal: Some("terraform".to_string()),
                listing_url: Some(format!("https://marketplace.example.org/plugins/cap-{i}")),
                action_hint: Some("decapod marketplace inspect cap".to_string()),
            })
            .collect()
    }

    #[test]
    fn enforces_bounds_sanitization_dismissals_offline_ci_and_noninteractive_suppression() {
        let cands = sample_candidates(10);

        // 1. Default opt-in disabled suppresses hints
        let mut ctx = OptionalDiscoveryContext {
            opt_in_enabled: false,
            is_ci: false,
            is_noninteractive: false,
            offline_mode: false,
            max_hints: 3,
            project_dismissed_ids: BTreeSet::new(),
            user_dismissed_ids: BTreeSet::new(),
        };
        let r = evaluate_optional_capabilities(&ctx, &cands);
        assert_eq!(r.suppressed_reason.as_deref(), Some("opt_in_disabled"));
        assert!(r.hints.is_empty());
        assert!(
            !r.affects_policy && !r.affects_proof && !r.affects_validation && !r.grants_readiness
        );

        // 2. Opt-in enabled enforces hard cap (never full catalog) & respects project/user dismissals
        ctx.opt_in_enabled = true;
        ctx.project_dismissed_ids.insert("cap.sample.0".to_string());
        ctx.user_dismissed_ids.insert("cap.sample.1".to_string());
        let r = evaluate_optional_capabilities(&ctx, &cands);
        assert_eq!(r.suppressed_reason, None);
        assert_eq!(r.hints.len(), 3);
        assert!(r.truncated_catalog_omitted);
        assert_eq!(r.dismissed_count, 2);
        assert_eq!(r.hints[0].capability_id, "cap.sample.2");

        // 3. Offline mode degrades Available/Restorable to Unavailable while keeping Installed
        ctx.project_dismissed_ids.clear();
        ctx.user_dismissed_ids.clear();
        ctx.offline_mode = true;
        let off = evaluate_optional_capabilities(&ctx, &cands);
        assert_eq!(off.hints[0].state, OptionalCapabilityState::Installed);
        assert_eq!(off.hints[1].state, OptionalCapabilityState::Unavailable);
        assert_eq!(off.hints[2].state, OptionalCapabilityState::Unavailable);

        // 4. CI and noninteractive suppress unconditionally
        ctx.is_ci = true;
        assert_eq!(
            evaluate_optional_capabilities(&ctx, &cands)
                .suppressed_reason
                .as_deref(),
            Some("ci_environment")
        );
        ctx.is_ci = false;
        ctx.is_noninteractive = true;
        assert_eq!(
            evaluate_optional_capabilities(&ctx, &cands)
                .suppressed_reason
                .as_deref(),
            Some("noninteractive_headless")
        );
    }

    #[test]
    fn sanitizes_ansi_bidi_control_chars_and_rejects_bad_urls_and_secrets() {
        let dirty = "\x1b[31mEvil\x1b[0m \u{202E}Title\n\t\x07OK";
        assert_eq!(
            sanitize_untrusted_text(dirty, 80).as_deref(),
            Some("Evil Title OK")
        );
        assert!(sanitize_untrusted_text("ghp_1234567890abcdef1234567890abcdef1234", 80).is_none());
        assert!(sanitize_listing_url("http://insecure.example.org/p").is_none());
        assert!(sanitize_listing_url("https://169.254.169.254/latest").is_none());
        assert!(sanitize_listing_url("https://marketplace.example.org/p#frag").is_none());
        assert_eq!(
            sanitize_listing_url("https://marketplace.example.org/plugins/aws").as_deref(),
            Some("https://marketplace.example.org/plugins/aws")
        );
    }
}
