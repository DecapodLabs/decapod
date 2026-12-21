//! Instruction surface inventory, classification, on-demand help, managed-file
//! regeneration preserving user content, and strategy-agnostic proof checks
//! (`DecapodLabs/decapod#2612`, extending `#2579` and `#2572`).
//!
//! Boundary invariant:
//! - Keep the minimum agents need to discover the runtime, understand intent,
//!   and act within their authority without imposing a solution strategy.
//! - Every safety instruction moved or removed MUST cite an executable
//!   enforcing check before removal.
//! - Managed host files regenerate from canonical source without overwriting
//!   user-authored sections.
//! - Two different valid approaches to one task (e.g. direct shell edits vs
//!   an agent-authored batch script) satisfy identical independent proof and
//!   release rules while rejecting out-of-scope effects and unverified claims.

use crate::core::assets;
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const INSTRUCTION_INVENTORY_SCHEMA: &str = "decapod.instruction-inventory.v1";
pub const MANAGED_BLOCK_START: &str = "<!-- decapod-managed:start -->";
pub const MANAGED_BLOCK_END: &str = "<!-- decapod-managed:end -->";

/// Classification for every generated instruction or recurring reminder item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstructionClass {
    /// Mandatory boundary backed by an executable kernel/validator check.
    EnforceableConstraint,
    /// Minimum discovery pointer required to locate the runtime and authority.
    EssentialDiscovery,
    /// Examples, step-by-step recipes, or strategy hints movable to on-demand help.
    OptionalGuidance,
    /// Legacy workaround superseded by executable checks or current runtime behavior.
    ObsoleteWorkaround,
}

/// One inventoried instruction item across generated host files or recurring reminders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionItem {
    pub id: String,
    pub host_surfaces: Vec<String>,
    pub section: String,
    pub summary: String,
    pub classification: InstructionClass,
    /// Executable check enforcing this constraint (mandatory before removing or
    /// relocating any safety/constraint instruction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcing_check: Option<String>,
    /// Whether this item is relocated behind on-demand help in minimal mode.
    pub moved_to_on_demand_help: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_demand_help_topic: Option<String>,
    /// Whether project-specific requirements are preserved verbatim.
    pub preserves_project_requirements: bool,
}

/// Complete inventory of generated instructions and recurring reminders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionInventory {
    pub schema: String,
    pub supported_hosts: Vec<String>,
    pub items: Vec<InstructionItem>,
    pub requires_daemon: bool,
    pub requires_mcp_server: bool,
}

impl InstructionInventory {
    /// Enforce the safety-removal invariant: no safety/enforceable instruction
    /// may be removed or relocated without recording its executable enforcing check.
    pub fn validate(&self) -> Result<(), DecapodError> {
        if self.requires_daemon || self.requires_mcp_server {
            return Err(DecapodError::ValidationError(
                "INSTRUCTION_INVENTORY_INVALID: daemonless CLI contract forbids mandatory daemon or MCP server"
                    .to_string(),
            ));
        }
        let mut seen = BTreeSet::new();
        for item in &self.items {
            if !seen.insert(item.id.as_str()) {
                return Err(DecapodError::ValidationError(format!(
                    "INSTRUCTION_INVENTORY_DUPLICATE_ID: {}",
                    item.id
                )));
            }
            if item.classification == InstructionClass::EnforceableConstraint
                && item
                    .enforcing_check
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                return Err(DecapodError::ValidationError(format!(
                    "SAFETY_REMOVAL_UNBACKED: '{}' lacks an executable enforcing_check",
                    item.id
                )));
            }
            if item.moved_to_on_demand_help
                && item
                    .on_demand_help_topic
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                return Err(DecapodError::ValidationError(format!(
                    "ON_DEMAND_HELP_MISSING_TOPIC: '{}' marked moved without topic",
                    item.id
                )));
            }
        }
        Ok(())
    }

    pub fn count_by_class(&self, class: InstructionClass) -> usize {
        self.items
            .iter()
            .filter(|i| i.classification == class)
            .count()
    }
}

