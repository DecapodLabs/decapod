//! Kernel module classification, explicit Canonical Operation-to-Replacement
//! Route Table, and typed migration diagnostics for extracted optional
//! capabilities (`#2766`, `#2803`, `#2816`, `#2804`).
//!
//! Architecture & safety boundaries:
//! - The default slim Decapod kernel compiles the 10 Ring-0 kernel modules:
//!   `policy`, `verify`, `container`, `health`, `doctor`, `memoria_bridge`,
//!   `knowledge`, `federation`, `federation_ext`, and offline one-shot `watcher`
//!   (`decapod govern watcher run`), plus mandatory prompt safety (`decapod eval`
//!   via `core::agent_eval`) and read-only historical provenance shims
//!   (`core::decide_compat`).
//! - All 18 baseline optional legacy modules (`ca18cbc71` / `v0.204.1`), 16
//!   optional CLI prefixes, 12 optional RPC prefixes, and indirect callers
//!   (`ambient_learning`, `knowledge_outcome`) are explicitly accounted for in
//!   [`CANONICAL_REPLACEMENT_ROUTES`].
//! - ZERO vague `decapod.plugin.*` hints and ZERO routing by prefix coincidence:
//!   every entry maps explicitly to either Ring-0 kernel ownership, an exact
//!   `(official_plugin_id, version, rpc_method, operation, payload_adapter,
//!   output_adapter, error_mapping)` verified against the compiled Official
//!   Plugin binaries, or explicit retirement with rationale.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA: &str = "decapod.optional-plugin-missing.v1";
pub const CANONICAL_ROUTE_TABLE_SCHEMA: &str = "decapod.canonical-replacement-routes.v1";

pub const OFFICIAL_PLUGIN_SUPPORTED_TARGETS: &[&str] = &[
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelModuleClass {
    MandatoryEnforcement,
    SharedHostService,
    CompatibilityShim,
    SeparableOptionalPlugin,
    DeletedDeprecated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplacementDisposition {
    /// Owned directly by the offline Ring-0 slim kernel (zero optional binary needed).
    Ring0Kernel,
    /// Explicitly replaced by an admitted Official Plugin over `decapod.plugin.rpc.v1`.
    OfficialPlugin,
    /// Explicitly retired with rationale; historical records remain readable offline.
    ExplicitlyRetired,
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
///
/// Offline one-shot `watcher` (`decapod govern watcher run`) is preserved in the
/// Ring-0 slim kernel (`#2803`).
pub const PLUGIN_MODULE_CLASSIFICATION: &[ModuleClassification] = &[
    // 10 Ring-0 Slim Kernel Modules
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
    ModuleClassification {
        module_name: "watcher",
        classification: KernelModuleClass::SharedHostService,
        compiled_in_slim_kernel: true,
        cargo_feature: None,
        plugin_id: None,
        summary: "Offline one-shot integrity watchlist check (`decapod govern watcher run`), preserved in Ring-0 kernel (#2803).",
    },
    // 1 Deleted Deprecated Module
    ModuleClassification {
        module_name: "heartbeat",
        classification: KernelModuleClass::DeletedDeprecated,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: None,
        summary: "Dead deprecated module (0 callers); superseded by Ring-0 `govern health summary` and `todo heartbeat`.",
    },
    // 17 Extracted Optional Modules (explicitly mapped to Official Plugins or Retired)
    ModuleClassification {
        module_name: "eval",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.qa-suite"),
        summary: "Variance-aware QA rubric/regression harness (`decapod qa eval` -> `official.qa-suite@1.0.0` `qa.evaluate_rubric`). Distinct from mandatory Ring-0 prompt safety `decapod eval`.",
    },
    ModuleClassification {
        module_name: "decide",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.formal-verify"),
        summary: "Interactive decision obligation synthesis (`decapod decide` -> `official.formal-verify@1.0.0` `formal.synthesize_obligations`); historical adopted decisions remain readable offline via Ring-0 `core::decide_compat`.",
    },
    ModuleClassification {
        module_name: "aptitude",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.memory-pack"),
        summary: "Agent preference/correction observations (`decapod data aptitude` -> `official.memory-pack@1.0.0` `memory.correction_guidance`).",
    },
    ModuleClassification {
        module_name: "ambient_learning",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.memory-pack"),
        summary: "Indirect orientation enrichment caller (`official.memory-pack@1.0.0` `memory.correction_guidance` / `memory.hindsight_free_reading_set`); degrades cleanly to empty optional packet offline.",
    },
    ModuleClassification {
        module_name: "internalize",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.context-pack"),
        summary: "Context mount capsule assembly (`decapod context internalize` -> `official.context-pack@1.0.0` `context.assemble_capsule`).",
    },
    ModuleClassification {
        module_name: "reflex",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.fleet-ops"),
        summary: "Event burst evaluation (`decapod auto reflex` -> `official.fleet-ops@1.0.0` `fleet.evaluate_event_burst`).",
    },
    ModuleClassification {
        module_name: "lcm",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.context-pack"),
        summary: "Lossless Context Management transcript compaction (`decapod context lcm` -> `official.context-pack@1.0.0` `context.compact_transcript`).",
    },
    ModuleClassification {
        module_name: "cron",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.fleet-ops"),
        summary: "Read-only schedule policy preview (`decapod auto cron` -> `official.fleet-ops@1.0.0` `fleet.preview_schedule_policy`).",
    },
    ModuleClassification {
        module_name: "primitives",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: None,
        summary: "Explicitly retired markdown primitive export; superseded by Ring-0 `decapod data schema` and living specs.",
    },
    ModuleClassification {
        module_name: "selective_test",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.qa-suite"),
        summary: "Selective test planner (`decapod qa selective-test` -> `official.qa-suite@1.0.0` `qa.selective_test_plan`; multi-package fleet override `official.fleet-ops@1.0.0` `fleet.plan_selective_tests`).",
    },
    ModuleClassification {
        module_name: "knowledge_outcome",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.memory-pack"),
        summary: "Indirect knowledge outcome attribution caller (`official.memory-pack@1.0.0` `memory.trace_shared_source` / `memory.resolve_batch`); historical JSONL/DB remains readable offline.",
    },
    ModuleClassification {
        module_name: "map_ops",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.context-pack"),
        summary: "Structured map transform pipelines (`decapod data map` -> `official.context-pack@1.0.0` `context.map_transform`).",
    },
    ModuleClassification {
        module_name: "context",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.context-pack"),
        summary: "Offline token budgeter (`decapod data context` -> `official.context-pack@1.0.0` `context.budget_tokens`; removes `tiktoken-rs` from slim kernel).",
    },
    ModuleClassification {
        module_name: "workflow",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.fleet-ops"),
        summary: "Durable continuation planner (`decapod auto workflow` -> `official.fleet-ops@1.0.0` `fleet.propose_continuation`).",
    },
    ModuleClassification {
        module_name: "archive",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: Some("official.audit-vault"),
        summary: "Compliance/session evidence handoff export (`decapod data archive` -> `official.audit-vault@1.0.0` `audit.create_handoff`; engineering handoffs use free `official.handoff@1.0.0` `handoff.compile`).",
    },
    ModuleClassification {
        module_name: "feedback",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: None,
        summary: "Explicitly retired unstructured operator feedback collector; superseded by Ring-0 `decapod govern trajectory` and `.decapod/memoria/`.",
    },
    ModuleClassification {
        module_name: "gatling",
        classification: KernelModuleClass::SeparableOptionalPlugin,
        compiled_in_slim_kernel: false,
        cargo_feature: None,
        plugin_id: None,
        summary: "Explicitly retired developer smoke wrapper; superseded by `cargo test` and `official.qa-suite@1.0.0` `qa.regression_score`.",
    },
];

/// Explicit alternate official plugin route selectable via `[plugins.provider_overrides]`
/// in `.decapod/config.toml` (never selected silently by prefix coincidence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AlternatePluginRoute {
    pub official_plugin_id: &'static str,
    pub official_plugin_version: &'static str,
    pub rpc_method: &'static str,
    pub operation: &'static str,
    pub payload_adapter: &'static str,
    pub output_adapter: &'static str,
    pub error_mapping: &'static str,
    pub distinction_rationale: &'static str,
}

/// One audited entry in the Canonical Operation-to-Replacement Route Table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CanonicalReplacementRoute {
    pub route_id: &'static str,
    pub legacy_module: &'static str,
    pub legacy_cli_prefix: Option<&'static [&'static str]>,
    pub legacy_rpc_prefix: Option<&'static str>,
    pub indirect_callers: &'static [&'static str],
    pub disposition: ReplacementDisposition,
    pub official_plugin_id: Option<&'static str>,
    pub official_plugin_version: Option<&'static str>,
    pub supported_targets: &'static [&'static str],
    pub rpc_method: Option<&'static str>,
    pub operation: Option<&'static str>,
    pub alternate_routes: &'static [AlternatePluginRoute],
    pub payload_adapter: &'static str,
    pub output_adapter: &'static str,
    pub error_mapping: &'static str,
    pub rationale: &'static str,
    pub historical_data_preserved: bool,
    pub install_hint: Option<&'static str>,
}

