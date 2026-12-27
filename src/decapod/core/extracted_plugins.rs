//! Kernel module classification and typed migration diagnostics for extracted
//! optional capabilities (`DecapodLabs/decapod#2766`).
//!
//! The default slim Decapod kernel compiles only the 9 mandatory kernel modules
//! (`policy`, `verify`, `container`, `health`, `doctor`, `memoria_bridge`,
//! `knowledge`, `federation`, `federation_ext`) plus the mandatory prompt-safety
//! gate (`core::agent_eval`) and read-only historical provenance shims
//! (`core::decide_compat`).
//!
//! All 18 extractable optional plugin modules are gated behind the opt-in Cargo
//! feature `legacy-bundled-plugins` (default OFF). When an optional command or
//! RPC operation is invoked against a slim kernel binary without the matching
//! admitted plugin installed, this module returns a deterministic, typed
//! `OPTIONAL_PLUGIN_NOT_INSTALLED` error with actionable migration and rollback
//! instructions while preserving all historical data formats.

use serde::{Deserialize, Serialize};

pub const EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA: &str = "decapod.optional-plugin-missing.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelModuleClass {
    MandatoryEnforcement,
    SharedHostService,
    CompatibilityShim,
    SeparableOptionalPlugin,
    DeletedDeprecated,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ModuleClassification {
    pub module_name: &'static str,
    pub classification: KernelModuleClass,
    pub compiled_in_slim_kernel: bool,
    pub cargo_feature: Option<&'static str>,
    pub plugin_id: Option<&'static str>,
    pub summary: &'static str,
}