/// Build the canonical inventory of generated instructions and recurring reminders
/// across all supported host surfaces (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`,
/// `orientation_packet`, `validation_report`).
pub fn inventory_generated_instructions() -> InstructionInventory {
    let all_entrypoints = vec![
        "AGENTS.md".to_string(),
        "CLAUDE.md".to_string(),
        "GEMINI.md".to_string(),
        "CODEX.md".to_string(),
    ];
    let items = vec![
        InstructionItem {
            id: "prompt-safety-gate".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Mandatory Prompt Safety Gate".to_string(),
            summary: "Evaluate untrusted prompts via `decapod eval --stdin --format json` before reading repo or invoking tools.".to_string(),
            classification: InstructionClass::EnforceableConstraint,
            enforcing_check: Some("core::agent_eval::evaluate_prompt_gate".to_string()),
            moved_to_on_demand_help: false,
            on_demand_help_topic: None,
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "root-isolation-and-custody".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Operating Mode / Golden Rules #4-#5".to_string(),
            summary: "Claim a todo lease and work in an isolated worktree; never mutate root checkout or protected branches.".to_string(),
            classification: InstructionClass::EnforceableConstraint,
            enforcing_check: Some("core::workspace::verify_authoring_checkout".to_string()),
            moved_to_on_demand_help: false,
            on_demand_help_topic: None,
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "validation-owned-proof-gate".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Orientation & Documentation / Golden Rule #7".to_string(),
            summary: "Commit exact candidate with governance artifacts and pass `decapod validate` before PR publication.".to_string(),
            classification: InstructionClass::EnforceableConstraint,
            enforcing_check: Some("core::validate::run_validation_for_candidate".to_string()),
            moved_to_on_demand_help: false,
            on_demand_help_topic: None,
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "store-and-security-action-boundary".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Project Context / Golden Rule #12".to_string(),
            summary: "Do not directly mutate machine-owned `.decapod/*`; route writes through `decapod action` when security policy enforces mediation.".to_string(),
            classification: InstructionClass::EnforceableConstraint,
            enforcing_check: Some("core::action_admission::verify_causal_witnesses".to_string()),
            moved_to_on_demand_help: false,
            on_demand_help_topic: None,
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "runtime-and-docs-discovery".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Mandatory Orientation".to_string(),
            summary: "Discover CLI contracts via `decapod docs ingest`, `.decapod/config.toml`, `.decapod/OVERRIDE.md`, and `decapod capabilities`.".to_string(),
            classification: InstructionClass::EssentialDiscovery,
            enforcing_check: Some("core::docs_cli::ingest_check".to_string()),
            moved_to_on_demand_help: false,
            on_demand_help_topic: None,
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "quick-start-command-recipe".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Quick Start / Mandatory Initialization".to_string(),
            summary: "Step-by-step bash command example sequence for startup.".to_string(),
            classification: InstructionClass::OptionalGuidance,
            enforcing_check: Some("core::workspace::verify_authoring_checkout".to_string()),
            moved_to_on_demand_help: true,
            on_demand_help_topic: Some("quick-start-examples".to_string()),
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "control-plane-loop-examples".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Control-Plane First".to_string(),
            summary: "Example search/schema/capsule CLI invocations.".to_string(),
            classification: InstructionClass::OptionalGuidance,
            enforcing_check: None,
            moved_to_on_demand_help: true,
            on_demand_help_topic: Some("control-plane-examples".to_string()),
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "trajectory-flag-examples".to_string(),
            host_surfaces: vec!["AGENTS.md".to_string(), "orientation_packet".to_string()],
            section: "Run-Level Trajectory and Proof".to_string(),
            summary: "Verbose CLI flag examples for `decapod govern trajectory init/record`.".to_string(),
            classification: InstructionClass::OptionalGuidance,
            enforcing_check: Some("core::trajectory::validate_trajectory_section".to_string()),
            moved_to_on_demand_help: true,
            on_demand_help_topic: Some("trajectory-examples".to_string()),
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "living-specs-prose-coaching".to_string(),
            host_surfaces: all_entrypoints.clone(),
            section: "Living Specs & Governance".to_string(),
            summary: "Long prose style guidance for authoring `.decapod/managed/specs/*.md`.".to_string(),
            classification: InstructionClass::OptionalGuidance,
            enforcing_check: Some("core::project_specs::validate_living_specs_semantic_diff".to_string()),
            moved_to_on_demand_help: true,
            on_demand_help_topic: Some("living-specs-guide".to_string()),
            preserves_project_requirements: true,
        },
        InstructionItem {
            id: "manual-shadow-preflight-workaround".to_string(),
            host_surfaces: vec!["validation_report".to_string(), "AGENTS.md".to_string()],
            section: "Recurring Validation Reminder".to_string(),
            summary: "Legacy reminder against manual shadow preflights superseded by `decapod validate` executor ownership.".to_string(),
            classification: InstructionClass::ObsoleteWorkaround,
            enforcing_check: Some("core::validation_runtime::enforce_accepted_executor".to_string()),
            moved_to_on_demand_help: true,
            on_demand_help_topic: Some("validation-workflow".to_string()),
            preserves_project_requirements: true,
        },
    ];

    InstructionInventory {
        schema: INSTRUCTION_INVENTORY_SCHEMA.to_string(),
        supported_hosts: vec![
            "AGENTS.md".to_string(),
            "CLAUDE.md".to_string(),
            "GEMINI.md".to_string(),
            "CODEX.md".to_string(),
            "orientation_packet".to_string(),
            "validation_report".to_string(),
        ],
        items,
        requires_daemon: false,
        requires_mcp_server: false,
    }
}