const SELECTIVE_TEST_ALTERNATES: &[AlternatePluginRoute] = &[AlternatePluginRoute {
    official_plugin_id: "official.fleet-ops",
    official_plugin_version: "1.0.0",
    rpc_method: "observe_delta",
    operation: "fleet.plan_selective_tests",
    payload_adapter: "selective_test_to_fleet_plan_v1: maps {changed_files, file_to_package, reverse_deps, package_tests, always_run_targets} into observe_delta/observe_graph params for fleet.plan_selective_tests",
    output_adapter: "decapod.official.fleet-selective-tests.v1 (grants_readiness=false)",
    error_mapping: "ERR_SELECTIVE_TEST_NO_CHANGED_FILES -> ValidationError(SELECTIVE_TEST_NO_CHANGED_FILES)",
    distinction_rationale: "`fleet.plan_selective_tests` (official.fleet-ops, declared on both observe_delta and observe_graph) is the multi-package fleet reverse-dependency planner requiring file_to_package/reverse_deps/package_tests; it is distinct from single-repo QA budget planner `qa.selective_test_plan` (official.qa-suite) and is only routed when explicitly selected via `[plugins.provider_overrides]` (`selective_test = \"official.fleet-ops\"`).",
}];

const EVAL_ALTERNATES: &[AlternatePluginRoute] = &[AlternatePluginRoute {
    official_plugin_id: "official.qa-suite",
    official_plugin_version: "1.0.0",
    rpc_method: "observe_delta",
    operation: "qa.regression_score",
    payload_adapter: "eval_regression_v1: maps baseline/candidate metric slices into qa.regression_score",
    output_adapter: "decapod.official.qa.regression-report.v1 (grants_readiness=false)",
    error_mapping: "ERR_QA_* -> ValidationError(QA_REGRESSION_ERROR)",
    distinction_rationale: "Used for variance/baseline-vs-candidate regression comparisons (`qa eval compare`/`eval.regression`).",
}];

const ARCHIVE_ALTERNATES: &[AlternatePluginRoute] = &[AlternatePluginRoute {
    official_plugin_id: "official.handoff",
    official_plugin_version: "1.0.0",
    rpc_method: "observe_delta",
    operation: "handoff.compile",
    payload_adapter: "archive_to_handoff_compile_v1: maps {repo, branch, task_id, commits, receipts, modified_files} into handoff.compile",
    output_adapter: "decapod.official.handoff.v1 + decapod.handoff.offline-proof.v1 (grants_readiness=false)",
    error_mapping: "ERR_HANDOFF_* -> ValidationError(HANDOFF_COMPILE_ERROR)",
    distinction_rationale: "Free ($0/mo) engineering handoff compiler selectable via `[plugins.provider_overrides]` (`archive = \"official.handoff\"`).",
}];