/// Exhaustive classification of all 28 modules present in `src/decapod/plugins/mod.rs`
/// at baseline `ca18cbc71` / `v0.204.1`.
pub const PLUGIN_MODULE_CLASSIFICATION: &[ModuleClassification] = &[
    // 9 Mandatory Kernel Modules
    ModuleClassification {
        module_name: "policy",
        classification: KernelModuleClass::MandatoryEnforcement,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Risk-zone enforcement, approval verification, RBAC, and action gating.",
    },
    ModuleClassification {
        module_name: "verify",
        classification: KernelModuleClass::MandatoryEnforcement,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Proof execution, commit verification, and verification envelope adjudication.",
    },
    ModuleClassification {
        module_name: "container",
        classification: KernelModuleClass::MandatoryEnforcement,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Container workspace isolation, managed Dockerfile pin, and custody boundary.",
    },
    ModuleClassification {
        module_name: "health",
        classification: KernelModuleClass::SharedHostService,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Claim health inspection and proof-event health state engine.",
    },
    ModuleClassification {
        module_name: "doctor",
        classification: KernelModuleClass::SharedHostService,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Basic environment, storage, and repository diagnostics and recovery checks.",
    },
    ModuleClassification {
        module_name: "memoria_bridge",
        classification: KernelModuleClass::SharedHostService,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Project-local sibling <repo>.decapod Memoria sidecar storage bridge.",
    },
    ModuleClassification {
        module_name: "knowledge",
        classification: KernelModuleClass::SharedHostService,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Core local knowledge storage, search, and provenance attribution.",
    },
    ModuleClassification {
        module_name: "federation",
        classification: KernelModuleClass::CompatibilityShim,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Provenance graph, commitment replay, and append-only historical verification.",
    },
    ModuleClassification {
        module_name: "federation_ext",
        classification: KernelModuleClass::CompatibilityShim,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Federation commitment-replay and rebuild helpers.",
    },
    // 1 Deleted Deprecated Module
    ModuleClassification {
        module_name: "heartbeat",
        classification: KernelModuleClass::DeletedDeprecated,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: None,
        summary: "Dead deprecated module (0 callers); superseded by govern health and todo presence.",
    },
    // 18 Extractable Optional Plugin Modules (gated behind `legacy-bundled-plugins`)
    ModuleClassification {
        module_name: "eval",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.eval"),
        summary: "Variance-aware QA evaluation harness (`decapod qa eval`). Distinct from mandatory prompt safety `decapod eval`.",
    },
    ModuleClassification {
        module_name: "decide",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.decide"),
        summary: "Interactive decision trees (`decapod decide`); historical records remain readable offline via `core::decide_compat`.",
    },
    ModuleClassification {
        module_name: "aptitude",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.aptitude"),
        summary: "Agent skills, preferences, and behavioral observations (`decapod data aptitude`).",
    },
    ModuleClassification {
        module_name: "ambient_learning",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.ambient-learning"),
        summary: "Optional ambient lesson capture and orientation enrichment packets.",
    },
    ModuleClassification {
        module_name: "internalize",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.internalize"),
        summary: "Internalized context adapter mounts (`decapod context internalize`).",
    },
    ModuleClassification {
        module_name: "reflex",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.reflex"),
        summary: "Event-driven reflex automation rules (`decapod auto reflex`).",
    },
    ModuleClassification {
        module_name: "lcm",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.lcm"),
        summary: "Lossless Context Management transcript ledger (`decapod context lcm`).",
    },
    ModuleClassification {
        module_name: "cron",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.cron"),
        summary: "Scheduled job registry (`decapod auto cron`).",
    },
    ModuleClassification {
        module_name: "primitives",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.primitives"),
        summary: "Markdown primitive export and round-trip tooling (`decapod data primitives`).",
    },
    ModuleClassification {
        module_name: "selective_test",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.selective-test"),
        summary: "Selective test runner (`decapod qa selective-test`).",
    },
    ModuleClassification {
        module_name: "knowledge_outcome",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.knowledge-outcome"),
        summary: "Knowledge outcome attribution replay engine.",
    },
    ModuleClassification {
        module_name: "map_ops",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.map-ops"),
        summary: "LLM and agentic map operator pipelines (`decapod data map`).",
    },
    ModuleClassification {
        module_name: "context",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.context-pack"),
        summary: "BPE token-budget context packer (`decapod data context`; drops `tiktoken-rs` from default slim kernel).",
    },
    ModuleClassification {
        module_name: "workflow",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.workflow"),
        summary: "Multi-step workflow orchestrator (`decapod auto workflow`).",
    },
    ModuleClassification {
        module_name: "watcher",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.watcher"),
        summary: "Filesystem watcher sweep (`decapod govern watcher`).",
    },
    ModuleClassification {
        module_name: "archive",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.archive"),
        summary: "Session archive manager (`decapod data archive`).",
    },
    ModuleClassification {
        module_name: "feedback",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.feedback"),
        summary: "Operator feedback preferences collector (`decapod govern feedback`).",
    },
    ModuleClassification {
        module_name: "gatling",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: Some("legacy-bundled-plugins"),
        plugin_id: Some("decapod.plugin.gatling"),
        summary: "Developer CLI gatling smoke wrapper (`decapod qa gatling`).",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedPluginDiagnostic {
    pub schema: String,
    pub code: String,
    pub plugin_id: String,
    pub module_name: String,
    pub requested_surface: String,
    pub status: String,
    pub historical_data_preserved: bool,
    pub summary: String,
    pub migration_steps: Vec<String>,
    pub rollback_command: String,
}

#[derive(Debug, Clone, Copy)]
struct ExtractedCommandRule {
    tokens: &'static [&'static str],
    module_name: &'static str,
    plugin_id: &'static str,
    summary: &'static str,
}

const EXTRACTED_CLI_RULES: &[ExtractedCommandRule] = &[
    ExtractedCommandRule {
        tokens: &["decide"],
        module_name: "decide",
        plugin_id: "decapod.plugin.decide",
        summary: "Interactive decision trees were extracted from the slim Decapod kernel; historical decisions remain readable offline for provenance and replay.",
    },
    ExtractedCommandRule {
        tokens: &["qa", "eval"],
        module_name: "eval",
        plugin_id: "decapod.plugin.eval",
        summary: "Variance-aware QA eval suites were extracted from the slim kernel (mandatory prompt safety remains available at `decapod eval --stdin --format json`).",
    },
    ExtractedCommandRule {
        tokens: &["qa", "gatling"],
        module_name: "gatling",
        plugin_id: "decapod.plugin.gatling",
        summary: "`decapod qa gatling` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["qa", "selective-test"],
        module_name: "selective_test",
        plugin_id: "decapod.plugin.selective-test",
        summary: "`decapod qa selective-test` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["data", "aptitude"],
        module_name: "aptitude",
        plugin_id: "decapod.plugin.aptitude",
        summary: "`decapod data aptitude` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["data", "archive"],
        module_name: "archive",
        plugin_id: "decapod.plugin.archive",
        summary: "`decapod data archive` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["data", "context"],
        module_name: "context",
        plugin_id: "decapod.plugin.context-pack",
        summary: "`decapod data context` (tiktoken BPE packer) was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["data", "primitives"],
        module_name: "primitives",
        plugin_id: "decapod.plugin.primitives",
        summary: "`decapod data primitives` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["data", "map"],
        module_name: "map_ops",
        plugin_id: "decapod.plugin.map-ops",
        summary: "`decapod data map` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["auto", "cron"],
        module_name: "cron",
        plugin_id: "decapod.plugin.cron",
        summary: "`decapod auto cron` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["auto", "reflex"],
        module_name: "reflex",
        plugin_id: "decapod.plugin.reflex",
        summary: "`decapod auto reflex` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["auto", "workflow"],
        module_name: "workflow",
        plugin_id: "decapod.plugin.workflow",
        summary: "`decapod auto workflow` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["govern", "feedback"],
        module_name: "feedback",
        plugin_id: "decapod.plugin.feedback",
        summary: "`decapod govern feedback` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["govern", "watcher"],
        module_name: "watcher",
        plugin_id: "decapod.plugin.watcher",
        summary: "`decapod govern watcher` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["context", "lcm"],
        module_name: "lcm",
        plugin_id: "decapod.plugin.lcm",
        summary: "`decapod context lcm` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["context", "internalize"],
        module_name: "internalize",
        plugin_id: "decapod.plugin.internalize",
        summary: "`decapod context internalize` was extracted from the slim kernel.",
    },
    ExtractedCommandRule {
        tokens: &["heartbeat"],
        module_name: "heartbeat",
        plugin_id: "decapod.kernel.health",
        summary: "`decapod heartbeat` was deprecated and removed; use `decapod govern health summary` and `decapod todo heartbeat`.",
    },
];

/// Inspect raw CLI argv tokens (excluding argv[0] and global flags) and return
/// a typed diagnostic when the user invoked an extracted optional plugin command
/// on a slim-kernel build.
pub fn diagnose_extracted_cli_args(args: &[String]) -> Option<ExtractedPluginDiagnostic> {
    if cfg!(feature = "legacy-bundled-plugins") {
        // Still diagnose deleted `heartbeat` even with legacy plugins enabled.
        let non_flags: Vec<&str> = args
            .iter()
            .skip(1)
            .filter(|a| !a.starts_with('-'))
            .map(String::as_str)
            .collect();
        if non_flags.first().copied() == Some("heartbeat") {
            let rule = EXTRACTED_CLI_RULES
                .iter()
                .find(|r| r.module_name == "heartbeat")?;
            return Some(build_diagnostic(rule, "decapod heartbeat"));
        }
        return None;
    }

    let non_flags: Vec<&str> = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect();

    for rule in EXTRACTED_CLI_RULES {
        if non_flags.len() >= rule.tokens.len() && non_flags[..rule.tokens.len()] == *rule.tokens {
            let surface = format!("decapod {}", rule.tokens.join(" "));
            return Some(build_diagnostic(rule, &surface));
        }
    }
    None
}

/// Diagnose an RPC operation belonging to an extracted optional plugin when
/// invoked on a slim-kernel build.
pub fn diagnose_extracted_rpc_op(op: &str) -> Option<ExtractedPluginDiagnostic> {
    if cfg!(feature = "legacy-bundled-plugins") {
        return None;
    }
    let (module_name, plugin_id, summary) = if op.starts_with("eval.") {
        (
            "eval",
            "decapod.plugin.eval",
            "QA evaluation RPC operations were extracted from the slim kernel (prompt safety remains `prompt.eval`).",
        )
    } else if op.starts_with("lcm.") {
        (
            "lcm",
            "decapod.plugin.lcm",
            "LCM ledger RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("map.") {
        (
            "map_ops",
            "decapod.plugin.map-ops",
            "Map operator RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("decide.") {
        (
            "decide",
            "decapod.plugin.decide",
            "Interactive decision RPC operations were extracted from the slim kernel; historical decisions remain readable offline.",
        )
    } else if op.starts_with("aptitude.") {
        (
            "aptitude",
            "decapod.plugin.aptitude",
            "Aptitude RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("cron.") {
        (
            "cron",
            "decapod.plugin.cron",
            "Cron scheduler RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("reflex.") {
        (
            "reflex",
            "decapod.plugin.reflex",
            "Reflex automation RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("workflow.") {
        (
            "workflow",
            "decapod.plugin.workflow",
            "Workflow runner RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("internalize.") {
        (
            "internalize",
            "decapod.plugin.internalize",
            "Internalization RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("primitives.") {
        (
            "primitives",
            "decapod.plugin.primitives",
            "Markdown primitive RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("archive.") {
        (
            "archive",
            "decapod.plugin.archive",
            "Archive RPC operations were extracted from the slim kernel.",
        )
    } else if op.starts_with("feedback.") {
        (
            "feedback",
            "decapod.plugin.feedback",
            "Feedback RPC operations were extracted from the slim kernel.",
        )
    } else {
        return None;
    };

    Some(ExtractedPluginDiagnostic {
        schema: EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA.to_string(),
        code: "OPTIONAL_PLUGIN_NOT_INSTALLED".to_string(),
        plugin_id: plugin_id.to_string(),
        module_name: module_name.to_string(),
        requested_surface: format!("rpc:{op}"),
        status: "extracted_optional_plugin".to_string(),
        historical_data_preserved: true,
        summary: summary.to_string(),
        migration_steps: vec![
            format!("Install the verified compiled plugin `{plugin_id}` via Decapod's admitted plugin contract (`decapod.plugin.rpc.v1`)."),
            "Ordinary governed work (intent, worktree custody, local Memoria sidecar, prompt safety, policy, validation, receipts, replay, export, recovery) works offline in the slim kernel without this plugin.".to_string(),
            "For reversible legacy rollback during transition, rebuild from source with `--features legacy-bundled-plugins`.".to_string(),
        ],
        rollback_command: "cargo build --release --features legacy-bundled-plugins".to_string(),
    })
}

fn build_diagnostic(rule: &ExtractedCommandRule, surface: &str) -> ExtractedPluginDiagnostic {
    let code = if rule.module_name == "heartbeat" {
        "DEPRECATED_COMMAND_REMOVED"
    } else {
        "OPTIONAL_PLUGIN_NOT_INSTALLED"
    };
    let migration_steps = if rule.module_name == "heartbeat" {
        vec![
            "Use `decapod govern health summary` for health status.".to_string(),
            "Use `decapod todo heartbeat` for explicit task liveness updates.".to_string(),
        ]
    } else {
        vec![
            format!(
                "Install the verified compiled `{}` plugin through Decapod's signed plugin admission interface (`decapod.plugin.rpc.v1`).",
                rule.plugin_id
            ),
            "Existing historical records in `.decapod/` remain preserved and readable for offline replay and audit.".to_string(),
            "For reversible legacy rollback during transition, build with `cargo build --release --features legacy-bundled-plugins`.".to_string(),
        ]
    };

    ExtractedPluginDiagnostic {
        schema: EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA.to_string(),
        code: code.to_string(),
        plugin_id: rule.plugin_id.to_string(),
        module_name: rule.module_name.to_string(),
        requested_surface: surface.to_string(),
        status: if rule.module_name == "heartbeat" {
            "removed_deprecated".to_string()
        } else {
            "extracted_optional_plugin".to_string()
        },
        historical_data_preserved: true,
        summary: rule.summary.to_string(),
        migration_steps,
        rollback_command: "cargo build --release --features legacy-bundled-plugins".to_string(),
    }
}

pub fn format_extracted_diagnostic_error(diag: &ExtractedPluginDiagnostic) -> String {
    let json = serde_json::to_string_pretty(diag).unwrap_or_else(|_| "{}".to_string());
    format!("{}: {}\n{}", diag.code, diag.summary, json)
}

pub fn is_legacy_bundled_plugins_enabled() -> bool {
    cfg!(feature = "legacy-bundled-plugins")
}

pub fn is_bundled_constitution_enabled() -> bool {
    cfg!(feature = "bundled-constitution")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_covers_all_28_historical_plugin_modules() {
        assert_eq!(PLUGIN_MODULE_CLASSIFICATION.len(), 28);
        let mandatory = PLUGIN_MODULE_CLASSIFICATION
            .iter()
            .filter(|m| m.compiled_in_slim_kernel)
            .count();
        let extracted = PLUGIN_MODULE_CLASSIFICATION
            .iter()
            .filter(|m| m.classification == KernelModuleClass::SeparableOptionalPlugin)
            .count();
        let deleted = PLUGIN_MODULE_CLASSIFICATION
            .iter()
            .filter(|m| m.classification == KernelModuleClass::DeletedDeprecated)
            .count();
        assert_eq!(mandatory, 9);
        assert_eq!(extracted, 18);
        assert_eq!(deleted, 1);
    }

    #[test]
    fn extracted_cli_diagnostics_return_typed_migration_guidance() {
        if !cfg!(feature = "legacy-bundled-plugins") {
            let args: Vec<String> = ["decapod", "qa", "eval", "status"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let diag = diagnose_extracted_cli_args(&args).expect("qa eval diagnostic");
            assert_eq!(diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
            assert_eq!(diag.plugin_id, "decapod.plugin.eval");
            assert!(diag.historical_data_preserved);

            let decide_args: Vec<String> = ["decapod", "decide", "list"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let decide_diag = diagnose_extracted_cli_args(&decide_args).expect("decide diagnostic");
            assert_eq!(decide_diag.plugin_id, "decapod.plugin.decide");

            let rpc_diag = diagnose_extracted_rpc_op("lcm.ingest").expect("lcm rpc diagnostic");
            assert_eq!(rpc_diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
            assert_eq!(rpc_diag.plugin_id, "decapod.plugin.lcm");
        }
    }
}