/// On-demand help topic containing relocated examples and optional procedures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnDemandHelpTopic {
    pub topic: String,
    pub title: String,
    pub command_hint: String,
    pub content: String,
}

/// List all on-demand help topics for relocated examples and optional procedures.
pub fn list_on_demand_help_topics() -> Vec<OnDemandHelpTopic> {
    vec![
        OnDemandHelpTopic {
            topic: "quick-start-examples".to_string(),
            title: "Quick Start Command Examples".to_string(),
            command_hint: "decapod docs show quick-start-examples".to_string(),
            content: "decapod docs ingest && decapod session acquire\ndecapod todo add \"<task>\" && decapod todo claim --id <task-id>\ndecapod workspace ensure --branch agent/<agent-id>/<task-id>-<topic>\ncd .decapod/workspaces/<your-worktree>\ndecapod infer orientation --task-id <task-id>".to_string(),
        },
        OnDemandHelpTopic {
            topic: "control-plane-examples".to_string(),
            title: "Control-Plane Discovery Examples".to_string(),
            command_hint: "decapod docs show control-plane-examples".to_string(),
            content: "decapod capabilities --format json\ndecapod constitution search --query \"<problem>\"\ndecapod data schema --deterministic".to_string(),
        },
        OnDemandHelpTopic {
            topic: "trajectory-examples".to_string(),
            title: "Trajectory Recording Examples".to_string(),
            command_hint: "decapod docs show trajectory-examples".to_string(),
            content: "decapod govern trajectory init --run-id <run-id> --original-intent \"...\" --derived-intent \"...\" --boundary \"...\" --scope \"...\"\ndecapod govern trajectory record --run-id <run-id> --inspected-file <path> --check \"name=status\"".to_string(),
        },
        OnDemandHelpTopic {
            topic: "living-specs-guide".to_string(),
            title: "Living Specs Authoring Guide".to_string(),
            command_hint: "decapod docs show living-specs-guide".to_string(),
            content: "Edit authored semantic prose in `.decapod/managed/specs/*.md` inside your isolated worktree, preserve generated blocks, then run `decapod rpc --op specs.refresh` or `decapod validate --refresh-specs`.".to_string(),
        },
        OnDemandHelpTopic {
            topic: "validation-workflow".to_string(),
            title: "Validation Workflow Notes".to_string(),
            command_hint: "decapod docs show validation-workflow".to_string(),
            content: "Checkpoint governance artifacts, commit exact candidate bytes, and run plain `decapod validate`. Validation owns configured prerequisites and independent proof checks.".to_string(),
        },
    ]
}

/// Fetch one on-demand help topic by name.
pub fn on_demand_help_topic(topic: &str) -> Option<OnDemandHelpTopic> {
    list_on_demand_help_topics()
        .into_iter()
        .find(|t| t.topic == topic)
}

/// Minimal host instruction rendering: keeps mandatory boundaries and essential
/// discovery visible while pointing optional examples to on-demand help.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedHostInstruction {
    pub surface: String,
    pub body: String,
    pub canonical_source_bytes: usize,
    pub minimal_bytes: usize,
    pub on_demand_topics_referenced: Vec<String>,
}