/// Exhaustive, audited Canonical Operation-to-Replacement Route Table covering:
/// - All 18 baseline optional legacy modules (`ca18cbc71` / `v0.204.1`)
/// - All 16 baseline optional CLI prefixes
/// - All 12 baseline optional RPC prefixes
/// - Indirect internal callers (`ambient_learning`, `knowledge_outcome`)
/// - Ring-0 preserved surfaces (`govern watcher run`, mandatory `decapod eval`)
/// - Deleted deprecated alias (`heartbeat`)
pub const CANONICAL_REPLACEMENT_ROUTES: &[CanonicalReplacementRoute] = &[
    // 1. watcher — PRESERVED in Ring-0 slim kernel
    CanonicalReplacementRoute {
        route_id: "watcher",
        legacy_module: "watcher",
        legacy_cli_prefix: Some(&["govern", "watcher"]),
        legacy_rpc_prefix: None,
        indirect_callers: &[
            "src/decapod/core/derived_release_candidate.rs",
            "src/decapod/core/derived_release_evidence.rs",
        ],
        disposition: ReplacementDisposition::Ring0Kernel,
        official_plugin_id: None,
        official_plugin_version: None,
        supported_targets: &[],
        rpc_method: None,
        operation: None,
        alternate_routes: &[],
        payload_adapter: "ring0_direct: core::watcher::run_watcher_in_repo(&Store, &Path)",
        output_adapter: "WatcherReport JSON + append-only events::WATCHER",
        error_mapping: "DecapodError::IoError / ValidationError directly from Ring-0 kernel",
        rationale: "Offline one-shot `decapod govern watcher run` is preserved in the Ring-0 kernel (#2803) and required by derived release evidence checks with zero optional binaries.",
        historical_data_preserved: true,
        install_hint: None,
    },
    // 2. selective_test — explicitly resolves qa.selective_test_plan vs fleet.plan_selective_tests
    CanonicalReplacementRoute {
        route_id: "selective_test",
        legacy_module: "selective_test",
        legacy_cli_prefix: Some(&["qa", "selective-test"]),
        legacy_rpc_prefix: None,
        indirect_callers: &["src/decapod/core/inquisition/impact.rs"],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.qa-suite"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("qa.selective_test_plan"),
        alternate_routes: SELECTIVE_TEST_ALTERNATES,
        payload_adapter: "selective_test_to_qa_plan_v1: maps changed_files, dependency_graph, test_targets, max_budget_ms into observe_delta params {operation: \"qa.selective_test_plan\", payload: {...}}",
        output_adapter: "decapod.official.qa.selective-test-plan.v1 (impacted_nodes, selected_tests, deferred_tests, skipped_test_ids, plan_digest_sha256, grants_readiness=false)",
        error_mapping: "ERR_QA_NO_TEST_TARGETS / ERR_QA_TEST_TARGET_ID_EMPTY / ERR_QA_NEGATIVE_DURATION -> ValidationError(QA_SELECTIVE_TEST_INVALID); missing/revoked plugin -> OPTIONAL_PLUGIN_NOT_INSTALLED / MARKET_RELEASE_REVOKED",
        rationale: "Legacy `decapod qa selective-test` lives under the `qa` namespace and selects priority/budgeted test targets for a repository change; `official.qa-suite@1.0.0` (`qa.selective_test_plan`) owns this exact contract. `official.fleet-ops@1.0.0` (`fleet.plan_selective_tests`) is a distinct multi-package reverse-dependency fleet planner (#690) available only via explicit `[plugins.provider_overrides]` (`selective_test = \"official.fleet-ops\"`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.qa-suite --version 1.0.0"),
    },
    // 3. eval (QA eval; distinct from mandatory Ring-0 prompt safety `decapod eval`)
    CanonicalReplacementRoute {
        route_id: "eval",
        legacy_module: "eval",
        legacy_cli_prefix: Some(&["qa", "eval"]),
        legacy_rpc_prefix: Some("eval."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.qa-suite"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("qa.evaluate_rubric"),
        alternate_routes: EVAL_ALTERNATES,
        payload_adapter: "qa_eval_to_rubric_v1: maps rubric_id, subject, pass_threshold, criteria into observe_delta {operation: \"qa.evaluate_rubric\", payload: {...}} (or `qa.regression_score` when subcommand/op specifies regression)",
        output_adapter: "decapod.official.qa.rubric-report.v1 (weighted_score, verdict, rubric_digest_sha256, grants_readiness=false)",
        error_mapping: "ERR_QA_* -> ValidationError(QA_EVAL_ERROR); Ring-0 prompt safety remains `decapod eval --stdin --format json` (`prompt.eval`)",
        rationale: "Variance-aware QA rubric/regression scoring moves to `official.qa-suite@1.0.0` (`qa.evaluate_rubric` / `qa.regression_score`), while mandatory prompt safety evaluation (`decapod eval --stdin --format json`) remains strictly Ring-0 (`core::agent_eval`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.qa-suite --version 1.0.0"),
    },
    // 4. gatling — explicitly retired
    CanonicalReplacementRoute {
        route_id: "gatling",
        legacy_module: "gatling",
        legacy_cli_prefix: Some(&["qa", "gatling"]),
        legacy_rpc_prefix: None,
        indirect_callers: &[],
        disposition: ReplacementDisposition::ExplicitlyRetired,
        official_plugin_id: None,
        official_plugin_version: None,
        supported_targets: &[],
        rpc_method: None,
        operation: None,
        alternate_routes: &[],
        payload_adapter: "retired:none",
        output_adapter: "retired:none",
        error_mapping: "RETIRED_LEGACY_SURFACE: use `cargo test` or `official.qa-suite@1.0.0` (`qa.regression_score`)",
        rationale: "Developer CLI gatling smoke wrapper carried zero governance proof authority and has no dedicated Official Plugin binary; explicitly retired in favor of standard test runners and `official.qa-suite@1.0.0`.",
        historical_data_preserved: true,
        install_hint: None,
    },
    // 5. context (token packer)
    CanonicalReplacementRoute {
        route_id: "context",
        legacy_module: "context",
        legacy_cli_prefix: Some(&["data", "context"]),
        legacy_rpc_prefix: None,
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.context-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("context.budget_tokens"),
        alternate_routes: &[],
        payload_adapter: "data_context_to_budget_v1: maps text/items/max_tokens into observe_delta {operation: \"context.budget_tokens\", payload: {...}}",
        output_adapter: "decapod.official.context.token-budget.v1 (grants_readiness=false)",
        error_mapping: "ERR_CONTEXT_* -> ValidationError(CONTEXT_PACK_ERROR)",
        rationale: "Replaces the `tiktoken-rs` BPE packer removed from the slim kernel with deterministic offline token budgeting in `official.context-pack@1.0.0` (`context.budget_tokens`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.context-pack --version 1.0.0"),
    },
    // 6. lcm
    CanonicalReplacementRoute {
        route_id: "lcm",
        legacy_module: "lcm",
        legacy_cli_prefix: Some(&["context", "lcm"]),
        legacy_rpc_prefix: Some("lcm."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.context-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("context.compact_transcript"),
        alternate_routes: &[],
        payload_adapter: "lcm_to_compact_transcript_v1: maps transcript turns and token budget into observe_delta {operation: \"context.compact_transcript\", payload: {...}}",
        output_adapter: "decapod.official.context.transcript-compaction.v1 (grants_readiness=false)",
        error_mapping: "ERR_CONTEXT_* -> ValidationError(LCM_COMPACTION_ERROR)",
        rationale: "Lossless Context Management transcript compaction maps explicitly to `official.context-pack@1.0.0` (`context.compact_transcript`); historical LCM tables remain readable offline.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.context-pack --version 1.0.0"),
    },
    // 7. map_ops
    CanonicalReplacementRoute {
        route_id: "map_ops",
        legacy_module: "map_ops",
        legacy_cli_prefix: Some(&["data", "map"]),
        legacy_rpc_prefix: Some("map."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.context-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("context.map_transform"),
        alternate_routes: &[],
        payload_adapter: "map_ops_to_map_transform_v1: maps records/rules into observe_delta {operation: \"context.map_transform\", payload: {...}}",
        output_adapter: "decapod.official.context.map-transform.v1 (grants_readiness=false)",
        error_mapping: "ERR_CONTEXT_* -> ValidationError(MAP_TRANSFORM_ERROR)",
        rationale: "Structured map transform operations map explicitly to `official.context-pack@1.0.0` (`context.map_transform`) with zero external model calls in the slim kernel.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.context-pack --version 1.0.0"),
    },
    // 8. internalize
    CanonicalReplacementRoute {
        route_id: "internalize",
        legacy_module: "internalize",
        legacy_cli_prefix: Some(&["context", "internalize"]),
        legacy_rpc_prefix: Some("internalize."),
        indirect_callers: &["src/decapod/core/validate.rs (lightweight manifest check)"],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.context-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("context.assemble_capsule"),
        alternate_routes: &[],
        payload_adapter: "internalize_to_assemble_capsule_v1: maps source entries and priority weights into observe_delta {operation: \"context.assemble_capsule\", payload: {...}}",
        output_adapter: "decapod.official.context.capsule.v1 (grants_readiness=false)",
        error_mapping: "ERR_CONTEXT_* -> ValidationError(CONTEXT_CAPSULE_ERROR)",
        rationale: "Context adapter capsule assembly maps to `official.context-pack@1.0.0` (`context.assemble_capsule`); lightweight manifest existence validation remains Ring-0 in `validate.rs`.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.context-pack --version 1.0.0"),
    },
    // 9. cron
    CanonicalReplacementRoute {
        route_id: "cron",
        legacy_module: "cron",
        legacy_cli_prefix: Some(&["auto", "cron"]),
        legacy_rpc_prefix: Some("cron."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.fleet-ops"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("fleet.preview_schedule_policy"),
        alternate_routes: &[],
        payload_adapter: "cron_to_schedule_preview_v1: maps schedule policy/timezone/window into observe_delta {operation: \"fleet.preview_schedule_policy\", payload: {...}}",
        output_adapter: "decapod.official.fleet-schedule-preview.v1 (grants_readiness=false)",
        error_mapping: "ERR_SCHEDULE_* -> ValidationError(FLEET_SCHEDULE_ERROR)",
        rationale: "Scheduled job calendar/DST preview maps explicitly to `official.fleet-ops@1.0.0` (`fleet.preview_schedule_policy`), preserving INV-DAEMONLESS read-only semantics.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.fleet-ops --version 1.0.0"),
    },
    // 10. reflex
    CanonicalReplacementRoute {
        route_id: "reflex",
        legacy_module: "reflex",
        legacy_cli_prefix: Some(&["auto", "reflex"]),
        legacy_rpc_prefix: Some("reflex."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.fleet-ops"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("fleet.evaluate_event_burst"),
        alternate_routes: &[],
        payload_adapter: "reflex_to_event_burst_v1: maps event burst records and trigger policies into observe_delta {operation: \"fleet.evaluate_event_burst\", payload: {...}}",
        output_adapter: "decapod.official.fleet-event-burst.v1 (grants_readiness=false)",
        error_mapping: "ERR_EVENT_* -> ValidationError(FLEET_EVENT_ERROR)",
        rationale: "Event-driven reflex automation rules map explicitly to `official.fleet-ops@1.0.0` (`fleet.evaluate_event_burst` and `fleet.normalize_external_event`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.fleet-ops --version 1.0.0"),
    },
    // 11. workflow
    CanonicalReplacementRoute {
        route_id: "workflow",
        legacy_module: "workflow",
        legacy_cli_prefix: Some(&["auto", "workflow"]),
        legacy_rpc_prefix: Some("workflow."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.fleet-ops"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("fleet.propose_continuation"),
        alternate_routes: &[],
        payload_adapter: "workflow_to_continuation_v1: maps step state/cursor/generation into observe_delta {operation: \"fleet.propose_continuation\", payload: decapod.continuation-observation.v1}",
        output_adapter: "decapod.continuation-proposal.v1 (grants_readiness=false)",
        error_mapping: "ERR_CONTINUATION_* -> ValidationError(FLEET_CONTINUATION_ERROR)",
        rationale: "Multi-step workflow continuation planning maps explicitly to `official.fleet-ops@1.0.0` (`fleet.propose_continuation` / `fleet.plan_parallel_partition`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.fleet-ops --version 1.0.0"),
    },
    // 12. decide (interactive decision trees; historical reads remain Ring-0 via core::decide_compat)
    CanonicalReplacementRoute {
        route_id: "decide",
        legacy_module: "decide",
        legacy_cli_prefix: Some(&["decide"]),
        legacy_rpc_prefix: Some("decide."),
        indirect_callers: &["src/decapod/core/decide_compat.rs (read-only historical replay)"],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.formal-verify"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("formal.synthesize_obligations"),
        alternate_routes: &[],
        payload_adapter: "decide_to_obligations_v1: maps decision predicates/invariants into observe_delta {operation: \"formal.synthesize_obligations\", payload: {...}}",
        output_adapter: "decapod.official.formal.obligations.v1 (grants_readiness=false)",
        error_mapping: "ERR_FORMAL_* -> ValidationError(FORMAL_OBLIGATION_ERROR)",
        rationale: "Interactive decision obligation synthesis moves to `official.formal-verify@1.0.0` (`formal.synthesize_obligations`); all historical adopted decisions remain readable offline in Ring-0 via `core::decide_compat`.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.formal-verify --version 1.0.0"),
    },
    // 13. aptitude
    CanonicalReplacementRoute {
        route_id: "aptitude",
        legacy_module: "aptitude",
        legacy_cli_prefix: Some(&["data", "aptitude"]),
        legacy_rpc_prefix: Some("aptitude."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.memory-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("memory.correction_guidance"),
        alternate_routes: &[],
        payload_adapter: "aptitude_to_correction_guidance_v1: maps observation/preference history into observe_delta {operation: \"memory.correction_guidance\", payload: {...}}",
        output_adapter: "decapod.official.memory.correction-guidance.v1 (grants_readiness=false)",
        error_mapping: "ERR_MEMORY_* -> ValidationError(MEMORY_PACK_ERROR)",
        rationale: "Behavioral observation/correction learning maps explicitly to `official.memory-pack@1.0.0` (`memory.correction_guidance`); historical aptitude DB records remain preserved offline.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.memory-pack --version 1.0.0"),
    },
    // 14. ambient_learning (indirect caller — NO CLI prefix!)
    CanonicalReplacementRoute {
        route_id: "ambient_learning",
        legacy_module: "ambient_learning",
        legacy_cli_prefix: None,
        legacy_rpc_prefix: None,
        indirect_callers: &[
            "src/decapod/core/todo.rs::resolve_orientation_knowledge",
            "src/decapod/core/rpc.rs::AmbientKnowledgePacket",
            "src/decapod/lib.rs (orientation enrichment)",
        ],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.memory-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("memory.correction_guidance"),
        alternate_routes: &[],
        payload_adapter: "ambient_learning_to_memory_guidance_v1: maps task scope and pinned memory snapshot into observe_delta {operation: \"memory.correction_guidance\", payload: {...}}",
        output_adapter: "decapod.official.memory.correction-guidance.v1 (advisory optional enrichment; grants_readiness=false)",
        error_mapping: "Missing optional binary degrades cleanly to absent/empty optional enrichment without blocking Ring-0 todo/orientation; runtime denial surfaces MARKET_AUTHORIZATION_DENIED",
        rationale: "Audited indirect caller: slim kernel orientation and todo flows execute offline without `ambient_learning`; optional correction/reading-set enrichment routes explicitly to `official.memory-pack@1.0.0` (`memory.correction_guidance` / `memory.hindsight_free_reading_set`).",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.memory-pack --version 1.0.0"),
    },
    // 15. knowledge_outcome (indirect caller — NO CLI prefix!)
    CanonicalReplacementRoute {
        route_id: "knowledge_outcome",
        legacy_module: "knowledge_outcome",
        legacy_cli_prefix: None,
        legacy_rpc_prefix: None,
        indirect_callers: &["historical .decapod/data/knowledge_outcome_observations.jsonl replay"],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.memory-pack"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("memory.trace_shared_source"),
        alternate_routes: &[],
        payload_adapter: "knowledge_outcome_to_trace_shared_source_v1: maps pinned citation graph and outcome references into observe_delta {operation: \"memory.trace_shared_source\", payload: {...}}",
        output_adapter: "decapod.official.memory.shared-source-trace.v1 (grants_readiness=false)",
        error_mapping: "ERR_MEMORY_* -> ValidationError(MEMORY_ATTRIBUTION_ERROR); historical JSONL stays readable offline without optional binaries",
        rationale: "Audited indirect caller: citation and shared-source withdrawal attribution moves explicitly to `official.memory-pack@1.0.0` (`memory.trace_shared_source` / `memory.resolve_batch`), while core local knowledge storage (`plugins::knowledge`) stays Ring-0.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.memory-pack --version 1.0.0"),
    },
    // 16. archive
    CanonicalReplacementRoute {
        route_id: "archive",
        legacy_module: "archive",
        legacy_cli_prefix: Some(&["data", "archive"]),
        legacy_rpc_prefix: Some("archive."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::OfficialPlugin,
        official_plugin_id: Some("official.audit-vault"),
        official_plugin_version: Some("1.0.0"),
        supported_targets: OFFICIAL_PLUGIN_SUPPORTED_TARGETS,
        rpc_method: Some("observe_delta"),
        operation: Some("audit.create_handoff"),
        alternate_routes: ARCHIVE_ALTERNATES,
        payload_adapter: "archive_to_audit_handoff_v1: maps audience, artifact digests, and retention metadata into observe_delta {operation: \"audit.create_handoff\", payload: {...}}",
        output_adapter: "decapod.official.audit.handoff.v1 (grants_readiness=false)",
        error_mapping: "ERR_AUDIT_* -> ValidationError(AUDIT_VAULT_ERROR)",
        rationale: "Audience-scoped evidence bundle/archive packaging maps to `official.audit-vault@1.0.0` (`audit.create_handoff`), with free engineering handoffs available via `official.handoff@1.0.0` (`handoff.compile`). Existing local archive directories remain readable offline.",
        historical_data_preserved: true,
        install_hint: Some("decapod plugin install official.audit-vault --version 1.0.0"),
    },
    // 17. primitives — explicitly retired
    CanonicalReplacementRoute {
        route_id: "primitives",
        legacy_module: "primitives",
        legacy_cli_prefix: Some(&["data", "primitives"]),
        legacy_rpc_prefix: Some("primitives."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::ExplicitlyRetired,
        official_plugin_id: None,
        official_plugin_version: None,
        supported_targets: &[],
        rpc_method: None,
        operation: None,
        alternate_routes: &[],
        payload_adapter: "retired:none",
        output_adapter: "retired:none",
        error_mapping: "RETIRED_LEGACY_SURFACE: use Ring-0 `decapod data schema --deterministic` and `.decapod/managed/specs/*.md`",
        rationale: "Markdown primitive export has no distinct domain operation among the 12 Official Plugins and is superseded by native Ring-0 schema introspection (`decapod data schema`) and living specs.",
        historical_data_preserved: true,
        install_hint: None,
    },
    // 18. feedback — explicitly retired
    CanonicalReplacementRoute {
        route_id: "feedback",
        legacy_module: "feedback",
        legacy_cli_prefix: Some(&["govern", "feedback"]),
        legacy_rpc_prefix: Some("feedback."),
        indirect_callers: &[],
        disposition: ReplacementDisposition::ExplicitlyRetired,
        official_plugin_id: None,
        official_plugin_version: None,
        supported_targets: &[],
        rpc_method: None,
        operation: None,
        alternate_routes: &[],
        payload_adapter: "retired:none",
        output_adapter: "retired:none",
        error_mapping: "RETIRED_LEGACY_SURFACE: record governed reasoning in `decapod govern trajectory` or project knowledge in `.decapod/memoria/`",
        rationale: "Unstructured operator preference collector is explicitly retired; governance lessons and project memory belong in Ring-0 trajectories and project-local Memoria.",
        historical_data_preserved: true,
        install_hint: None,
    },
    // 19. heartbeat — deleted deprecated alias with Ring-0 replacement
    CanonicalReplacementRoute {
        route_id: "heartbeat",
        legacy_module: "heartbeat",
        legacy_cli_prefix: Some(&["heartbeat"]),
        legacy_rpc_prefix: None,
        indirect_callers: &[],
        disposition: ReplacementDisposition::Ring0Kernel,
        official_plugin_id: None,
        official_plugin_version: None,
        supported_targets: &[],
        rpc_method: None,
        operation: None,
        alternate_routes: &[],
        payload_adapter: "ring0_replacement: `decapod govern health summary` and `decapod todo heartbeat`",
        output_adapter: "Ring-0 health summary / todo lease heartbeat",
        error_mapping: "DEPRECATED_COMMAND_REMOVED",
        rationale: "Dead zero-caller legacy command removed; superseded by Ring-0 `decapod govern health summary` and `decapod todo heartbeat`.",
        historical_data_preserved: true,
        install_hint: None,
    },
];

/// Resolved execution route for a legacy CLI command or RPC operation after
/// applying any explicit `[plugins.provider_overrides]` from `.decapod/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedPluginRoute {
    pub route_id: String,
    pub legacy_module: String,
    pub requested_surface: String,
    pub disposition: ReplacementDisposition,
    pub official_plugin_id: Option<String>,
    pub official_plugin_version: Option<String>,
    pub rpc_method: Option<String>,
    pub operation: Option<String>,
    pub payload_adapter: String,
    pub output_adapter: String,
    pub error_mapping: String,
    pub override_applied: bool,
    pub install_hint: Option<String>,
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedPluginDiagnostic {
    pub schema: String,
    pub code: String,
    pub plugin_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub disposition: ReplacementDisposition,
    pub module_name: String,
    pub requested_surface: String,
    pub status: String,
    pub historical_data_preserved: bool,
    pub summary: String,
    pub migration_steps: Vec<String>,
    pub rollback_command: String,
}

fn apply_override(
    route: &CanonicalReplacementRoute,
    requested_surface: String,
    provider_overrides: &BTreeMap<String, String>,
) -> ResolvedPluginRoute {
    if let Some(override_plugin) = provider_overrides
        .get(route.route_id)
        .or_else(|| provider_overrides.get(route.legacy_module))
    {
        let trimmed = override_plugin.trim();
        if let Some(alt) = route
            .alternate_routes
            .iter()
            .find(|a| a.official_plugin_id == trimmed)
        {
            return ResolvedPluginRoute {
                route_id: route.route_id.to_string(),
                legacy_module: route.legacy_module.to_string(),
                requested_surface,
                disposition: ReplacementDisposition::OfficialPlugin,
                official_plugin_id: Some(alt.official_plugin_id.to_string()),
                official_plugin_version: Some(alt.official_plugin_version.to_string()),
                rpc_method: Some(alt.rpc_method.to_string()),
                operation: Some(alt.operation.to_string()),
                payload_adapter: alt.payload_adapter.to_string(),
                output_adapter: alt.output_adapter.to_string(),
                error_mapping: alt.error_mapping.to_string(),
                override_applied: true,
                install_hint: Some(format!(
                    "decapod plugin install {} --version {}",
                    alt.official_plugin_id, alt.official_plugin_version
                )),
                rationale: alt.distinction_rationale.to_string(),
            };
        }
    }

    ResolvedPluginRoute {
        route_id: route.route_id.to_string(),
        legacy_module: route.legacy_module.to_string(),
        requested_surface,
        disposition: route.disposition,
        official_plugin_id: route.official_plugin_id.map(str::to_string),
        official_plugin_version: route.official_plugin_version.map(str::to_string),
        rpc_method: route.rpc_method.map(str::to_string),
        operation: route.operation.map(str::to_string),
        payload_adapter: route.payload_adapter.to_string(),
        output_adapter: route.output_adapter.to_string(),
        error_mapping: route.error_mapping.to_string(),
        override_applied: false,
        install_hint: route.install_hint.map(str::to_string),
        rationale: route.rationale.to_string(),
    }
}

/// Resolve an extracted CLI invocation against [`CANONICAL_REPLACEMENT_ROUTES`].
/// Returns `None` for Ring-0 commands (including `decapod govern watcher run` and
/// `decapod eval`) or unrecognized commands.
pub fn resolve_canonical_cli_route(
    args: &[String],
    provider_overrides: &BTreeMap<String, String>,
) -> Option<ResolvedPluginRoute> {
    let non_flags: Vec<&str> = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect();

    for route in CANONICAL_REPLACEMENT_ROUTES {
        // Ring-0 live commands like `govern watcher` / `govern watcher run` are
        // compiled into the CLI and must NOT be intercepted as extracted errors
        // (except deprecated `heartbeat`, and extended non-`run` watcher subcommands
        // such as `govern watcher daemon` which route to optional `decapod.plugin.watcher`).
        if route.legacy_module == "watcher" {
            if let Some(tokens) = route.legacy_cli_prefix
                && non_flags.len() >= tokens.len()
                && non_flags[..tokens.len()] == *tokens
            {
                let sub = non_flags.get(tokens.len()).copied();
                if sub.is_none() || sub == Some("run") {
                    continue;
                }
                return Some(ResolvedPluginRoute {
                    route_id: "watcher_extended".to_string(),
                    legacy_module: "watcher".to_string(),
                    requested_surface: format!("decapod {}", tokens.join(" ")),
                    disposition: ReplacementDisposition::OfficialPlugin,
                    official_plugin_id: Some("decapod.plugin.watcher".to_string()),
                    official_plugin_version: Some("1.0.0".to_string()),
                    rpc_method: Some("observe_delta".to_string()),
                    operation: Some("watcher.extended".to_string()),
                    payload_adapter: "watcher_extended_v1".to_string(),
                    output_adapter: "decapod.plugin.watcher.report.v1 (grants_readiness=false)"
                        .to_string(),
                    error_mapping: "OPTIONAL_PLUGIN_NOT_INSTALLED".to_string(),
                    override_applied: false,
                    install_hint: Some("decapod plugin install decapod.plugin.watcher".to_string()),
                    rationale: "Extended `decapod govern watcher` subcommands were extracted from the slim kernel (one-shot `decapod govern watcher run` remains built-in).".to_string(),
                });
            }
            continue;
        }
        if route.disposition == ReplacementDisposition::Ring0Kernel
            && route.legacy_module != "heartbeat"
        {
            continue;
        }
        if let Some(tokens) = route.legacy_cli_prefix
            && non_flags.len() >= tokens.len()
            && non_flags[..tokens.len()] == *tokens
        {
            let surface = format!("decapod {}", tokens.join(" "));
            return Some(apply_override(route, surface, provider_overrides));
        }
    }
    None
}

/// Resolve an extracted legacy RPC operation against [`CANONICAL_REPLACEMENT_ROUTES`].
/// Explicit prefix matching ONLY against audited legacy RPC namespaces — never
/// guesses Official Plugin names by prefix coincidence!
pub fn resolve_canonical_rpc_route(
    op: &str,
    provider_overrides: &BTreeMap<String, String>,
) -> Option<ResolvedPluginRoute> {
    for route in CANONICAL_REPLACEMENT_ROUTES {
        if let Some(prefix) = route.legacy_rpc_prefix
            && op.starts_with(prefix)
        {
            let mut resolved = apply_override(route, format!("rpc:{op}"), provider_overrides);
            // Explicit sub-operation mapping for QA regression comparison.
            if route.route_id == "eval"
                && (op == "eval.regression" || op == "eval.compare")
                && !resolved.override_applied
            {
                resolved.operation = Some("qa.regression_score".to_string());
            }
            return Some(resolved);
        }
    }
    None
}

/// Build an explicit `decapod.plugin.rpc.v1` `observe_delta` / `observe_graph`
/// parameter object from CLI arguments for a resolved canonical route.
/// Expects optional `--params <JSON>` or `--input <PATH>` (strictly validated JSON;
/// zero implicit synthesis or prefix guessing).
pub fn adapt_cli_args_to_plugin_rpc_params(
    route: &ResolvedPluginRoute,
    raw_args: &[String],
) -> Result<serde_json::Value, String> {
    let operation = route.operation.as_deref().ok_or_else(|| {
        format!(
            "ROUTE_NOT_DISPATCHABLE: `{}` has no plugin operation target",
            route.route_id
        )
    })?;

    let mut payload: Option<serde_json::Value> = None;
    let mut i = 1;
    while i < raw_args.len() {
        if raw_args[i] == "--params" {
            let val = raw_args
                .get(i + 1)
                .ok_or_else(|| "ROUTE_ADAPTER_MISSING_PARAMS_VALUE".to_string())?;
            payload = Some(
                serde_json::from_str(val)
                    .map_err(|e| format!("ROUTE_ADAPTER_INVALID_PARAMS_JSON: {e}"))?,
            );
            i += 2;
            continue;
        }
        if let Some(rest) = raw_args[i].strip_prefix("--params=") {
            payload = Some(
                serde_json::from_str(rest)
                    .map_err(|e| format!("ROUTE_ADAPTER_INVALID_PARAMS_JSON: {e}"))?,
            );
            i += 1;
            continue;
        }
        if raw_args[i] == "--input" {
            let path = raw_args
                .get(i + 1)
                .ok_or_else(|| "ROUTE_ADAPTER_MISSING_INPUT_PATH".to_string())?;
            let raw = std::fs::read_to_string(path)
                .map_err(|e| format!("ROUTE_ADAPTER_INPUT_READ_FAILED: {e}"))?;
            payload = Some(
                serde_json::from_str(&raw)
                    .map_err(|e| format!("ROUTE_ADAPTER_INVALID_INPUT_JSON: {e}"))?,
            );
            i += 2;
            continue;
        }
        i += 1;
    }

    let inner = payload.unwrap_or_else(|| serde_json::json!({}));
    // If caller already wrapped `{operation, payload}`, preserve inner payload while
    // pinning the exact canonical route operation (never allowing silent hijack).
    let normalized_payload = match inner {
        serde_json::Value::Object(ref map)
            if map.contains_key("operation") && map.contains_key("payload") =>
        {
            map.get("payload")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}))
        }
        other => other,
    };

    Ok(serde_json::json!({
        "payload_schema": "decapod.official.operation.v1",
        "operation": operation,
        "payload": normalized_payload,
    }))
}