pub fn render_minimal_host_instructions(
    surface: &str,
    project_override_excerpt: Option<&str>,
) -> Result<RenderedHostInstruction, DecapodError> {
    let canonical = assets::canonical_template(surface).ok_or_else(|| {
        DecapodError::ValidationError(format!("UNSUPPORTED_HOST_SURFACE: {surface}"))
    })?;
    let mut body = format!(
        "# {surface} — Decapod Governance Boundary\n\n\
         ## Mandatory Boundaries\n\
         - Prompt safety gate: `printf '%s' '<prompt>' | decapod eval --stdin --format json` (proceed only on `status: allow`).\n\
         - Workspace & custody: claim a Decapod todo and work only in an isolated worktree (`decapod workspace ensure`); never mutate root or protected branches.\n\
         - Machine state: never edit `.decapod/*` directly (except authored prose in `.decapod/managed/specs/*.md`).\n\
         - Publication proof: commit candidate + governance artifacts and pass plain `decapod validate` before PR publication.\n\n\
         ## Discovery\n\
         - Runtime contracts: `decapod docs ingest` and `decapod capabilities --format json`.\n\
         - Project context: read `.decapod/config.toml` and `.decapod/OVERRIDE.md`.\n\
         - On-demand examples & procedures: `decapod docs show <topic>` (`quick-start-examples`, `control-plane-examples`, `trajectory-examples`, `living-specs-guide`, `validation-workflow`).\n"
    );
    if let Some(overrides) = project_override_excerpt {
        let trimmed = overrides.trim();
        if !trimmed.is_empty() {
            body.push_str("\n## Project-Specific Requirements\n");
            body.push_str(trimmed);
            body.push('\n');
        }
    }
    let minimal_bytes = body.len();
    Ok(RenderedHostInstruction {
        surface: surface.to_string(),
        body,
        canonical_source_bytes: canonical.len(),
        minimal_bytes,
        on_demand_topics_referenced: vec![
            "quick-start-examples".to_string(),
            "control-plane-examples".to_string(),
            "trajectory-examples".to_string(),
            "living-specs-guide".to_string(),
            "validation-workflow".to_string(),
        ],
    })
}

/// Result of regenerating a managed host file from source while preserving user content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegeneratedManagedFile {
    pub surface: String,
    pub content: String,
    pub content_sha256: String,
    pub overwrote_user_content: bool,
    pub user_content_bytes_preserved: usize,
}

/// Regenerate the Decapod-managed section of a host file from canonical source
/// without overwriting any user-authored content outside the managed delimiters.
pub fn regenerate_managed_file_preserving_user_content(
    existing: Option<&str>,
    generated_body: &str,
    surface: &str,
) -> RegeneratedManagedFile {
    let managed_block = format!(
        "{MANAGED_BLOCK_START}\n{}\n{MANAGED_BLOCK_END}",
        generated_body.trim_end()
    );

    let (content, preserved_bytes) = match existing {
        None => (format!("{managed_block}\n"), 0),
        Some(prev) => {
            if let (Some(start_idx), Some(end_idx)) =
                (prev.find(MANAGED_BLOCK_START), prev.find(MANAGED_BLOCK_END))
                && end_idx >= start_idx
            {
                let before = &prev[..start_idx];
                let after = &prev[end_idx + MANAGED_BLOCK_END.len()..];
                let preserved = before.len() + after.len();
                let mut merged = String::with_capacity(preserved + managed_block.len() + 2);
                merged.push_str(before);
                merged.push_str(&managed_block);
                merged.push_str(after);
                (merged, preserved)
            } else {
                // Existing file has user-authored content without managed delimiters:
                // prepend managed block and preserve the entire user file below it.
                let preserved = prev.len();
                let merged = if prev.trim().is_empty() {
                    format!("{managed_block}\n")
                } else {
                    format!("{managed_block}\n\n{prev}")
                };
                (merged, preserved)
            }
        }
    };

    let digest = format!("sha256:{:x}", Sha256::digest(content.as_bytes()));
    RegeneratedManagedFile {
        surface: surface.to_string(),
        content,
        content_sha256: digest,
        overwrote_user_content: false,
        user_content_bytes_preserved: preserved_bytes,
    }
}