/// Adapt a legacy Decapod RPC payload into the exact `decapod.plugin.rpc.v1`
/// operation envelope expected by the mapped Official Plugin binary.
pub fn adapt_legacy_rpc_to_plugin_rpc_params(
    route: &ResolvedPluginRoute,
    params: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let operation = route.operation.as_deref().ok_or_else(|| {
        format!(
            "ROUTE_NOT_DISPATCHABLE: `{}` has no plugin operation target",
            route.route_id
        )
    })?;
    let payload = match params {
        serde_json::Value::Object(map)
            if map.contains_key("operation") && map.contains_key("payload") =>
        {
            map.get("payload")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}))
        }
        serde_json::Value::Null => serde_json::json!({}),
        other => other.clone(),
    };
    Ok(serde_json::json!({
        "payload_schema": "decapod.official.operation.v1",
        "operation": operation,
        "payload": payload,
    }))
}

/// Inspect raw CLI argv tokens (excluding argv[0] and global flags) and return
/// a typed canonical migration diagnostic when the user invoked an extracted or
/// retired command without an admitted replacement plugin installed.
pub fn diagnose_extracted_cli_args(args: &[String]) -> Option<ExtractedPluginDiagnostic> {
    let resolved = resolve_canonical_cli_route(args, &BTreeMap::new())?;
    Some(build_diagnostic_from_route(&resolved))
}

/// Diagnose an RPC operation belonging to an extracted or retired legacy
/// surface using the explicit Canonical Replacement Route Table.
pub fn diagnose_extracted_rpc_op(op: &str) -> Option<ExtractedPluginDiagnostic> {
    let resolved = resolve_canonical_rpc_route(op, &BTreeMap::new())?;
    Some(build_diagnostic_from_route(&resolved))
}

pub fn build_diagnostic_from_route(route: &ResolvedPluginRoute) -> ExtractedPluginDiagnostic {
    match route.disposition {
        ReplacementDisposition::Ring0Kernel => ExtractedPluginDiagnostic {
            schema: EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA.to_string(),
            code: if route.legacy_module == "heartbeat" {
                "DEPRECATED_COMMAND_REMOVED".to_string()
            } else {
                "RING0_KERNEL_COMMAND".to_string()
            },
            plugin_id: "decapod.kernel.ring0".to_string(),
            plugin_version: None,
            rpc_method: None,
            operation: None,
            disposition: ReplacementDisposition::Ring0Kernel,
            module_name: route.legacy_module.clone(),
            requested_surface: route.requested_surface.clone(),
            status: if route.legacy_module == "heartbeat" {
                "removed_deprecated".to_string()
            } else {
                "ring0_kernel".to_string()
            },
            historical_data_preserved: true,
            summary: route.rationale.clone(),
            migration_steps: vec![
                "Use `decapod govern health summary` for health status.".to_string(),
                "Use `decapod todo heartbeat` for explicit task liveness updates.".to_string(),
            ],
            rollback_command: "decapod govern health summary".to_string(),
        },
        ReplacementDisposition::ExplicitlyRetired => ExtractedPluginDiagnostic {
            schema: EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA.to_string(),
            code: "RETIRED_LEGACY_SURFACE".to_string(),
            plugin_id: "retired".to_string(),
            plugin_version: None,
            rpc_method: None,
            operation: None,
            disposition: ReplacementDisposition::ExplicitlyRetired,
            module_name: route.legacy_module.clone(),
            requested_surface: route.requested_surface.clone(),
            status: "explicitly_retired".to_string(),
            historical_data_preserved: true,
            summary: route.rationale.clone(),
            migration_steps: vec![
                route.error_mapping.clone(),
                "Existing historical records in `.decapod/` remain preserved and readable offline."
                    .to_string(),
            ],
            rollback_command: "decapod doctor".to_string(),
        },
        ReplacementDisposition::OfficialPlugin => {
            let pid = route
                .official_plugin_id
                .clone()
                .unwrap_or_else(|| "official.unknown".to_string());
            let ver = route
                .official_plugin_version
                .clone()
                .unwrap_or_else(|| "1.0.0".to_string());
            let method = route
                .rpc_method
                .clone()
                .unwrap_or_else(|| "observe_delta".to_string());
            let op = route.operation.clone().unwrap_or_default();
            let install_cmd = route
                .install_hint
                .clone()
                .unwrap_or_else(|| format!("decapod plugin install {pid} --version {ver}"));
            ExtractedPluginDiagnostic {
                schema: EXTRACTED_PLUGIN_DIAGNOSTIC_SCHEMA.to_string(),
                code: "OPTIONAL_PLUGIN_NOT_INSTALLED".to_string(),
                plugin_id: pid.clone(),
                plugin_version: Some(ver.clone()),
                rpc_method: Some(method.clone()),
                operation: Some(op.clone()),
                disposition: ReplacementDisposition::OfficialPlugin,
                module_name: route.legacy_module.clone(),
                requested_surface: route.requested_surface.clone(),
                status: "extracted_optional_plugin".to_string(),
                historical_data_preserved: true,
                summary: route.rationale.clone(),
                migration_steps: vec![
                    format!(
                        "Install `{pid}@{ver}` via `{install_cmd}` and invoke `{method}` operation `{op}` through `decapod.plugin.rpc.v1`."
                    ),
                    format!(
                        "Or run directly after installation: `decapod plugin run {pid} {method} --operation {op} --params '<JSON>'`."
                    ),
                    "Ordinary governed work (intent, worktree custody, local Memoria sidecar, prompt safety `decapod eval`, offline `decapod govern watcher run`, policy, validation, receipts, replay) works offline in the slim kernel without optional plugins.".to_string(),
                ],
                rollback_command: install_cmd,
            }
        }
    }
}