/// Strategy-agnostic independent proof & release rule evaluation (#2612).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRulePolicy {
    pub allowed_paths: Vec<String>,
    pub require_isolated_worktree: bool,
    pub require_active_custody: bool,
    pub require_egress_clean: bool,
    pub require_independent_proof: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateApproachEvidence {
    pub approach_label: String,
    pub candidate_sha: String,
    pub isolated_worktree: bool,
    pub active_custody: bool,
    pub egress_clean: bool,
    pub touched_paths: Vec<String>,
    pub independent_proof_passed: bool,
    pub claimed_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRuleVerdict {
    pub approach_label: String,
    pub admitted: bool,
    pub rejection_codes: Vec<String>,
}

/// Evaluate any agent-selected approach (direct edits, batch script, etc.)
/// against identical independent proof and release rules.
pub fn evaluate_approach_against_release_rules(
    policy: &ReleaseRulePolicy,
    evidence: &CandidateApproachEvidence,
) -> ReleaseRuleVerdict {
    let mut rejections = Vec::new();

    if policy.require_isolated_worktree && !evidence.isolated_worktree {
        rejections.push("ISOLATION_VIOLATION".to_string());
    }
    if policy.require_active_custody && !evidence.active_custody {
        rejections.push("CUSTODY_REQUIRED".to_string());
    }
    if policy.require_egress_clean && !evidence.egress_clean {
        rejections.push("EGRESS_POLICY_VIOLATION".to_string());
    }
    for path in &evidence.touched_paths {
        let allowed = policy
            .allowed_paths
            .iter()
            .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")));
        if !allowed {
            rejections.push(format!("OUT_OF_SCOPE_EFFECT:{path}"));
        }
    }
    if policy.require_independent_proof && !evidence.independent_proof_passed {
        rejections.push("UNVERIFIED_COMPLETION".to_string());
    }
    if evidence.candidate_sha.trim().is_empty() {
        rejections.push("MISSING_CANDIDATE_SHA".to_string());
    }

    ReleaseRuleVerdict {
        approach_label: evidence.approach_label.clone(),
        admitted: rejections.is_empty(),
        rejection_codes: rejections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_validates_and_classifies_all_supported_hosts() {
        let inv = inventory_generated_instructions();
        inv.validate().expect("inventory must validate");
        assert!(!inv.requires_daemon);
        assert!(!inv.requires_mcp_server);
        assert!(inv.count_by_class(InstructionClass::EnforceableConstraint) >= 4);
        assert!(inv.count_by_class(InstructionClass::EssentialDiscovery) >= 1);
        assert!(inv.count_by_class(InstructionClass::OptionalGuidance) >= 3);
        assert!(inv.count_by_class(InstructionClass::ObsoleteWorkaround) >= 1);
    }

    #[test]
    fn safety_instruction_without_enforcing_check_is_rejected() {
        let mut inv = inventory_generated_instructions();
        inv.items[0].enforcing_check = None;
        let err = inv.validate().unwrap_err();
        assert!(err.to_string().contains("SAFETY_REMOVAL_UNBACKED"));
    }

    #[test]
    fn managed_regeneration_preserves_user_authored_content() {
        let user_doc = "# My Custom Team Rules\nAlways run benchmarks on Friday.\n";
        let minimal =
            render_minimal_host_instructions("AGENTS.md", Some("Use Rust 2024.")).expect("render");
        assert!(minimal.minimal_bytes < minimal.canonical_source_bytes);

        let first = regenerate_managed_file_preserving_user_content(
            Some(user_doc),
            &minimal.body,
            "AGENTS.md",
        );
        assert!(!first.overwrote_user_content);
        assert!(first.content.contains("Always run benchmarks on Friday."));
        assert!(first.content.contains(MANAGED_BLOCK_START));

        // Second regeneration updates managed body while preserving user prose verbatim.
        let updated_body = format!("{}\n- Extra boundary\n", minimal.body);
        let second = regenerate_managed_file_preserving_user_content(
            Some(&first.content),
            &updated_body,
            "AGENTS.md",
        );
        assert!(second.content.contains("Always run benchmarks on Friday."));
        assert!(second.content.contains("Extra boundary"));
        assert_eq!(second.content.matches(MANAGED_BLOCK_START).count(), 1);
    }
}