pub fn format_extracted_diagnostic_error(diag: &ExtractedPluginDiagnostic) -> String {
    let json = serde_json::to_string_pretty(diag).unwrap_or_else(|_| "{}".to_string());
    format!("{}: {}\n{}", diag.code, diag.summary, json)
}

pub fn is_legacy_bundled_plugins_enabled() -> bool {
    false
}

pub fn is_bundled_constitution_enabled() -> bool {
    crate::core::assets::is_bundled_constitution_enabled()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_covers_all_28_historical_plugin_modules() {
        assert_eq!(PLUGIN_MODULE_CLASSIFICATION.len(), 28);
        let ring0 = PLUGIN_MODULE_CLASSIFICATION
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
        // 9 original Ring-0 + offline one-shot `watcher` = 10 compiled in slim kernel.
        assert_eq!(ring0, 10);
        assert_eq!(extracted, 17);
        assert_eq!(deleted, 1);
    }

    #[test]
    fn canonical_route_table_covers_all_legacy_modules_and_forbids_legacy_plugin_hints() {
        // 18 baseline optional modules + heartbeat = 19 audited route rows.
        assert_eq!(CANONICAL_REPLACEMENT_ROUTES.len(), 19);
        for r in CANONICAL_REPLACEMENT_ROUTES {
            if let Some(pid) = r.official_plugin_id {
                assert!(
                    pid.starts_with("official."),
                    "canonical plugin_id must be exact `official.*`, found `{pid}`"
                );
                assert!(r.official_plugin_version.is_some());
                assert!(matches!(
                    r.rpc_method,
                    Some("observe_delta" | "observe_graph")
                ));
                assert!(r.operation.is_some_and(|op| !op.is_empty()));
            }
            if let Some(hint) = r.install_hint {
                assert!(!hint.contains("decapod.plugin."));
                assert!(hint.starts_with("decapod plugin install official."));
            }
        }
    }

    #[test]
    fn extracted_cli_and_rpc_diagnostics_resolve_exact_official_routes_and_preserve_watcher() {
        // Offline one-shot `govern watcher run` stays Ring-0 (NOT intercepted as extracted).
        let watcher_args: Vec<String> = ["decapod", "govern", "watcher", "run"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(diagnose_extracted_cli_args(&watcher_args).is_none());

        // `qa selective-test` maps explicitly to official.qa-suite qa.selective_test_plan,
        // and honors explicit provider override to official.fleet-ops fleet.plan_selective_tests.
        let sel_args: Vec<String> = ["decapod", "qa", "selective-test"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let default_sel = diagnose_extracted_cli_args(&sel_args).expect("selective-test diag");
        assert_eq!(default_sel.plugin_id, "official.qa-suite");
        assert_eq!(
            default_sel.operation.as_deref(),
            Some("qa.selective_test_plan")
        );
        assert_eq!(
            default_sel.rollback_command,
            "decapod plugin install official.qa-suite --version 1.0.0"
        );

        let mut overrides = BTreeMap::new();
        overrides.insert(
            "selective_test".to_string(),
            "official.fleet-ops".to_string(),
        );
        let overridden =
            resolve_canonical_cli_route(&sel_args, &overrides).expect("overridden route");
        assert!(overridden.override_applied);
        assert_eq!(
            overridden.official_plugin_id.as_deref(),
            Some("official.fleet-ops")
        );
        assert_eq!(
            overridden.operation.as_deref(),
            Some("fleet.plan_selective_tests")
        );

        // `qa eval` -> official.qa-suite qa.evaluate_rubric
        let qa_eval_args: Vec<String> = ["decapod", "qa", "eval", "status"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let diag = diagnose_extracted_cli_args(&qa_eval_args).expect("qa eval diagnostic");
        assert_eq!(diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
        assert_eq!(diag.plugin_id, "official.qa-suite");
        assert_eq!(diag.operation.as_deref(), Some("qa.evaluate_rubric"));

        // `lcm.ingest` -> official.context-pack context.compact_transcript
        let rpc_diag = diagnose_extracted_rpc_op("lcm.ingest").expect("lcm rpc diagnostic");
        assert_eq!(rpc_diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
        assert_eq!(rpc_diag.plugin_id, "official.context-pack");
        assert_eq!(
            rpc_diag.operation.as_deref(),
            Some("context.compact_transcript")
        );

        let watcher_ext_args: Vec<String> = ["decapod", "govern", "watcher", "daemon"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let watcher_diag = diagnose_extracted_cli_args(&watcher_ext_args)
            .expect("extended watcher subcommand must route to optional plugin");
        assert_eq!(watcher_diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
        assert_eq!(watcher_diag.plugin_id, "decapod.plugin.watcher");

        // `qa gatling` -> explicitly retired
        let gatling_args: Vec<String> = ["decapod", "qa", "gatling"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let gatling_diag = diagnose_extracted_cli_args(&gatling_args).expect("gatling diagnostic");
        assert_eq!(gatling_diag.code, "RETIRED_LEGACY_SURFACE");
        assert_eq!(
            gatling_diag.disposition,
            ReplacementDisposition::ExplicitlyRetired
        );
    }
}
