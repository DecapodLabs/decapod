//! CLI struct definitions for the Decapod command-line interface.
//!
//! All clap-derived types live here. Dispatch logic lives in `dispatch/`.

use crate::core::{constitution_cli, docs_cli, flight_recorder, obligation, todo, workunit};
use crate::plan_governance;
use crate::plugins::{container, doctor, federation, health, policy, verify};

use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

#[derive(Parser, Debug)]
#[clap(
    name = "decapod",
    version = env!("CARGO_PKG_VERSION"),
    about = "Decapod is the daemonless, local-first control plane that agents call on demand to turn intent into context, then context into explicit specifications before inference, enforce boundaries, and produce proof-backed completion across concurrent multi-agent work. 🦀"
)]
pub(crate) struct Cli {
    /// Run in first-class headless / non-interactive mode (equivalent to DECAPOD_HEADLESS=1):
    /// disables TTY prompts, forces structured JSON diagnostics, and emits typed
    /// `decapod.headless-escalation.v1` envelopes with exit code 42 on `human_decision` / `blocked`.
    #[clap(long, global = true)]
    pub headless: bool,

    #[clap(subcommand)]
    pub command: Command,
}

#[derive(clap::Args, Debug)]
pub(crate) struct ValidateCli {
    /// Store to validate: 'user' (blank-slate semantics) or 'repo' (dogfood backlog).
    #[clap(long, default_value = "repo")]
    pub store: String,
    /// Output format: 'text' or 'json'.
    #[clap(long, default_value = "text")]
    pub format: String,
    /// Print per-gate timing information.
    #[clap(long, short = 'v')]
    pub verbose: bool,
    /// Automatically refresh specs when staleness is detected
    #[clap(long)]
    pub refresh_specs: bool,
    /// Enable projection-consistency validation for Decapod-managed governance surfaces
    #[clap(long)]
    pub projections: bool,
    /// Prepare a private same-workbranch handoff; remains non-ready until CI completes.
    #[clap(long, conflicts_with = "snapshot_resume")]
    pub snapshot_prepare: bool,
    /// Resume the exact workspace branch commit named by a private handoff file.
    #[clap(long, value_name = "HANDOFF")]
    pub snapshot_resume: Option<std::path::PathBuf>,
    /// Verify the exact host-pushed workspace commit and write a private handoff; remains non-ready.
    #[clap(
        long,
        value_name = "SERVER_S",
        requires = "snapshot_resume",
        conflicts_with = "provider_artifacts"
    )]
    pub snapshot_adopt: Option<String>,
    /// Raw provider artifacts for independent ID, digest and execution verification.
    #[clap(long, value_name = "DIRECTORY", requires = "snapshot_resume")]
    pub provider_artifacts: Option<std::path::PathBuf>,
    /// Independently signed external proof carrier envelope outside the checkout (#2272).
    #[clap(long, value_name = "FILE")]
    pub carrier_proof: Option<std::path::PathBuf>,
    /// Explicitly decline local validation under a reviewed repository RBAC
    /// exception. Does not create a passing proof or publication readiness.
    #[clap(long, requires = "bypass_reason")]
    pub bypass_validation: bool,
    /// Human-reviewed explanation, recorded in the append-only audit stream.
    #[clap(long = "bypass-reason", requires = "bypass_validation")]
    pub bypass_reason: Option<String>,
    /// Scope `repo.pr-readiness.v1` local proof to a reviewed deployment target slice.
    #[clap(long, value_name = "TARGET")]
    pub target: Option<String>,
    /// Run fast local pre-build structural and completeness checks without building or running tests (#1047).
    /// Reports scope=pre_build and publication_ready=false; never substitutes for full validation.
    #[clap(long = "pre-build")]
    pub pre_build: bool,
    /// Run the deterministic mechanical clarity validator (#1097, #1365) on durable governance artifacts.
    #[clap(long)]
    pub clarity: bool,
    /// Mechanical clarity profile: 'ste-lite' (default), 'ste-strict', or 'custom'.
    #[clap(long, value_name = "PROFILE", requires = "clarity")]
    pub profile: Option<String>,
    /// Wait for a host-local validation slot via daemonless OS flock before validating (#2846).
    /// Also enabled automatically when DECAPOD_VALIDATE_MAX_LOCAL_SLOTS is set.
    #[clap(long = "wait-for-slot")]
    pub wait_for_slot: bool,
    /// Maximum concurrent host-local validation slots when --wait-for-slot is enabled (>= 1, default 1) (#2846).
    #[clap(long = "max-local-slots", value_name = "N")]
    pub max_local_slots: Option<usize>,
}

#[derive(clap::Args, Debug)]
pub(crate) struct AgentEvalCli {
    /// Prompt text to evaluate. Prefer --stdin when the prompt is untrusted.
    #[clap(long, conflicts_with = "stdin")]
    pub prompt: Option<String>,
    /// Read the untrusted prompt from stdin without interpreting it as shell input.
    #[clap(long, conflicts_with = "prompt")]
    pub stdin: bool,
    /// Output format: 'json' or 'text'.
    #[clap(long, default_value = "json", value_parser = ["json", "text"])]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct CapabilitiesCli {
    /// Output format: 'json' or 'text'.
    #[clap(long, default_value = "text")]
    pub format: String,
    /// Opt in to bounded optional capability hints (#2769; suppressed in CI/headless).
    #[clap(long = "include-optional")]
    pub include_optional: bool,
    /// Optional capability contract inspection subcommands.
    #[clap(subcommand)]
    pub command: Option<CapabilitiesCommand>,
}

#[derive(Subcommand, Debug)]
pub(crate) enum CapabilitiesCommand {
    /// Dismiss an optional capability hint for the current user (`*` dismisses all, #2769).
    Dismiss {
        /// Capability ID to dismiss (or `*` for all hints).
        capability_id: String,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Restore a previously dismissed optional capability hint for the current user (#2769).
    Undismiss {
        /// Capability ID to restore.
        capability_id: String,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Inspect composed service capability contracts for drift without mutating repository state.
    Contracts {
        /// Include the multi-repository Decapod -> Dactyl -> Propodus compatibility fixture and traces.
        #[clap(long)]
        fixture: bool,
        /// Optional path to a JSON capability contract file to evaluate against accepted policy.
        #[clap(long)]
        contract: Option<PathBuf>,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Inspect the versioned Local vs Cloud logical operation and evidence parity matrix without mutating state.
    Parity {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct WorkspaceCli {
    #[clap(subcommand)]
    pub command: WorkspaceCommand,
}

/// Publication mode for `decapod workspace publish` (#1064).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspacePublishMode {
    /// Publish the governed workspace's full approved change set.
    #[default]
    Full,
    /// Publish governance and living-spec artifacts only (refuses mixed implementation diffs).
    #[clap(name = "governance-only")]
    GovernanceOnly,
}

#[derive(Subcommand, Debug)]
pub(crate) enum WorkspaceCommand {
    /// Ensure an isolated workspace exists (create if needed)
    Ensure {
        /// Branch name. Mandatory: MUST contain the claimed Todo ID (e.g. agent/<agent-id>/feat_01ks...) or hash.
        #[clap(long)]
        branch: Option<String>,
        /// Use a container for the workspace
        #[clap(long)]
        container: bool,
    },
    /// Show current workspace status
    Status,
    /// Inspect effective authority and workspace prerequisites without mutation (#1071)
    #[clap(visible_alias = "effective-state")]
    Diagnose {
        #[clap(long)]
        json: bool,
        /// Output format: text or json (equivalent to --json when set to json).
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[clap(long)]
        offline: bool,
        #[clap(long)]
        pr: Option<u64>,
        #[clap(long, default_value = "workspace.publish")]
        operation: String,
    },
    /// Publish workspace changes as a patch/PR bundle (#1064)
    Publish {
        /// Title for the change
        #[clap(long)]
        title: Option<String>,
        /// Description for the change
        #[clap(long)]
        description: Option<String>,
        /// Explicit target PR number to verify and reuse (same-branch, non-forced contract).
        #[clap(long)]
        pr: Option<u64>,
        /// Explicit target branch name assertion (must match current workspace branch).
        #[clap(long)]
        branch: Option<String>,
        /// Publication scope mode: full approved change set or governance-only artifacts.
        #[clap(long, value_enum, default_value_t = WorkspacePublishMode::Full)]
        mode: WorkspacePublishMode,
        /// Compute and return the exact publication plan without mutating git, remote, or PRs.
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Reverify the exact validated workspace branch commit immediately before PR creation.
        #[clap(long, value_name = "HANDOFF")]
        snapshot_resume: Option<std::path::PathBuf>,
        /// Raw artifacts; every provider identity and digest is independently reverified.
        #[clap(long, value_name = "DIRECTORY", requires = "snapshot_resume")]
        provider_artifacts: Option<std::path::PathBuf>,
    },
    /// Prune stale/unused agent workspaces
    Prune {
        /// Force removal of worktrees with local changes
        #[clap(long)]
        force: bool,
    },
    /// Prune clean, merged, unleased Decapod-managed local worktrees (#2845)
    #[clap(name = "prune-merged")]
    PruneMerged {
        /// Report every inspected worktree classification and reclaimable bytes without deleting anything
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Output format: 'text' or 'json'
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Attach an externally provisioned Git worktree into Decapod authoring custody (#2215)
    Attach {
        /// Actively claimed Decapod task ID to bind to this worktree
        #[clap(long = "task-id")]
        task_id: String,
        /// Optional non-authoritative external correlation reference (never confers authority)
        #[clap(long = "external-ref")]
        external_ref: Option<String>,
    },
    /// Release Decapod authoring custody for an externally provisioned worktree without deleting files or branches (#2215)
    Detach,
    /// Garbage-collect merged workspaces and expired build scratch (#2034)
    Gc {
        /// Compute exact reclamation decisions without mutating disk or ledger
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Apply eligible reclamations (default is dry-run unless --apply is set)
        #[clap(long)]
        apply: bool,
        /// Only consider candidates modified on or before YYYY-MM-DD (UTC)
        #[clap(long, value_name = "YYYY-MM-DD")]
        before: Option<String>,
        /// Output machine-readable JSON
        #[clap(long)]
        json: bool,
        /// Include explicit operator review plan for pre-receipt LegacyUnverified directories
        #[clap(long = "legacy-plan")]
        legacy_plan: bool,
        /// Include finished task-scoped BuildScratch directories
        #[clap(long = "include-scratch")]
        include_scratch: bool,
        /// Force flag (never bypasses identity, ownership, custody, Cloud unresolved state, or unique unpublished work)
        #[clap(long)]
        force: bool,
    },
    /// Report physical byte accounting and storage amplification by category (#2035)
    Storage {
        /// Output machine-readable JSON
        #[clap(long)]
        json: bool,
    },
    /// Preview or deterministically recover managed spec projection and governance conflicts against the accepted base (#2108)
    Reconcile {
        /// Preview reconciliation conflicts without mutating Git objects, index, or working tree (default unless --apply is set)
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Apply deterministic projection-only reconciliation against the accepted base
        #[clap(long)]
        apply: bool,
        /// Record a governed merge checkpoint and create the merge commit after --apply succeeds
        #[clap(long, requires = "apply")]
        commit: bool,
        /// Explicit base branch or ref to reconcile against (defaults to configured repo base branch)
        #[clap(long = "base-branch")]
        base_branch: Option<String>,
        /// Optional explicit checkpoint ID to use with --commit
        #[clap(long = "checkpoint-id", requires = "commit")]
        checkpoint_id: Option<String>,
        /// Output machine-readable JSON
        #[clap(long)]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct RpcCli {
    /// Operation to perform
    #[clap(long)]
    pub op: Option<String>,
    /// JSON parameters
    #[clap(long)]
    pub params: Option<String>,
    /// Read request from stdin instead of command line
    #[clap(long)]
    pub stdin: bool,
    /// Serve the transport-neutral RPC profile over authenticated HTTP.
    #[clap(long)]
    pub http_server: bool,
    /// HTTP bind address. Loopback is required unless --allow-remote is set.
    #[clap(long, default_value = "127.0.0.1:7331")]
    pub listen: String,
    /// Bearer token for the optional HTTP transport. May also be supplied by DECAPOD_HTTP_TOKEN.
    #[clap(long)]
    pub auth_token: Option<String>,
    /// Explicitly allow binding beyond loopback.
    #[clap(long)]
    pub allow_remote: bool,
    /// Maximum HTTP request body size.
    #[clap(long, default_value_t = 1_048_576)]
    pub max_body_bytes: usize,
}

// ===== Grouped Command Structures =====

#[derive(clap::Args, Debug)]
pub(crate) struct InitGroupCli {
    #[clap(subcommand)]
    pub command: Option<InitCommand>,
    /// Directory to initialize (defaults to current working directory).
    #[clap(short, long)]
    pub dir: Option<PathBuf>,
    /// Create this project directory if needed, enter it for initialization, and scaffold there.
    #[clap(long)]
    pub project_dir: Option<PathBuf>,
    /// Overwrite existing files by archiving them under `<dir>/.decapod_archive/`.
    #[clap(long)]
    pub force: bool,
    /// Re-open the existing initialization questionnaire while preserving current settings as defaults.
    #[clap(long)]
    pub refresh: bool,
    /// Show what would change without writing files.
    #[clap(long)]
    pub dry_run: bool,
    /// Generate project specs docs scaffolding under `.decapod/managed/specs/` (enabled by default).
    #[clap(long = "no-specs", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub specs: bool,
    /// Generate GitHub Action workflow for project validation (enabled by default).
    #[clap(long = "no-ci", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub ci: bool,
    /// Preferred diagram notation for generated `.decapod/managed/specs/ARCHITECTURE.md`.

    #[clap(long, value_enum, default_value_t = InitDiagramStyle::Ascii)]
    pub diagram_style: InitDiagramStyle,
    /// Force creation of all 4 entrypoint files (AGENTS.md, CLAUDE.md, GEMINI.md, CODEX.md).
    #[clap(long)]
    pub all: bool,
    /// Support non-interactive agent initialization for proof-gated flows.
    #[clap(long)]
    pub proof: bool,
    /// Create only CLAUDE.md entrypoint file.
    #[clap(long)]
    pub claude: bool,
    /// Create only GEMINI.md entrypoint file.
    #[clap(long)]
    pub gemini: bool,
    /// Create only CODEX.md entrypoint file.
    #[clap(long)]
    pub cdx_ep: bool,
    /// Create only AGENTS.md entrypoint file.
    #[clap(long)]
    pub agents: bool,
    /// Seed product name for generated specs (non-interactive safe).
    #[clap(long)]
    pub product_name: Option<String>,
    /// Seed product summary/outcome for generated specs (non-interactive safe).
    #[clap(long)]
    pub product_summary: Option<String>,
    /// Seed architecture direction for generated specs (non-interactive safe).
    #[clap(long)]
    pub architecture_direction: Option<String>,
    /// Seed product type for generated specs (e.g. service_or_library/application).
    #[clap(long)]
    pub product_type: Option<String>,
    /// Seed done criteria for generated specs (non-interactive safe).
    #[clap(long)]
    pub done_criteria: Option<String>,
    /// Seed primary languages (repeatable and/or comma-separated).
    #[clap(long = "primary-language", value_delimiter = ',')]
    pub primary_languages: Vec<String>,
    /// Seed detected surfaces (repeatable and/or comma-separated).
    #[clap(long = "surface", value_delimiter = ',')]
    pub detected_surfaces: Vec<String>,
    /// Seed declared capabilities (repeatable and/or comma-separated).
    #[clap(
        long = "declared-capability",
        alias = "capability",
        value_delimiter = ','
    )]
    pub declared_capabilities: Vec<String>,
    /// Enable container workspaces (enabled by default).
    ///
    /// WARNING: Disabling container workspaces is only safe for single-agent workflows.
    /// Multi-agent concurrent runs require container isolation to prevent environment
    /// corruption and race conditions. Only disable if you are the only agent working
    /// in this repository.
    #[clap(long = "no-container-workspaces", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub container_workspaces: bool,
    /// Protect repository-relative paths from agent mutations (repeatable/comma-separated).
    #[clap(long = "protected-path", value_delimiter = ',')]
    pub protected_paths: Vec<String>,
    /// Approval classifier names to enable (repeatable/comma-separated).
    #[clap(long = "approval-category", value_delimiter = ',')]
    pub approval_categories: Vec<String>,
    /// Configure the local isolation mode: worktree or container.
    #[clap(long, value_enum)]
    pub isolation_mode: Option<IsolationMode>,
    /// Configure accepted security enforcement profile: cooperative, host_mediated, or oci_confined.
    #[clap(long, value_enum)]
    pub security_profile: Option<SecurityEnforcementProfile>,
    /// External tracker provider metadata (for example, beads).
    #[clap(long)]
    pub tracker_provider: Option<String>,
    /// External tracker project metadata (non-secret).
    #[clap(long)]
    pub tracker_project: Option<String>,
    /// External tracker URL metadata (non-secret).
    #[clap(long)]
    pub tracker_url: Option<String>,
    /// Repository-relative context source (repeatable/comma-separated).
    #[clap(long = "declared-context-source", value_delimiter = ',')]
    pub declared_context_sources: Vec<String>,
    /// Proof command in `name=command` form (repeatable/comma-separated).
    #[clap(long = "proof-command", value_delimiter = ',')]
    pub proof_commands: Vec<String>,
    /// Require optional Laya readiness decisions after deterministic validation passes.
    /// Omission preserves the existing setting; runtime/model setup is separate.
    #[clap(long, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set)]
    pub laya_decisions: Option<bool>,
    /// Select Buildkite workspace-branch validation (false: native Decapod).
    /// Both providers execute the full required proof suite; omission preserves existing settings.
    #[clap(long, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set)]
    pub validation_buildkite_preflights: Option<bool>,
    /// Storage backend: 'local' (Decapod Local Git-native `<repo>.decapod` Memoria sidecar, default; aliases 'state', 'sidecar'), 'darkmatter' (Pro hosted account required, alias 'cloud'), or 'sqlite' (explicit legacy SQLite `.decapod/data/decapod.db` opt-in).
    ///
    /// Decapod Local stores multi-agent state, knowledge, and orchestration in a sibling `<parent>/<repo>.decapod` Git repository powered by `memoria-core` plus host-local Plane 4 `witnesses.db`, creating zero `.decapod/data/decapod.db` files and requiring no account.
    /// Darkmatter records non-secret hosted intent in `.decapod/config.toml`;
    /// init starts or resumes managed sign-in through Dactyl and reports readiness only after service confirmation.
    /// Legacy SQLite (`--backend sqlite`) stores governed state locally in `.decapod/data/decapod.db` for pre-migration compatibility and verified `decapod state rollback`.
    #[clap(long, value_enum, default_value_t = BackendType::Local)]
    pub backend: BackendType,
    /// Explicitly restart an interrupted cloud sign-in or refresh without
    /// replaying a one-time request whose outcome is unknown.
    #[clap(long)]
    pub restart_cloud_signin: bool,
    /// Explicitly request local Git repository initialization (the default unless --no-git is set).
    #[clap(long = "git", action = clap::ArgAction::SetTrue)]
    pub git: bool,
    /// Skip local Git repository initialization.
    #[clap(long = "no-git", action = clap::ArgAction::SetTrue)]
    pub no_git: bool,
}

#[derive(Subcommand, Debug)]
pub(crate) enum InitCommand {
    /// Remove all Decapod files from repository
    Clean {
        /// Directory to clean (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
    },
    /// Apply explicit init options (non-interactive).
    #[clap(alias = "wtih")]
    With(Box<InitWithCli>),
}

#[derive(clap::Args, Debug, Clone)]
pub(crate) struct InitWithCli {
    /// Directory to initialize (defaults to current working directory).
    #[clap(short, long)]
    pub dir: Option<PathBuf>,
    /// Create this project directory if needed, enter it for initialization, and scaffold there.
    #[clap(long)]
    pub project_dir: Option<PathBuf>,
    /// Overwrite existing files by archiving them under `<dir>/.decapod_archive/`.
    #[clap(long)]
    pub force: bool,
    /// Internal refresh marker used by the top-level interactive init flow.
    #[clap(skip)]
    pub refresh: bool,
    /// Show what would change without writing files.
    #[clap(long)]
    pub dry_run: bool,
    /// Force creation of all 4 entrypoint files (AGENTS.md, CLAUDE.md, GEMINI.md, CODEX.md).
    #[clap(long)]
    pub all: bool,
    /// Support non-interactive agent initialization for proof-gated flows.
    #[clap(long)]
    pub proof: bool,
    /// Create only CLAUDE.md entrypoint file.
    #[clap(long)]
    pub claude: bool,
    /// Create only GEMINI.md entrypoint file.
    #[clap(long)]
    pub gemini: bool,
    /// Create only CODEX.md entrypoint file.
    #[clap(long)]
    pub cdx_ep: bool,
    /// Create only AGENTS.md entrypoint file.
    #[clap(long)]
    pub agents: bool,
    /// Generate project specs docs scaffolding under `.decapod/managed/specs/` (enabled by default).
    #[clap(long = "no-specs", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub specs: bool,
    /// Generate GitHub Action workflow for project validation (enabled by default).
    #[clap(long = "no-ci", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub ci: bool,
    /// Preferred diagram notation for generated `.decapod/managed/specs/ARCHITECTURE.md`.

    #[clap(long, value_enum, default_value_t = InitDiagramStyle::Ascii)]
    pub diagram_style: InitDiagramStyle,
    /// Seed product name for generated specs (non-interactive safe).
    #[clap(long)]
    pub product_name: Option<String>,
    /// Seed product summary/outcome for generated specs (non-interactive safe).
    #[clap(long)]
    pub product_summary: Option<String>,
    /// Seed architecture direction for generated specs (non-interactive safe).
    #[clap(long)]
    pub architecture_direction: Option<String>,
    /// Seed product type for generated specs (e.g. service_or_library/application).
    #[clap(long)]
    pub product_type: Option<String>,
    /// Seed done criteria for generated specs (non-interactive safe).
    #[clap(long)]
    pub done_criteria: Option<String>,
    /// Seed primary languages (repeatable and/or comma-separated).
    #[clap(long = "primary-language", value_delimiter = ',')]
    pub primary_languages: Vec<String>,
    /// Seed detected surfaces (repeatable and/or comma-separated).
    #[clap(long = "surface", value_delimiter = ',')]
    pub detected_surfaces: Vec<String>,
    /// Seed declared capabilities (repeatable and/or comma-separated).
    #[clap(
        long = "declared-capability",
        alias = "capability",
        value_delimiter = ','
    )]
    pub declared_capabilities: Vec<String>,
    /// Enable container workspaces (enabled by default).
    ///
    /// WARNING: Disabling container workspaces is only safe for single-agent workflows.
    /// Multi-agent concurrent runs require container isolation to prevent environment
    /// corruption and race conditions. Only disable if you are the only agent working
    /// in this repository.
    #[clap(long = "no-container-workspaces", action = clap::ArgAction::SetFalse, default_value_t = true)]
    pub container_workspaces: bool,
    /// Protect repository-relative paths from agent mutations (repeatable/comma-separated).
    #[clap(long = "protected-path", value_delimiter = ',')]
    pub protected_paths: Vec<String>,
    /// Approval classifier names to enable (repeatable/comma-separated).
    #[clap(long = "approval-category", value_delimiter = ',')]
    pub approval_categories: Vec<String>,
    /// Configure the local isolation mode: worktree or container.
    #[clap(long, value_enum)]
    pub isolation_mode: Option<IsolationMode>,
    /// Configure accepted security enforcement profile: cooperative, host_mediated, or oci_confined.
    #[clap(long, value_enum)]
    pub security_profile: Option<SecurityEnforcementProfile>,
    /// External tracker provider metadata (for example, beads).
    #[clap(long)]
    pub tracker_provider: Option<String>,
    /// External tracker project metadata (non-secret).
    #[clap(long)]
    pub tracker_project: Option<String>,
    /// External tracker URL metadata (non-secret).
    #[clap(long)]
    pub tracker_url: Option<String>,
    /// Repository-relative context source (repeatable/comma-separated).
    #[clap(long = "declared-context-source", value_delimiter = ',')]
    pub declared_context_sources: Vec<String>,
    /// Proof command in `name=command` form (repeatable/comma-separated).
    #[clap(long = "proof-command", value_delimiter = ',')]
    pub proof_commands: Vec<String>,
    /// Structured definitions retained when re-init leaves a proof command unchanged.
    #[clap(skip)]
    pub existing_proof_commands: Vec<crate::core::proof::ProofDef>,
    /// Preserve the authored required-profile declaration without approving it.
    #[clap(skip)]
    pub existing_required_profile: Option<crate::core::readiness_profile::ProfileDeclaration>,
    /// Preserve the reviewed repository-local contract without approving its digest.
    #[clap(skip)]
    pub existing_repository_contract: Option<crate::core::repository_profile::RepositoryContract>,
    #[clap(skip)]
    pub existing_selected_work: Option<crate::core::intent_reconcile::selected::SelectedWork>,
    #[clap(skip)]
    pub existing_observed_path: Option<crate::core::trajectory::path::Policy>,
    #[clap(skip)]
    pub existing_rust_workers: Option<crate::core::validation_runtime::rust_worker::Configuration>,
    #[clap(skip)]
    pub existing_ci_attested: Option<crate::core::validation_runtime::CiAttestedPolicy>,
    #[clap(skip)]
    pub existing_carrier: Option<crate::core::proof_carrier::ProofCarrierConfig>,
    #[clap(skip)]
    pub existing_github_actions_preflights: bool,
    #[clap(skip)]
    pub existing_advisory_ci_jobs: Vec<String>,
    /// Preserve the configured shared-claim policy during reinitialization.
    #[clap(skip)]
    pub existing_allow_basic_shared_claims: bool,
    /// Preserve the configured direct main-merge opt-in policy during reinitialization.
    #[clap(skip)]
    pub existing_main_merge: bool,
    /// Preserve the configured standing PR-merge delegation opt-in during reinitialization.
    #[clap(skip)]
    pub existing_standing_pr_merge: bool,
    /// Preserve explicit human review requirements on init refresh.
    #[clap(skip)]
    pub existing_require_human_pr_review: bool,
    /// Preserve human-authored exceptional grants during init refresh.
    #[clap(skip)]
    pub existing_rbac: GovernanceRbac,
    /// Preserve project-opted database maintenance policy during init refresh.
    #[clap(skip)]
    pub existing_db_maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    /// Preserve configured public-boundary publication deny identifiers during init refresh.
    #[clap(skip)]
    pub existing_publication_deny_identifiers: Vec<String>,
    /// Preserve `[init].readme_badge` preference across init refreshes (default true).
    #[clap(skip)]
    pub existing_readme_badge: Option<bool>,
    /// Preserve reviewed post-proof Laya configuration during init refresh.
    #[clap(skip)]
    pub existing_laya: crate::core::laya_readiness::Configuration,
    /// Preserve reviewed security enforcement policy during init refresh.
    #[clap(skip)]
    pub existing_security: SecurityConfig,
    /// Require optional Laya readiness decisions after deterministic validation passes.
    /// Omission preserves the existing setting; runtime/model setup is separate.
    #[clap(long, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set)]
    pub laya_decisions: Option<bool>,
    /// Select Buildkite workspace-branch validation (false: native Decapod).
    /// Both providers execute the full required proof suite; omission preserves existing settings.
    #[clap(long, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set)]
    pub validation_buildkite_preflights: Option<bool>,
    /// Storage backend: 'local' (Decapod Local Git-native `<repo>.decapod` Memoria sidecar, default; aliases 'state', 'sidecar'), 'darkmatter' (Pro hosted account required, alias 'cloud'), or 'sqlite' (explicit legacy SQLite `.decapod/data/decapod.db` opt-in).
    ///
    /// Decapod Local stores multi-agent state, knowledge, and orchestration in a sibling `<parent>/<repo>.decapod` Git repository powered by `memoria-core` plus host-local Plane 4 `witnesses.db`, creating zero `.decapod/data/decapod.db` files and requiring no account.
    /// Darkmatter records non-secret hosted intent in `.decapod/config.toml`;
    /// init starts or resumes managed sign-in through Dactyl and reports readiness only after service confirmation.
    /// Legacy SQLite (`--backend sqlite`) stores governed state locally in `.decapod/data/decapod.db` for pre-migration compatibility and verified `decapod state rollback`.
    #[clap(long, value_enum, default_value_t = BackendType::Local)]
    pub backend: BackendType,
    /// Explicitly restart an interrupted cloud sign-in or refresh without
    /// replaying a one-time request whose outcome is unknown.
    #[clap(long)]
    pub restart_cloud_signin: bool,
    /// Explicitly request local Git repository initialization (the default unless --no-git is set).
    #[clap(long = "git", action = clap::ArgAction::SetTrue)]
    pub git: bool,
    /// Skip local Git repository initialization.
    #[clap(long = "no-git", action = clap::ArgAction::SetTrue)]
    pub no_git: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InitDiagramStyle {
    Ascii,
    Mermaid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecapodProjectConfig {
    #[serde(
        default = "default_config_schema_version",
        deserialize_with = "deserialize_config_schema_version"
    )]
    pub schema_version: String,
    #[serde(default)]
    pub init: InitConfigSection,
    pub repo: RepoContext,
    #[serde(default)]
    pub governance: GovernanceConfig,
    #[serde(default)]
    pub proof: crate::core::proof::ProjectProofConfig,
    #[serde(default)]
    pub custody: CustodyConfig,
    #[serde(default)]
    pub tracker: TrackerConfig,
    #[serde(default)]
    pub context: DeclaredContextConfig,
    #[serde(default, skip_serializing_if = "WorkspaceConfigSection::is_default")]
    pub workspace: WorkspaceConfigSection,
    /// Optional top-level shorthand for `[governance.db_maintenance]` (#1568).
    #[serde(
        default,
        skip_serializing_if = "crate::core::db_maintenance::DbMaintenanceConfig::is_default"
    )]
    pub maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    /// Optional top-level `[agent_maintenance]` shorthand for `[governance.db_maintenance]` (#1568).
    #[serde(
        default,
        skip_serializing_if = "crate::core::db_maintenance::DbMaintenanceConfig::is_default"
    )]
    pub agent_maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    #[serde(
        default,
        skip_serializing_if = "crate::core::laya_readiness::Configuration::is_default"
    )]
    pub laya: crate::core::laya_readiness::Configuration,
    /// Repository-accepted security enforcement profile and mediation policy (#2031, #2032, #2145).
    #[serde(default, skip_serializing_if = "SecurityConfig::is_default")]
    pub security: SecurityConfig,
    /// Opt-in repo-local supply-chain SBOM, provenance, and runtime-digest policy gates (#2451).
    #[serde(
        default,
        skip_serializing_if = "crate::core::supply_chain::SupplyChainPolicyConfig::is_default"
    )]
    pub supply_chain: crate::core::supply_chain::SupplyChainPolicyConfig,
    /// Opt-in repo-local tri-mode delivery policy (`decapod.delivery.policy.v1`, #2457).
    #[serde(
        default,
        skip_serializing_if = "crate::core::delivery_execution::DeliveryPolicyV1::is_default"
    )]
    pub delivery: crate::core::delivery_execution::DeliveryPolicyV1,
    /// Instance-owned path preservation policy across governed template upgrades (#2601).
    #[serde(
        default,
        skip_serializing_if = "crate::core::instance_upgrade::InstanceUpgradePolicyConfig::is_default"
    )]
    pub upgrade: crate::core::instance_upgrade::InstanceUpgradePolicyConfig,
    /// Declared instance-owned external TOML configuration files without governance authority (#2602).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_configs: Vec<crate::core::external_config::ExternalConfigDeclaration>,
    /// Optional default agent harness and model routing preferences (#2567).
    #[serde(default, skip_serializing_if = "AgentConfig::is_default")]
    pub agent: AgentConfig,
    /// Optional operational state repository topology (`<repo>.decapod` sidecar, legacy `sqlite`, or `cloud`, #2652/#2660).
    #[serde(
        default,
        skip_serializing_if = "crate::core::state_backend::StateRepoConfig::is_default"
    )]
    pub state: crate::core::state_backend::StateRepoConfig,
    /// Opt-in bounded optional capability discovery preferences (#2769).
    #[serde(
        default,
        skip_serializing_if = "crate::core::optional_capabilities::OptionalDiscoveryConfig::is_default"
    )]
    pub capabilities: crate::core::optional_capabilities::OptionalDiscoveryConfig,
    /// Optional per-repository machine registration and offline lease preferences (#2775).
    #[serde(
        default,
        skip_serializing_if = "crate::core::machine_lease::MachinesConfig::is_default"
    )]
    pub machines: crate::core::machine_lease::MachinesConfig,
    /// Optional versioned Constitution content provider pin (`decapod.plugin.rpc.v1`, #2767).
    #[serde(
        default,
        skip_serializing_if = "crate::core::constitution_provider::ConstitutionProviderConfig::is_default"
    )]
    pub constitution: crate::core::constitution_provider::ConstitutionProviderConfig,
    /// Optional declarative project plugin pins, enablement, and explicit provider overrides (#2816).
    /// NEVER stores tokens, credentials, or secrets.
    #[serde(default, skip_serializing_if = "ProjectPluginsConfig::is_default")]
    pub plugins: ProjectPluginsConfig,
    /// Optional top-level shorthand for `[proof].skip_validation`.
    /// Defaults to false (fail-closed): Decapod-managed repos refuse to submit
    /// GitHub PRs until local validation passes green. Setting `skip_validation = true`
    /// in the accepted base `.decapod/config.toml` explicitly opts in to allowing
    /// unvalidated/broken PR submissions; candidate branches cannot self-authorize it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_validation: bool,
}

impl DecapodProjectConfig {
    /// Effective repository opt-in to skip local validation before GitHub PR submission.
    /// Accepts top-level `skip_validation`, `[proof].skip_validation`, or
    /// `[governance].skip_validation` (all default to `false`).
    pub fn effective_skip_validation(&self) -> bool {
        self.skip_validation || self.proof.skip_validation || self.governance.skip_validation
    }
}

pub const DEFAULT_ORCHESTRATOR_POLICY: &str = "primary_first";
pub const ALLOWED_ORCHESTRATOR_POLICIES: &[&str] = &["primary_first", "explicit_only"];

fn default_orchestrator_policy() -> String {
    DEFAULT_ORCHESTRATOR_POLICY.to_string()
}

fn is_valid_harness_slug(harness: &str) -> bool {
    !harness.is_empty()
        && harness.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentRouteTarget {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only: Option<bool>,
}

impl AgentRouteTarget {
    pub fn validate(&self, slot: &str) -> Result<(), String> {
        if !is_valid_harness_slug(&self.harness) {
            return Err(format!(
                "[agent.routing.{slot}].harness must be a non-empty lowercase ASCII slug matching [a-z0-9._-]+ (e.g. \"antigravity\", \"claude\", \"codex\", \"pincher\"; got {:?})",
                self.harness
            ));
        }
        if let Some(ref model) = self.model
            && (model.is_empty() || model.trim() != model)
        {
            return Err(format!(
                "[agent.routing.{slot}].model must be a non-empty trimmed string when provided (got {:?})",
                model
            ));
        }
        if let Some(ref provider) = self.provider
            && !is_valid_harness_slug(provider)
        {
            return Err(format!(
                "[agent.routing.{slot}].provider must be a non-empty lowercase ASCII slug matching [a-z0-9._-]+ (got {:?})",
                provider
            ));
        }
        if let Some(ref revision) = self.revision
            && (revision.is_empty()
                || revision.trim() != revision
                || revision.chars().any(char::is_control))
        {
            return Err(format!(
                "[agent.routing.{slot}].revision must be a non-empty trimmed string without control characters (got {:?})",
                revision
            ));
        }
        if let Some(ref digest) = self.digest
            && !crate::core::model_assets::valid_digest(digest)
        {
            return Err(format!(
                "[agent.routing.{slot}].digest must match sha256:<64 lowercase hex> (got {:?})",
                digest
            ));
        }
        if let Some(ref endpoint) = self.endpoint {
            if endpoint.is_empty()
                || endpoint.trim() != endpoint
                || endpoint
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(format!(
                    "[agent.routing.{slot}].endpoint must be a non-empty trimmed URL without whitespace or control characters (got {:?})",
                    endpoint
                ));
            }
            if self.local_only == Some(true) {
                crate::core::http_transport::parse_and_validate_loopback_http_url(endpoint)
                    .map_err(|err| {
                        format!(
                            "[agent.routing.{slot}].endpoint must be a loopback http:// URL when local_only = true ({err})"
                        )
                    })?;
            } else {
                if endpoint.contains('#') {
                    return Err(format!(
                        "[agent.routing.{slot}].endpoint must not contain URL fragments (got {:?})",
                        endpoint
                    ));
                }
                let (is_https, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
                    (true, rest)
                } else if let Some(rest) = endpoint.strip_prefix("http://") {
                    (false, rest)
                } else {
                    return Err(format!(
                        "[agent.routing.{slot}].endpoint must use http:// or https:// scheme (got {:?})",
                        endpoint
                    ));
                };
                let authority = rest.split(['/', '?']).next().unwrap_or("");
                if authority.is_empty() || authority.contains('@') {
                    return Err(format!(
                        "[agent.routing.{slot}].endpoint has invalid authority or embedded userinfo (got {:?})",
                        endpoint
                    ));
                }
                if !is_https
                    && crate::core::http_transport::parse_and_validate_loopback_http_url(endpoint)
                        .is_err()
                {
                    return Err(format!(
                        "[agent.routing.{slot}].endpoint non-loopback endpoints must use https:// (got {:?})",
                        endpoint
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AgentRoutingConfig {
    #[serde(default = "default_orchestrator_policy")]
    pub orchestrator_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<AgentRouteTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary: Option<AgentRouteTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tertiary: Option<AgentRouteTarget>,
}

impl Default for AgentRoutingConfig {
    fn default() -> Self {
        Self {
            orchestrator_policy: default_orchestrator_policy(),
            primary: None,
            secondary: None,
            tertiary: None,
        }
    }
}

impl AgentRoutingConfig {
    pub fn is_default(&self) -> bool {
        self.orchestrator_policy == DEFAULT_ORCHESTRATOR_POLICY
            && self.primary.is_none()
            && self.secondary.is_none()
            && self.tertiary.is_none()
    }

    pub fn validate(&self) -> Result<(), String> {
        if !ALLOWED_ORCHESTRATOR_POLICIES.contains(&self.orchestrator_policy.as_str()) {
            return Err(format!(
                "[agent.routing].orchestrator_policy must be one of {:?} (got {:?})",
                ALLOWED_ORCHESTRATOR_POLICIES, self.orchestrator_policy
            ));
        }
        for (slot, target) in [
            ("primary", self.primary.as_ref()),
            ("secondary", self.secondary.as_ref()),
            ("tertiary", self.tertiary.as_ref()),
        ] {
            if let Some(target) = target {
                target.validate(slot)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AgentConfig {
    #[serde(default, skip_serializing_if = "AgentRoutingConfig::is_default")]
    pub routing: AgentRoutingConfig,
}

impl AgentConfig {
    pub fn is_default(&self) -> bool {
        self.routing.is_default()
    }

    pub fn validate(&self) -> Result<(), String> {
        self.routing.validate()
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum SecurityEnforcementProfile {
    /// Existing cooperative compatibility mode; does not assert kernel-enforced mediation.
    #[default]
    #[clap(name = "cooperative")]
    Cooperative,
    /// Mandatory host-mediated workspace writes with kernel-recorded causal execution witnesses.
    #[clap(name = "host_mediated", alias = "host-mediated")]
    HostMediated,
    /// Mandatory rootless OCI container isolation with live runtime inspection and causal witnesses.
    #[clap(name = "oci_confined", alias = "oci-confined")]
    OciConfined,
}

impl SecurityEnforcementProfile {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cooperative => "cooperative",
            Self::HostMediated => "host_mediated",
            Self::OciConfined => "oci_confined",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Cooperative => 0,
            Self::HostMediated => 1,
            Self::OciConfined => 2,
        }
    }

    pub const fn requires_mandatory_mediation(self) -> bool {
        !matches!(self, Self::Cooperative)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SecurityConfig {
    /// Accepted enforcement profile: cooperative (default), host_mediated, or oci_confined.
    #[serde(default)]
    pub enforcement_profile: SecurityEnforcementProfile,
    /// Action classes requiring independent admission + causal witnesses under enforced profiles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_action_classes: Vec<String>,
    /// Optional repository-relative write subpath allowlist enforced by kernel admission.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_write_subpaths: Vec<String>,
    /// Explicit network egress host allowlist for mediated egress requests (empty = deny all).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_egress_hosts: Vec<String>,
    /// Require verified causal execution witnesses for authored candidate mutations.
    /// Defaults to true when `enforcement_profile` is `host_mediated` or `oci_confined`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_causal_witness: Option<bool>,
    /// Require independently verified remote forge protection before governed remote publication.
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_forge_protection: bool,
    /// Optional default OCI image reference used under `oci_confined` profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oci_image: Option<String>,
}

impl SecurityConfig {
    pub fn is_default(&self) -> bool {
        self.enforcement_profile == SecurityEnforcementProfile::Cooperative
            && self.required_action_classes.is_empty()
            && self.allowed_write_subpaths.is_empty()
            && self.allowed_egress_hosts.is_empty()
            && self.require_causal_witness.is_none()
            && !self.require_forge_protection
            && self.oci_image.is_none()
    }

    pub fn effective_require_causal_witness(&self) -> bool {
        if self.enforcement_profile.requires_mandatory_mediation() {
            // Mandatory mediation profiles always require causal witnesses; cannot be opted out.
            true
        } else {
            self.require_causal_witness.unwrap_or(false)
        }
    }

    pub fn effective_required_action_classes(&self) -> Vec<String> {
        if !self.required_action_classes.is_empty() {
            let mut classes = self.required_action_classes.clone();
            classes.sort();
            classes.dedup();
            return classes;
        }
        if self.enforcement_profile.requires_mandatory_mediation() {
            vec![
                "network_egress".to_string(),
                "process_exec".to_string(),
                "workspace_write".to_string(),
            ]
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfigSection {
    #[serde(
        default,
        skip_serializing_if = "crate::core::container_signer::WorkspaceCredentialsConfig::is_default"
    )]
    pub credentials: crate::core::container_signer::WorkspaceCredentialsConfig,
    /// Minimum available bytes on the local worktree/clone destination filesystem (hard floor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_free_bytes: Option<u64>,
    /// Additional free-space headroom margin (in bytes) required at `decapod validate` startup
    /// preflight on top of the active committed/default disk reserve to account for temporary
    /// dual-root/readiness checkouts (#2869). Never lowers `min_free_bytes` or the 32 GiB reserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validate_headroom_bytes: Option<u64>,
    /// Soft free-space threshold that triggers bounded automatic GC before admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_free_bytes: Option<u64>,
    /// Maximum physical byte budget across the repository and its managed workspaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_budget_bytes: Option<u64>,
    /// Maximum physical byte budget per workstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workstream_budget_bytes: Option<u64>,
    /// Maximum number of concurrent active managed workspaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_workspaces: Option<usize>,
    /// Preferred workspace isolation mode (`auto|linked_worktree|standalone_clone|reflink_clone|trusted_alternates|sparse_worktree`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation_mode: Option<crate::core::workspace_ledger::IsolationMode>,
    /// Minimum seconds between opportunistic bounded GC passes (bypassed under capacity pressure).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gc_debounce_seconds: Option<u64>,
    /// Explicit authority role/token required to override soft/budget capacity denials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_authority: Option<String>,
}

impl WorkspaceConfigSection {
    pub fn is_default(&self) -> bool {
        self.credentials.is_default()
            && self.min_free_bytes.is_none()
            && self.validate_headroom_bytes.is_none()
            && self.soft_free_bytes.is_none()
            && self.repo_budget_bytes.is_none()
            && self.workstream_budget_bytes.is_none()
            && self.max_concurrent_workspaces.is_none()
            && self.isolation_mode.is_none()
            && self.gc_debounce_seconds.is_none()
            && self.override_authority.is_none()
    }
}

const CONFIG_SCHEMA_VERSION: &str = "1.0.0";

fn default_config_schema_version() -> String {
    CONFIG_SCHEMA_VERSION.to_string()
}

fn deserialize_config_schema_version<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let version = String::deserialize(deserializer)?;
    if version != CONFIG_SCHEMA_VERSION {
        return Err(serde::de::Error::custom(format!(
            "unsupported schema_version {version:?}; expected {CONFIG_SCHEMA_VERSION:?}"
        )));
    }
    Ok(version)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitConfigSection {
    #[serde(default = "default_true")]
    pub specs: bool,
    #[serde(default = "default_true")]
    pub ci: bool,
    /// Whether `decapod init` manages the versioned Decapod badge in `README.md` (#1023).
    /// Defaults to `true`; users can set `readme_badge = false` in `.decapod/config.toml`.
    #[serde(default = "default_true")]
    pub readme_badge: bool,
    pub diagram_style: InitDiagramStyle,
    pub entrypoints: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum BackendType {
    /// Canonical Decapod Local backend: Git-native `<parent>/<repo>.decapod` sibling
    /// state, knowledge & orchestration repository powered by `memoria-core` + Plane 4
    /// host-local `witnesses.db` (zero `.decapod/data/decapod.db` on fresh installs or
    /// migrated repos). Accepts `"state"` and `"sidecar"` as compatible aliases.
    #[default]
    #[serde(rename = "local", alias = "state", alias = "sidecar")]
    #[value(name = "local", alias = "state", alias = "sidecar")]
    Local,
    /// Hosted repository-bound team backend (Darkmatter / Dactyl).
    #[serde(rename = "darkmatter", alias = "cloud")]
    #[value(name = "darkmatter", alias = "cloud")]
    Cloud,
    /// Explicit opt-in legacy local SQLite datastore (`.decapod/data/decapod.db`) for
    /// one-way ETL migration source, `decapod state rollback`, and legacy SQLite compatibility.
    #[serde(rename = "sqlite")]
    #[value(name = "sqlite")]
    Sqlite,
}

impl BackendType {
    pub fn is_cloud(self) -> bool {
        matches!(self, Self::Cloud)
    }

    pub fn is_state(self) -> bool {
        matches!(self, Self::Local)
    }

    pub fn is_local(self) -> bool {
        matches!(self, Self::Local)
    }

    pub fn is_sqlite(self) -> bool {
        matches!(self, Self::Sqlite)
    }

    pub fn is_offline_local(self) -> bool {
        !self.is_cloud()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Cloud => "darkmatter",
            Self::Sqlite => "sqlite",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum IsolationMode {
    Worktree,
    #[default]
    Container,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct GovernanceConfig {
    #[serde(default)]
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub approval_categories: Vec<String>,
    /// Cooperative opt-in for basic-trust secondary shared claims. False by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_basic_shared_claims: bool,
    /// Human-opted direct merge to main after full validation passes (#1468).
    /// Defaults to false (fail-closed) and cannot be self-authorized by a candidate branch.
    #[serde(default, skip_serializing_if = "is_false")]
    pub main_merge: bool,
    /// Legacy explicit PR workflow delegation. Also used for autonomous hook grants.
    #[serde(default, skip_serializing_if = "is_false")]
    pub standing_pr_merge: bool,
    /// Require human review before integrating a PR, even with a standing merge grant.
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_human_pr_review: bool,
    /// Optional `[governance]` alias for `skip_validation` (see `[proof].skip_validation`).
    /// Defaults to false (fail-closed) and cannot be self-authorized by a candidate branch.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_validation: bool,
    /// Human-authored, fail-closed role grants for exceptional operations.
    #[serde(default, skip_serializing_if = "GovernanceRbac::is_default")]
    pub rbac: GovernanceRbac,
    /// Project-opted, capability-scoped local agent database maintenance (#1568).
    #[serde(
        default,
        skip_serializing_if = "crate::core::db_maintenance::DbMaintenanceConfig::is_default"
    )]
    pub db_maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    /// Optional repo-configured literal identifiers forbidden from authored
    /// publication commits/diffs (#1838). For private or sensitive strings that
    /// must stay out of tracked config, use `.decapod/data/publication-deny.txt`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publication_deny_identifiers: Vec<String>,
}

impl GovernanceConfig {
    /// Compare merge permissions with accepted policy before allowing a candidate to use them.
    pub(crate) fn merge_policy_widening(&self, accepted: &Self) -> Option<&'static str> {
        if self.main_merge && !accepted.main_merge {
            Some("enable governance.main_merge = true beyond accepted policy (#1468)")
        } else if self.standing_pr_merge && !accepted.standing_pr_merge {
            Some("enable governance.standing_pr_merge = true beyond accepted policy (#1983)")
        } else if accepted.require_human_pr_review && !self.require_human_pr_review {
            Some("remove governance.require_human_pr_review from accepted policy (#2783)")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct GovernanceRbac {
    /// Explicit actor labels to permitted roles. Labels are cooperative local
    /// identities, not proof of OS or Git provider authentication.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actor_roles: BTreeMap<String, Vec<String>>,
    /// Role names allowed to accept reviewed task-journal gaps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub journal_repair_roles: Vec<String>,
    /// Explicit roles allowed to retire already-canonical legacy TODO input.
    /// Journal-gap repair and ordinary maintenance do not imply this grant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legacy_todo_reconcile_roles: Vec<String>,
    /// Role names allowed to explicitly decline local validation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validation_bypass_roles: Vec<String>,
}

impl GovernanceRbac {
    pub fn is_default(&self) -> bool {
        self.actor_roles.is_empty()
            && self.journal_repair_roles.is_empty()
            && self.legacy_todo_reconcile_roles.is_empty()
            && self.validation_bypass_roles.is_empty()
    }

    pub fn allows(&self, actor: &str, permission: &str) -> bool {
        if actor.is_empty() || actor.trim() != actor {
            return false;
        }
        let required = match permission {
            "todo.journal.repair" => &self.journal_repair_roles,
            "todo.legacy.reconcile" => &self.legacy_todo_reconcile_roles,
            "validate.bypass" => &self.validation_bypass_roles,
            _ => return false,
        };
        !required.is_empty()
            && self
                .actor_roles
                .get(actor)
                .is_some_and(|assigned| assigned.iter().any(|role| required.contains(role)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct CustodyConfig {
    #[serde(default)]
    pub isolation: IsolationMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackerConfig {
    #[serde(default = "default_tracker_provider")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

fn default_tracker_provider() -> String {
    "decapod".to_string()
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            provider: default_tracker_provider(),
            project: None,
            url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeclaredContextConfig {
    #[serde(default)]
    pub declared_sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_overlay: Option<crate::core::org_overlay::OrganizationOverlayConfig>,
}

/// Canonicalize a repository-relative path used by governance configuration.
/// Absolute paths and traversal are rejected before any consumer sees them.
pub fn canonical_repo_relative_path(raw: &str) -> Result<String, String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err("path must not be empty".to_string());
    }
    let path = Path::new(&normalized);
    if path.is_absolute() {
        return Err(format!("path must be repository-relative: {raw}"));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_string_lossy().to_string()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("path must not escape the repository: {raw}"));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!(
            "path must name a repository file or directory: {raw}"
        ));
    }
    Ok(parts.join("/"))
}

pub fn canonical_repo_relative_paths(raw: &[String]) -> Result<Vec<String>, String> {
    let mut paths = raw
        .iter()
        .map(|path| canonical_repo_relative_path(path))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    for pair in paths.windows(2) {
        if pair[0] == pair[1] {
            return Err(format!("duplicate repository-relative path: {}", pair[0]));
        }
    }
    Ok(paths)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(from = "CloudRuntimeConfigInput")]
pub struct CloudRuntimeConfig {
    pub provider: String,
    pub api_url: String,
    /// Physical Dactyl capability. This is not repository configuration.
    pub datastore: String,
}

#[derive(Default, Deserialize)]
struct CloudRuntimeConfigInput {
    provider: Option<String>,
    api_url: Option<String>,
    datastore: Option<String>,
}

impl From<CloudRuntimeConfigInput> for CloudRuntimeConfig {
    fn from(input: CloudRuntimeConfigInput) -> Self {
        let datastore = input.datastore.unwrap_or_else(default_cloud_datastore);
        Self {
            provider: input.provider.unwrap_or_else(default_cloud_provider),
            api_url: input
                .api_url
                .unwrap_or_else(|| default_cloud_api_url(&datastore)),
            datastore,
        }
    }
}

/// Canonical environment variable for the explicit Darkmatter service API URL.
pub const CLOUD_API_URL_ENV: &str = "DECAPOD_CLOUD_API_URL";
/// Deprecated legacy alias for `DECAPOD_CLOUD_API_URL`.
pub const LEGACY_PROPODUS_API_URL_ENV: &str = "DECAPOD_PROPODUS_API_URL";
/// Canonical environment variable for the explicit Darkmatter provider override.
pub const CLOUD_PROVIDER_ENV: &str = "DECAPOD_CLOUD_PROVIDER";
/// Canonical environment variable for the explicit Darkmatter datastore selector.
pub const CLOUD_DATASTORE_ENV: &str = "DECAPOD_CLOUD_DATASTORE";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CloudEnvDeprecationNotice {
    pub schema_version: &'static str,
    pub level: &'static str,
    pub code: &'static str,
    pub deprecated: String,
    pub replacement: String,
    pub message: String,
}

pub fn resolve_cloud_env_var_with<F>(
    canonical: &str,
    legacy: &str,
    get_var: F,
) -> (Option<String>, Option<CloudEnvDeprecationNotice>)
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(value) = get_var(canonical).filter(|v| !v.trim().is_empty()) {
        return (Some(value), None);
    }
    if let Some(value) = get_var(legacy).filter(|v| !v.trim().is_empty()) {
        return (
            Some(value),
            Some(CloudEnvDeprecationNotice {
                schema_version: "decapod.deprecation.v1",
                level: "warn",
                code: "DEPRECATED_ENV_VAR",
                deprecated: legacy.to_string(),
                replacement: canonical.to_string(),
                message: format!("{legacy} is deprecated; use {canonical} instead"),
            }),
        );
    }
    (None, None)
}

fn emit_env_deprecation_once(notice: &CloudEnvDeprecationNotice) {
    static EMITTED: std::sync::Once = std::sync::Once::new();
    EMITTED.call_once(|| {
        if let Ok(line) = serde_json::to_string(notice) {
            eprintln!("{line}");
        }
    });
}

fn default_cloud_provider() -> String {
    std::env::var(CLOUD_PROVIDER_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "vercel".to_string())
}

fn default_cloud_datastore() -> String {
    std::env::var(CLOUD_DATASTORE_ENV).unwrap_or_else(|_| "supabase".to_string())
}

impl CloudRuntimeConfig {
    /// Runtime cloud commands select the logical Dactyl connector. The fields
    /// retained on this type support explicit historical adapter consumers;
    /// project policy does not select their physical implementation.
    pub fn logical_cloud() -> Result<Self, crate::core::error::DecapodError> {
        #[cfg(feature = "supabase-cloud")]
        let origin = crate::core::cloud_client::selected_origin()?;
        #[cfg(not(feature = "supabase-cloud"))]
        let origin = "cloud-capability-unavailable".to_owned();
        Ok(Self {
            provider: "dactyl".into(),
            api_url: origin,
            datastore: "managed".into(),
        })
    }

    /// Fail before onboarding or todo I/O when the selected cloud route is invalid.
    pub fn validate_datastore(
        &self,
    ) -> Result<crate::core::backend::CloudDatastore, crate::core::error::DecapodError> {
        use crate::core::backend::CloudDatastore;
        let datastore = CloudDatastore::parse(&self.datastore)?;
        datastore.validate_available()?;
        if datastore == CloudDatastore::Supabase && self.api_url.trim().is_empty() {
            return Err(crate::core::error::DecapodError::Config(
                "Darkmatter (supabase datastore) requires an explicit authenticated service endpoint via DECAPOD_CLOUD_API_URL; select DECAPOD_CLOUD_DATASTORE=neon only for an explicit Neon endpoint".to_string(),
            ));
        }
        if datastore == CloudDatastore::Neon && self.api_url.trim().is_empty() {
            return Err(crate::core::error::DecapodError::Config(
                "Darkmatter (neon datastore) requires an explicit service endpoint via DECAPOD_CLOUD_API_URL; the legacy preview default has been retired".to_string(),
            ));
        }
        #[cfg(feature = "supabase-cloud")]
        if datastore == CloudDatastore::Supabase {
            // Validate transport policy before onboarding or refreshing a session.
            // Dactyl owns URL parsing; this operation never performs network I/O.
            memoria_core::data_handler::DatastoreRoute::supabase(&self.api_url, None).validate()?;
        }
        Ok(datastore)
    }
}

fn default_cloud_api_url(_datastore: &str) -> String {
    let (value, notice) =
        resolve_cloud_env_var_with(CLOUD_API_URL_ENV, LEGACY_PROPODUS_API_URL_ENV, |key| {
            std::env::var(key).ok()
        });
    if let Some(notice) = notice {
        emit_env_deprecation_once(&notice);
    }
    value.unwrap_or_default()
}

impl Default for CloudRuntimeConfig {
    fn default() -> Self {
        CloudRuntimeConfigInput::default().into()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "architecture_direction", alias = "architecture_intent")]
    pub architecture_direction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_criteria: Option<String>,
    /// Repository base branch used for isolated workspaces and publication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primary_languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detected_surfaces: Vec<String>,
    #[serde(default)]
    pub external_tracker: bool,
    #[serde(default = "default_container_workspaces_true")]
    pub container_workspaces: bool,
    /// Canonical repository backend selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<BackendType>,
    #[serde(
        rename = "declared_capabilities",
        alias = "capabilities",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration_validation: Option<MigrationValidationConfig>,
    /// Opt-in: allow `session acquire` to run `cargo install decapod` when a
    /// newer crates.io release exists. False by default; when false a newer
    /// release is only reported (#1533).
    #[serde(default, skip_serializing_if = "is_false")]
    pub session_auto_update: bool,
    /// Optional explicit forge-independent Git delivery remote URL (e.g. non-GitHub
    /// SSH/HTTPS remote or explicitly opted-in bare Git delivery remote). Must match
    /// accepted base policy; candidate-only edits cannot redirect delivery (#2216).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_remote_url: Option<String>,
    /// Explicit opt-in permitting a verified bare local filesystem Git repository
    /// (never a non-bare local worktree parent) as a Tier 2 (`git_published`)
    /// delivery endpoint under accepted `repo.pr-readiness.v1` local proof (#2216).
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_local_git_delivery_remote: bool,
    /// Opt-in configuration for durable, recoverable revision-bound hosted
    /// observation publication obligations (#2405). Ignored with zero egress
    /// on explicit Local repositories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_publication:
        Option<crate::core::cloud_observation::ObservationPublicationConfig>,
}

impl RepoContext {
    /// Resolve the configured repository backend.
    pub fn effective_backend(&self) -> BackendType {
        self.backend.unwrap_or_default()
    }

    /// Set the canonical repository backend.
    pub fn set_backend(&mut self, backend: BackendType) {
        self.backend = Some(backend);
    }
}

/// Human-governed executable proof for the persistent-state capability.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationValidationConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_directory: Option<String>,
    #[serde(default = "default_migration_timeout_seconds")]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub expected_exit_code: i32,
    #[serde(default)]
    pub evidence_path: Option<String>,
}

fn default_migration_timeout_seconds() -> u64 {
    60
}

fn default_container_workspaces_true() -> bool {
    true
}

impl DecapodProjectConfig {
    /// Resolve the single authoritative `[governance.db_maintenance]`, top-level
    /// `[maintenance]`, or `[agent_maintenance]` section. Fails closed if more
    /// than one is configured simultaneously.
    pub fn effective_db_maintenance(
        &self,
    ) -> Result<crate::core::db_maintenance::DbMaintenanceConfig, (&'static str, String)> {
        let has_gov = !self.governance.db_maintenance.is_default();
        let has_top = !self.maintenance.is_default();
        let has_agent = !self.agent_maintenance.is_default();
        let configured_count = usize::from(has_gov) + usize::from(has_top) + usize::from(has_agent);
        if configured_count > 1 {
            return Err((
                "AMBIGUOUS_MAINTENANCE_POLICY",
                "multiple maintenance policy sections ([governance.db_maintenance], [maintenance], [agent_maintenance]) are configured; keep a single canonical maintenance policy section".to_string(),
            ));
        }
        if has_top {
            Ok(self.maintenance.clone())
        } else if has_agent {
            Ok(self.agent_maintenance.clone())
        } else {
            Ok(self.governance.db_maintenance.clone())
        }
    }

    pub(crate) fn parse(content: &str) -> Result<Self, crate::error::DecapodError> {
        let parsed: Self = toml::from_str(content).map_err(|error| {
            crate::error::DecapodError::Config(format!(
                "INVALID_CONFIG_SCHEMA: Invalid .decapod/config.toml schema: {error}\nAgent recovery: read `decapod docs show config-schema --source embedded` and `decapod data schema --deterministic`; correct the candidate configuration and retry. Schema validity does not grant policy authority."
            ))
        })?;
        parsed.agent.validate().map_err(|error| {
            crate::error::DecapodError::Config(format!(
                "INVALID_CONFIG_SCHEMA: Invalid .decapod/config.toml schema: {error}\nAgent recovery: read `decapod docs show config-schema --source embedded` and `decapod data schema --deterministic`; correct the candidate configuration and retry. Schema validity does not grant policy authority."
            ))
        })?;
        parsed.state.validate().map_err(|error| {
            crate::error::DecapodError::Config(format!(
                "INVALID_CONFIG_SCHEMA: Invalid .decapod/config.toml schema: {error}\nAgent recovery: read `decapod docs show config-schema --source embedded` and `decapod data schema --deterministic`; correct the candidate configuration and retry. Schema validity does not grant policy authority."
            ))
        })?;
        Ok(parsed)
    }

    pub fn load(repo_root: &std::path::Path) -> Result<Self, crate::error::DecapodError> {
        let config_path = repo_root.join(".decapod").join("config.toml");
        if !config_path.exists() {
            return Err(crate::error::DecapodError::NotFound(
                "config.toml not found".to_string(),
            ));
        }
        let content = std::fs::read_to_string(config_path)?;
        Self::parse(&content)
    }
}

impl Default for DecapodProjectConfig {
    fn default() -> Self {
        Self {
            schema_version: default_config_schema_version(),
            init: InitConfigSection::default(),
            repo: RepoContext::default(),
            governance: GovernanceConfig::default(),
            proof: crate::core::proof::ProjectProofConfig::default(),
            custody: CustodyConfig::default(),
            tracker: TrackerConfig::default(),
            context: DeclaredContextConfig::default(),
            workspace: WorkspaceConfigSection::default(),
            maintenance: crate::core::db_maintenance::DbMaintenanceConfig::default(),
            agent_maintenance: crate::core::db_maintenance::DbMaintenanceConfig::default(),
            laya: crate::core::laya_readiness::Configuration::default(),
            security: SecurityConfig::default(),
            supply_chain: crate::core::supply_chain::SupplyChainPolicyConfig::default(),
            delivery: crate::core::delivery_execution::DeliveryPolicyV1::default(),
            upgrade: crate::core::instance_upgrade::InstanceUpgradePolicyConfig::default(),
            external_configs: Vec::new(),
            agent: AgentConfig::default(),
            state: crate::core::state_backend::StateRepoConfig::default(),
            capabilities: crate::core::optional_capabilities::OptionalDiscoveryConfig::default(),
            machines: crate::core::machine_lease::MachinesConfig::default(),
            constitution: crate::core::constitution_provider::ConstitutionProviderConfig::default(),
            plugins: ProjectPluginsConfig::default(),
            skip_validation: false,
        }
    }
}

/// Declarative repository-level plugin enablement, explicit version pins, and
/// explicit provider overrides in `.decapod/config.toml` (`[plugins]`, `#2816`).
/// Strictly forbidden from carrying credentials, tokens, or secrets.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProjectPluginsConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_overrides: BTreeMap<String, String>,
}

impl ProjectPluginsConfig {
    pub fn is_default(&self) -> bool {
        self.enabled.is_empty() && self.pins.is_empty() && self.provider_overrides.is_empty()
    }

    pub fn to_sync_spec(&self) -> crate::core::marketplace::ProjectPluginSyncSpec {
        crate::core::marketplace::ProjectPluginSyncSpec {
            enabled: self.enabled.clone(),
            pins: self.pins.clone(),
            provider_overrides: self.provider_overrides.clone(),
        }
    }

    /// Returns true ONLY when this repository explicitly enables `listing_id`
    /// in `[plugins].enabled`. Preserved `[plugins.pins]` and
    /// `[plugins.provider_overrides]` entries never activate auto-routing when
    /// a plugin is absent from `[plugins].enabled`, preventing disabled or
    /// globally-installed plugins from silently hijacking repository commands.
    pub fn allows_auto_route(&self, listing_id: &str) -> bool {
        self.enabled.iter().any(|id| id.trim() == listing_id)
    }
}

impl Default for InitConfigSection {
    fn default() -> Self {
        Self {
            specs: true,
            ci: true,
            readme_badge: true,
            diagram_style: InitDiagramStyle::Ascii,
            entrypoints: vec![
                "AGENTS.md".to_string(),
                "CLAUDE.md".to_string(),
                "GEMINI.md".to_string(),
                "CODEX.md".to_string(),
            ],
        }
    }
}

#[derive(clap::Args, Debug)]
pub(crate) struct SessionCli {
    #[clap(subcommand)]
    pub command: SessionCommand,
}

#[derive(clap::Args, Debug)]
pub(crate) struct CloudCli {
    /// Output format: text or json.
    #[clap(long, global = true, default_value = "text")]
    pub format: String,
    #[clap(subcommand)]
    pub command: CloudCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudCommand {
    /// Agent-owned sign-in: resume the repository's saved browser flow or run admin-approved non-interactive auth.
    Login {
        /// Start a fresh sign-in after an expired, revoked or uncertain exchange.
        #[clap(long)]
        restart: bool,
        /// Use admin-approved non-interactive authentication (SSH key challenge-response or saved seat-scoped session token).
        #[clap(long)]
        non_interactive: bool,
        /// Path to the local Git SSH private key for challenge-response authentication.
        #[clap(long)]
        ssh_key: Option<PathBuf>,
        /// Read a pre-approved seat-scoped session token JSON payload from stdin into private mode-0600 custody.
        #[clap(long)]
        seat_token_stdin: bool,
    },
    /// Inspect private managed-session and spend-cap state.
    Status {
        /// Query live included usage and spend-cap policy using the active managed session.
        #[clap(long)]
        live: bool,
    },
    /// Resolve an exact remote Git ref using the current managed repository session.
    KnowledgeRef {
        /// A branch or a fully qualified branch or tag ref.
        #[clap(default_value = "refs/heads/main")]
        reference: String,
    },
    /// Clear the local repository-scoped cloud session without exposing tokens.
    Logout,
    /// Revoke the enrolled device key or DPoP session and clear local cloud credentials.
    Revoke {
        /// Clear or revoke all enrolled devices across this repository/device store.
        #[clap(long)]
        all: bool,
        /// Optional server device key ID or thumbprint (`jkt`) to target.
        #[clap(long, allow_hyphen_values = true)]
        device_id: Option<String>,
        /// Perform a DPoP-signed session logout (`action=logout`) with the enrolled device key signer.
        #[clap(long)]
        session_logout: bool,
        /// Clear local device key and saved session state without contacting the cloud service.
        #[clap(long)]
        local_only: bool,
    },
    /// Inspect enrolled cloud device custody metadata without exposing private keys.
    Devices {
        /// Verify live cloud readiness and inspect server deprecation/sunset headers.
        #[clap(long)]
        live: bool,
    },
    /// List managed projects by name, with numbered choices saved privately.
    Projects,
    /// Explicitly select or create the managed project used by this checkout.
    Project {
        #[clap(subcommand)]
        command: CloudProjectCommand,
    },
    /// List verified cloud organizations, org-admin roles, and paid repository seat status.
    Orgs {
        /// Optional project identifier to inspect orthogonal org-admin vs paid-seat status for.
        #[clap(long)]
        project_id: Option<String>,
    },
    /// Inspect and administer cloud organization members, paid seats, ownership, and projects.
    Members {
        #[clap(subcommand)]
        command: CloudMembersCommand,
    },
    /// List, create, cancel, and accept cloud organization workspace invitations.
    Invites {
        #[clap(subcommand)]
        command: CloudInvitesCommand,
    },
    /// Prepare, confirm, resolve quarantine, or revoke OAuth provider identity links.
    Identity {
        #[clap(subcommand)]
        command: CloudIdentityCommand,
    },
    /// Open verified HTTPS billing portal sessions or inspect live usage and spend-cap limits.
    Billing {
        #[clap(subcommand)]
        command: CloudBillingCommand,
    },
    /// Inspect and administer orthogonal cloud organization administrators (`AccountOperation::OrgAdmins`).
    Admins {
        #[clap(subcommand)]
        command: CloudAdminsCommand,
    },
    /// Inspect or coordinate organization custody recovery (`AccountOperation::OrgRecovery`).
    Recovery {
        #[clap(subcommand)]
        command: CloudRecoveryCommand,
    },
    /// List, inspect, apply, or delete cloud organization policy templates (`AccountOperation::PolicyTemplates`).
    Policies {
        #[clap(subcommand)]
        command: CloudPoliciesCommand,
    },
    /// Inspect, request, apply, or cancel cloud organization tenant upgrades (`AccountOperation::OrgUpgrades`).
    Upgrades {
        #[clap(subcommand)]
        command: CloudUpgradesCommand,
    },
    /// Submit, verify, admit, publish, retire, or reconstruct commit-bound Cloud proof attestations.
    Proof {
        #[clap(subcommand)]
        command: CloudProofCommand,
    },
    /// Publish, inspect, recover, or independently read back revision-bound hosted observations (#2405).
    Projection {
        #[clap(subcommand)]
        command: CloudProjectionCommand,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudProjectionCommand {
    /// Publish a bounded, schema-versioned observation bundle from stdin, a file, or the configured producer.
    Publish {
        /// Read observation bundle JSON from stdin.
        #[clap(long)]
        stdin: bool,
        /// Read observation bundle JSON from a file path.
        #[clap(long)]
        file: Option<std::path::PathBuf>,
        /// Target accepted Git revision (invokes configured `[repo.observation_publication].producer_command` when neither `--stdin` nor `--file` is supplied).
        #[clap(long)]
        rev: Option<String>,
        /// Declared traversal coverage scope (`first_parent` or `reachable_dag`).
        #[clap(long)]
        scope: Option<String>,
        /// Caller-supplied idempotent operation identifier.
        #[clap(long)]
        operation_id: Option<String>,
        /// Skip independent server readback verification after receiving publish receipts.
        #[clap(long)]
        no_verify_readback: bool,
        /// Validate bundle structure, bounds, and digests locally without performing network I/O.
        #[clap(long)]
        dry_run: bool,
    },
    /// Inspect durable revision-bound observation publication obligations, lag, and freshness.
    Status,
    /// Recover pending, failed, or unknown observation obligations chronologically within bounded limits.
    Recover {
        /// Skip independent server readback verification after receiving publish receipts.
        #[clap(long)]
        no_verify_readback: bool,
    },
    /// Strictly read-only independent readback of persisted hosted observations.
    Readback {
        /// Read the latest persisted revision overview and bounded revision list.
        #[clap(long)]
        latest: bool,
        /// Specific unit kind (`overview`, `delta`, `component`) for single-unit readback.
        #[clap(long)]
        unit_kind: Option<String>,
        /// Exact 40-char commit SHA for single-unit readback.
        #[clap(long)]
        commit: Option<String>,
        /// Unit key (`overview`, `<prev7>..<head7>`, or component ID) for single-unit readback.
        #[clap(long)]
        unit_key: Option<String>,
        /// Optional expected 40-char tree SHA pinning single-unit readback generation.
        #[clap(long)]
        tree: Option<String>,
        /// Optional pagination cursor for `--latest` revision history.
        #[clap(long)]
        cursor: Option<String>,
        /// Optional page size limit for `--latest` revision history.
        #[clap(long)]
        limit: Option<u32>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudProofCommand {
    /// Capture commit/custody-bound proof evidence without asserting independent verification.
    Capture {
        #[clap(long)]
        task_id: String,
        #[clap(long)]
        commit: Option<String>,
        #[clap(long = "artifact")]
        artifact: Vec<String>,
        #[clap(long)]
        operation_id: Option<String>,
    },
    /// Advance a captured attestation to `independently_verified` as an independent verifier.
    Verify {
        #[clap(long)]
        attestation_id: String,
        #[clap(long)]
        fingerprint: String,
        #[clap(long)]
        candidate_commit: String,
        #[clap(long)]
        candidate_tree: String,
        #[clap(long)]
        evidence_digest: String,
        #[clap(long)]
        verifier_scope: String,
        #[clap(long)]
        operation_id: Option<String>,
    },
    /// Advance an independently verified attestation to `currently_admissible` against live fence/target/policy.
    Admit {
        #[clap(long)]
        attestation_id: String,
        #[clap(long)]
        fingerprint: String,
        #[clap(long)]
        task_revision: i64,
        #[clap(long)]
        fencing_generation: i64,
        #[clap(long)]
        candidate_commit: String,
        #[clap(long)]
        accepted_target_commit: String,
        #[clap(long)]
        policy_digest: String,
        #[clap(long)]
        operation_id: Option<String>,
    },
    /// Advance an admissible attestation to `published` against live fence/target/policy.
    Publish {
        #[clap(long)]
        attestation_id: String,
        #[clap(long)]
        fingerprint: String,
        #[clap(long)]
        task_revision: i64,
        #[clap(long)]
        fencing_generation: i64,
        #[clap(long)]
        candidate_commit: String,
        #[clap(long)]
        accepted_target_commit: String,
        #[clap(long)]
        policy_digest: String,
        #[clap(long)]
        operation_id: Option<String>,
    },
    /// Retire a published attestation to `historically_accepted`.
    Retire {
        #[clap(long)]
        attestation_id: String,
        #[clap(long)]
        fingerprint: String,
        #[clap(long)]
        reason: String,
        #[clap(long)]
        operation_id: Option<String>,
    },
    /// Reconstruct hosted attestation state via `propodus_proof_acceptance_get_v1`.
    Inspect {
        #[clap(long)]
        attestation_id: Option<String>,
        #[clap(long)]
        task_id: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudProjectCommand {
    /// Select an exact project name or a number from `cloud projects`.
    Use {
        choice: String,
        /// Limit selection to an exact managed organization ID.
        #[clap(long = "org")]
        organization_id: Option<String>,
    },
    /// Idempotently create and select a project; this does not purchase access.
    Create {
        name: String,
        /// Create the project in this managed organization.
        #[clap(long = "org")]
        organization_id: Option<String>,
    },
    /// Enroll a repository project into Darkmatter (`AccountOperation::RepositoryEnroll`).
    Enroll {
        /// Target repository `<owner>/<repo>` slug (defaults to the current checkout repository).
        #[clap(long, alias = "project-id")]
        repository: Option<String>,
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// SCM provider (`github` or `gitlab`; inferred from git origin when omitted).
        #[clap(long)]
        provider: Option<String>,
        /// Read the verified SCM provider token strictly from standard input (never via argv).
        #[clap(long = "provider-token-stdin", alias = "secret-stdin")]
        provider_token_stdin: bool,
        /// Optional canonical UUID request identifier for idempotent enrollment retries.
        #[clap(long)]
        request_id: Option<String>,
        /// Deprecated compatibility flag; ignored on wire (Propodus rejects `plan_tier`).
        #[clap(long, hide = true)]
        plan_tier: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudMembersCommand {
    /// List organization member seat slots and optional project access details.
    List {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Optional repository project identifier to also inspect access details for.
        #[clap(long)]
        project_id: Option<String>,
        /// Optional slot pagination cursor.
        #[clap(long)]
        after: Option<u32>,
    },
    /// Assign an organization member slot to a paid repository project seat (AAL2 MFA gated).
    Assign {
        /// Target cloud organization identifier (inferred from project when omitted).
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Target managed project identifier.
        #[clap(long)]
        project_id: String,
        /// Organization seat slot number (>= 1) to assign.
        #[clap(long)]
        slot: u32,
    },
    /// Revoke a paid repository seat or organization seat slot without revoking admin custody (AAL2 MFA gated).
    RevokeSeat {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Optional repository project identifier to revoke a project seat assignment from.
        #[clap(long)]
        project_id: Option<String>,
        /// Organization seat slot number to revoke.
        #[clap(long)]
        slot: Option<u32>,
        /// Explicit member account UUID for seat revocation verification.
        #[clap(long)]
        member_account_id: Option<String>,
    },
    /// Revoke a member's organization membership and seats (AAL2 MFA gated).
    RevokeMember {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Member cloud account UUID to revoke.
        #[clap(long)]
        member_account_id: String,
    },
    /// Transfer primary organization ownership to an active verified member (owner + AAL2 MFA gated).
    TransferOwnership {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Recipient member cloud account UUID.
        #[clap(long)]
        member_account_id: String,
        /// Optional expected admin revision for optimistic concurrency control.
        #[clap(long)]
        expected_revision: Option<u64>,
    },
    /// Update managed project display settings in Darkmatter Admin (AAL2 MFA gated).
    ProjectSettings {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Target managed project identifier.
        #[clap(long)]
        project_id: String,
        /// Updated repository project display name.
        #[clap(long)]
        project_name: String,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudInvitesCommand {
    /// List pending workspace invitations for a cloud organization.
    List {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Optional slot pagination cursor.
        #[clap(long)]
        after: Option<u32>,
    },
    /// Create a workspace invitation (membership alone grants zero paid repository seats; AAL2 MFA gated).
    Create {
        /// Target cloud organization UUID/identifier.
        #[clap(long, alias = "org")]
        organization_id: String,
        /// Recipient cloud account UUID.
        #[clap(long)]
        recipient_account_id: String,
    },
    /// Cancel a pending organization workspace invitation (AAL2 MFA gated).
    Cancel {
        /// Target cloud organization UUID/identifier.
        #[clap(long, alias = "org")]
        organization_id: String,
        /// Invitation UUID to cancel.
        #[clap(long)]
        invitation_id: String,
    },
    /// Accept a workspace invitation reading the one-time secret strictly from stdin.
    Accept {
        /// Invitation UUID to accept.
        #[clap(long)]
        invitation_id: String,
        /// Optional expected organization UUID/identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Read the one-time invitation secret strictly from standard input (never via argv).
        #[clap(long = "secret-stdin")]
        secret_stdin: bool,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudIdentityCommand {
    /// Prepare a step-up intent to link an external OAuth identity provider (AAL2 MFA gated).
    PrepareLink {
        /// Identity provider to link (`google`, `github`, or `gitlab`).
        #[clap(long, value_enum)]
        provider: crate::core::cloud_admin::CloudIdentityProvider,
    },
    /// Confirm an OAuth provider link intent reading the step-up secret strictly from stdin (AAL2 MFA gated).
    ConfirmLink {
        /// Link intent UUID returned by `prepare-link`.
        #[clap(long)]
        intent_id: String,
        /// Read the one-time step-up secret strictly from standard input (never via argv).
        #[clap(long = "secret-stdin")]
        secret_stdin: bool,
    },
    /// Resolve a quarantined OAuth provider attachment by confirming or revoking it (AAL2 MFA gated).
    ResolveQuarantine {
        /// Quarantined provider (`google`, `github`, or `gitlab`).
        #[clap(long, value_enum)]
        provider: crate::core::cloud_admin::CloudIdentityProvider,
        /// Explicit resolution decision (`confirm` or `revoke`).
        #[clap(long, value_enum)]
        decision: crate::core::cloud_admin::CloudQuarantineDecision,
    },
    /// Revoke an active linked OAuth identity provider from this cloud account (AAL2 MFA gated).
    RevokeLink {
        /// Identity provider to unlink (`google`, `github`, or `gitlab`).
        #[clap(long, value_enum)]
        provider: crate::core::cloud_admin::CloudIdentityProvider,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudBillingCommand {
    /// Mint a verified HTTPS billing portal URL for an organization (AAL2 MFA gated).
    Portal {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
    },
    /// Inspect live included usage and spend-cap warning state for a cloud organization or project.
    Limits {
        /// Target cloud organization identifier (queries `/resource-limits` directly when provided or resolved).
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Optional managed project identifier (queries `/account-status` with `operation="resource_limits"` when given without `--org`).
        #[clap(long)]
        project_id: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudAdminsCommand {
    /// List cloud organization administrators (orthogonal to paid repository seats).
    List {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
    },
    /// Grant organization administrator custody to an active member (AAL2 MFA gated).
    Grant {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Member cloud account UUID to grant admin custody to.
        #[clap(long)]
        member_account_id: String,
        /// Optional expected admin revision for optimistic concurrency control.
        #[clap(long)]
        expected_revision: Option<u64>,
    },
    /// Revoke organization administrator custody from a member (AAL2 MFA gated).
    Revoke {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Member cloud account UUID to revoke admin custody from.
        #[clap(long)]
        member_account_id: String,
        /// Optional expected admin revision for optimistic concurrency control.
        #[clap(long)]
        expected_revision: Option<u64>,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudRecoveryCommand {
    /// Inspect active organization custody recovery state.
    Status {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
    },
    /// Initiate organization custody recovery (AAL2 MFA gated).
    Initiate {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Optional audit reason for recovery initiation.
        #[clap(long)]
        reason: Option<String>,
    },
    /// Approve a pending organization custody recovery workflow (AAL2 MFA gated).
    Approve {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Recovery workflow identifier to approve.
        #[clap(long)]
        recovery_id: String,
    },
    /// Cancel a pending organization custody recovery workflow (AAL2 MFA gated).
    Cancel {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Recovery workflow identifier to cancel.
        #[clap(long)]
        recovery_id: String,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudPoliciesCommand {
    /// List cloud organization policy templates.
    List {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
    },
    /// Fetch a specific cloud organization policy template.
    Get {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Policy template identifier.
        #[clap(long)]
        template_id: String,
    },
    /// Apply a cloud organization policy template (AAL2 MFA gated).
    Apply {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Policy template identifier.
        #[clap(long)]
        template_id: String,
        /// Optional expected template revision.
        #[clap(long)]
        revision: Option<u64>,
    },
    /// Delete a cloud organization policy template (AAL2 MFA gated).
    Delete {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Policy template identifier.
        #[clap(long)]
        template_id: String,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum CloudUpgradesCommand {
    /// Inspect cloud organization tenant upgrade status.
    Status {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
    },
    /// Request a cloud organization tenant upgrade (AAL2 MFA gated).
    Request {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Target plan or tenant upgrade tier.
        #[clap(long)]
        target_tier: String,
    },
    /// Apply an approved cloud organization tenant upgrade (AAL2 MFA gated).
    Apply {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Upgrade identifier to apply.
        #[clap(long)]
        upgrade_id: String,
    },
    /// Cancel a pending cloud organization tenant upgrade (AAL2 MFA gated).
    Cancel {
        /// Target cloud organization identifier.
        #[clap(long, alias = "org")]
        organization_id: Option<String>,
        /// Upgrade identifier to cancel.
        #[clap(long)]
        upgrade_id: String,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum SessionCommand {
    /// Acquire a new session token (required before using other commands)
    Acquire {
        /// Read caller-provided session password from stdin (refuses empty/oversized secrets; never echoed)
        #[clap(long, conflicts_with = "password_file")]
        password_stdin: bool,
        /// Write generated session password atomically (mode 0600 on Unix) to this file and suppress stdout secret
        #[clap(long, value_name = "PATH", conflicts_with = "password_stdin")]
        password_file: Option<PathBuf>,
        /// Output format: 'text' or 'json'. JSON output never includes plaintext password.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Renew an active authenticated session's TTL (and optionally rotate its secret)
    Renew {
        /// Read session password from stdin instead of DECAPOD_SESSION_PASSWORD (never echoed)
        #[clap(long)]
        password_stdin: bool,
        /// Rotate the session password atomically while renewing TTL
        #[clap(long)]
        rotate: bool,
        /// Write rotated session password atomically (mode 0600 on Unix) to this file and suppress stdout secret
        #[clap(long, value_name = "PATH", requires = "rotate")]
        password_file: Option<PathBuf>,
        /// Output format: 'text' or 'json'. JSON output never includes plaintext password.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Show current session status
    Status,
    /// Release the current session token
    Release,
    /// Bootstrap a governed work session with stubs and handshake artifact
    Init {
        /// Intended scope for this work session
        #[clap(long, default_value = "governed-work-session")]
        scope: String,
        /// Proof commands this session commits to run
        #[clap(long = "proof")]
        proofs: Vec<String>,
        /// Overwrite existing stubs if they already exist
        #[clap(long)]
        force: bool,
    },
    /// Deterministic agent handshake artifact (repo-native)
    Handshake(HandshakeCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct SetupCli {
    #[clap(subcommand)]
    pub command: SetupCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum SetupCommand {
    /// Explicitly install or verify the optional external Laya model cache.
    Laya {
        #[clap(long)]
        cache_directory: Option<PathBuf>,
        /// Register this maintainer's installed Laya worker outside Git.
        #[clap(long, conflicts_with = "check_updates")]
        runtime: Option<PathBuf>,
        #[clap(long, requires = "runtime", conflicts_with = "check_updates")]
        cpu_runtime: Option<PathBuf>,
        #[clap(long, conflicts_with = "offline")]
        check_updates: bool,
        #[clap(long)]
        offline: bool,
    },
    /// Install or uninstall repository git hooks
    Hook {
        /// Install conventional commit message validation hook
        #[clap(long)]
        commit_msg: bool,
        /// Install Rust pre-commit hook (fmt + clippy)
        #[clap(long)]
        pre_commit: bool,
        /// Install pre-push hook requiring local `decapod validate` green unless `skip_validation = true` in `.decapod/config.toml`
        #[clap(long)]
        pre_push: bool,
        /// Remove installed hooks
        #[clap(long)]
        uninstall: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct GovernCli {
    #[clap(subcommand)]
    pub command: GovernCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum GovernCommand {
    /// Run bounded project prerequisites only; success is not publication readiness.
    /// Bootstrap and CI use this acyclic check. Agents must run full validate before PR creation; branch pushes may precede preflight.
    ProjectCheck(ValidateCli),

    /// Risk classification and approvals
    Policy(policy::PolicyCli),

    /// Claims, proofs, and system health
    Health(health::HealthCli),

    /// Execute verification proofs
    Proof(ProofCommandCli),

    /// Run mandatory offline one-shot watcher observation
    Watcher(WatcherCli),

    /// Workspace safety gates: path blocklist, diff size, secret scan, dangerous patterns
    Gatekeeper(GatekeeperCli),

    /// Manage the normalized governance document and PR lifecycle
    ///
    /// Population order: begin a stable PR identity; record intent/scope in the
    /// plan; record current claims and planned checks; record work/evidence in
    /// the trajectory; validate; stage material and checkpoint each commit.
    /// Persist meaningful boundaries as work proceeds, not only at completion.
    Artifacts(ArtifactsCli),

    /// Plan-governed execution artifacts and gates
    Plan(PlanCli),

    /// Work unit manifest artifacts (intent/spec/state/proof chain)
    Workunit(WorkunitCli),

    /// Inspectable local-first agent run trajectory artifacts
    Trajectory(TrajectoryCli),

    /// Deterministic context capsule query over embedded constitution docs
    Capsule(CapsuleCli),

    /// STATE_COMMIT: prove and verify cryptographic state commitments
    StateCommit(StateCommitCli),

    /// Policy-bounded autonomous maintenance program contract & candidate evaluator (#2461)
    Maintenance(MaintenanceCli),

    /// Formal verification & machine-checked proof artifact verifier (#2462)
    Formal(FormalProofCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct MaintenanceCli {
    #[clap(subcommand)]
    pub command: MaintenanceCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum MaintenanceCommand {
    /// Statically verify a decapod.maintenance-program.v1 contract JSON file without mutating state.
    VerifyContract {
        #[clap(long)]
        program: PathBuf,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Evaluate a maintenance candidate proposal against its contract and runtime circuit-breaker state.
    Evaluate {
        #[clap(long)]
        program: PathBuf,
        #[clap(long)]
        state: PathBuf,
        #[clap(long)]
        candidate: PathBuf,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct FormalProofCli {
    #[clap(subcommand)]
    pub command: FormalProofCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum FormalProofCommand {
    /// Verify a decapod.formal-proof.v1 proof artifact against repository anchor and guarded-file SHA-256 digests.
    Verify {
        #[clap(long)]
        artifact: PathBuf,
        #[clap(long)]
        repo_id: Option<String>,
        #[clap(long)]
        commit: Option<String>,
        #[clap(long, default_value = "sha1", value_parser = ["sha1", "sha256"])]
        hash_alg: String,
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long)]
        context: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ArtifactsCli {
    #[clap(subcommand)]
    pub command: ArtifactsCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ArtifactsCommand {
    /// Migrate legacy files into the single normalized governance document
    Migrate,
    /// Start an explicit current-PR boundary from a recoverable Git baseline
    BeginPr {
        #[clap(long)]
        id: String,
        #[clap(long = "base-branch")]
        base_branch: String,
    },
    /// Record a cumulative checkpoint after staging authored work, before committing
    Checkpoint {
        #[clap(long)]
        id: String,
        #[clap(long)]
        summary: String,
        #[clap(long = "proof-ref")]
        proof_refs: Vec<String>,
        /// Print a Git commit trailer for exactly one staged material path
        #[clap(long)]
        trailer: bool,
    },
    /// Record a falsifiable claim scoped to the active PR
    Claim {
        #[clap(long)]
        id: String,
        #[clap(long)]
        statement: String,
        #[clap(long)]
        falsifier: String,
        #[clap(long, value_parser = ["open", "supported", "refuted", "blocked"])]
        status: String,
        #[clap(long = "proof-ref")]
        proof_refs: Vec<String>,
    },
    /// Explicitly resolve a carried obligation with current-PR proof
    ResolveObligation {
        #[clap(long)]
        id: String,
        #[clap(long)]
        resolution: String,
        #[clap(long = "proof-ref", required = true)]
        proof_refs: Vec<String>,
    },
    /// Preserve a present-time history-gap observation in a fresh admitted workstream.
    /// Does not copy source, rewrite history, authorize an exception, or create past proof.
    RecordHistoryRecovery {
        #[clap(long)]
        source_ref: String,
        #[clap(long)]
        reason: String,
    },
    /// Reconcile a Git-merged `.decapod/governance.json` journal from immutable commit
    /// ancestry without turning failed or missing proof into a passing result
    ReconcileMerge {
        /// Explicitly acknowledge intentional removal of accepted-base `## ` Living Specs headings
        #[clap(long)]
        allow_dropped_spec_headings: bool,
    },
    /// Read the governance document without modifying repository state
    Status,
    /// Verify checkpoint coverage of every authored commit in a PR
    VerifyCheckpoints {
        /// Emit a complete read-only history assessment, including recovery guidance.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[clap(long = "base-branch")]
        base_branch: String,
        #[clap(long = "head-ref", default_value = "HEAD")]
        head_ref: String,
        /// Bind the declared PR target name when base-branch is an immutable SHA.
        #[clap(long = "target-base")]
        target_base: Option<String>,
        /// Also verify committed publication material in a clean exact-head CI checkout.
        #[clap(long, requires = "target_base")]
        publication_material: bool,
    },
    /// Inventory logical plan, claims, trajectory, and validation sections
    Inventory {
        /// Base branch used to verify the PR diff (defaults to master, then main)
        #[clap(long = "base-branch")]
        base_branch: Option<String>,
        /// Initialize the claims section when it is absent
        #[clap(long)]
        repair: bool,
        /// Record an issue-scoped current-PR checkpoint without inventing a claim
        #[clap(long)]
        claims_note: Option<String>,
        /// Normalize legacy claims into the shared document without changing their semantics
        #[clap(long)]
        compact: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct PlanCli {
    #[clap(subcommand)]
    pub command: PlanCommand,
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub(crate) enum PlanStateArg {
    Draft,
    Annotating,
    Approved,
    Executing,
    Done,
}

impl From<PlanStateArg> for plan_governance::PlanState {
    fn from(value: PlanStateArg) -> Self {
        match value {
            PlanStateArg::Draft => Self::Draft,
            PlanStateArg::Annotating => Self::Annotating,
            PlanStateArg::Approved => Self::Approved,
            PlanStateArg::Executing => Self::Executing,
            PlanStateArg::Done => Self::Done,
        }
    }
}

#[derive(Subcommand, Debug)]
pub(crate) enum PlanCommand {
    /// Record an explicitly accepted human decision for an unchanged pending spec review
    ResolveSpecReview {
        #[clap(long)]
        path: String,
        #[clap(long)]
        decision_ref: String,
        #[clap(long)]
        reason: String,
    },
    /// Record current-content-bound review of a publication spec
    ReviewSpec {
        #[clap(long)]
        path: String,
        #[clap(long, value_enum)]
        disposition: crate::plan_governance::SpecReviewDisposition,
        #[clap(long)]
        reason: String,
    },
    /// Initialize governed PLAN artifact
    Init {
        #[clap(long)]
        title: String,
        #[clap(long)]
        intent: String,
        #[clap(long = "todo-id")]
        todo_ids: Vec<String>,
        #[clap(long = "proof-hook")]
        proof_hooks: Vec<String>,
        #[clap(long = "unknown")]
        unknowns: Vec<String>,
        #[clap(long = "question")]
        human_questions: Vec<String>,
        #[clap(long = "stop-condition")]
        stop_conditions: Vec<String>,
        #[clap(long = "contradiction")]
        unresolved_contradictions: Vec<String>,
        #[clap(long = "deferred-question")]
        deferred_questions: Vec<String>,
        #[clap(long = "forbidden-path")]
        forbidden_paths: Vec<String>,
        #[clap(long)]
        file_touch_budget: Option<usize>,
        /// Full lossless original user request preserved alongside short title/intent (#1981)
        #[clap(long)]
        original_request: Option<String>,
        /// Accepted clarifications combined with original request (#1981)
        #[clap(long = "clarification")]
        clarifications: Vec<String>,
        /// Affected repository paths for domain-aware duty inference (#1981)
        #[clap(long = "affected-path")]
        affected_paths: Vec<String>,
        /// Derive ordinary professional duties and delivery endpoint on initialization (#1981/#1983)
        #[clap(long, default_value_t = false)]
        derive_duties: bool,
    },
    /// Patch governed PLAN artifact
    Update {
        #[clap(long)]
        title: Option<String>,
        #[clap(long)]
        intent: Option<String>,
        #[clap(long = "todo-id")]
        todo_ids: Vec<String>,
        #[clap(long = "proof-hook")]
        proof_hooks: Vec<String>,
        #[clap(long = "unknown")]
        unknowns: Vec<String>,
        #[clap(long = "question")]
        human_questions: Vec<String>,
        #[clap(long = "stop-condition")]
        stop_conditions: Vec<String>,
        #[clap(long = "contradiction")]
        unresolved_contradictions: Vec<String>,
        #[clap(long = "deferred-question")]
        deferred_questions: Vec<String>,
        #[clap(long, default_value_t = false)]
        clear_unknowns: bool,
        #[clap(long, default_value_t = false)]
        clear_questions: bool,
        #[clap(long, default_value_t = false)]
        clear_stop_conditions: bool,
        #[clap(long, default_value_t = false)]
        clear_contradictions: bool,
        #[clap(long, default_value_t = false)]
        clear_deferred_questions: bool,
        #[clap(long = "forbidden-path")]
        forbidden_paths: Vec<String>,
        #[clap(long)]
        file_touch_budget: Option<usize>,
    },
    /// Set plan state
    SetState {
        #[clap(long, value_enum)]
        state: PlanStateArg,
    },
    /// Shortcut for setting plan state to APPROVED
    Approve,
    /// Display current plan artifact
    Status,
    /// Execute readiness check with typed pushback markers
    CheckExecute {
        #[clap(long)]
        todo_id: Option<String>,
    },
    /// Add a new phase to the plan
    PhaseAdd {
        #[clap(long)]
        id: String,
        #[clap(long)]
        name: String,
        #[clap(long)]
        description: String,
    },
    /// Update an existing phase
    PhaseUpdate {
        #[clap(long)]
        id: String,
        #[clap(long)]
        name: Option<String>,
        #[clap(long)]
        description: Option<String>,
    },
    /// List all phases in the plan
    PhaseList,
    /// Show details of a specific phase
    PhaseShow {
        #[clap(long)]
        id: String,
    },
    /// Add an entry gate to a phase
    AddEntryGate {
        #[clap(long)]
        phase_id: String,
        #[clap(long)]
        description: String,
    },
    /// Add an exit gate to a phase
    AddExitGate {
        #[clap(long)]
        phase_id: String,
        #[clap(long)]
        description: String,
    },
    /// Update a gate's description
    UpdateGate {
        #[clap(long)]
        phase_id: String,
        #[clap(long)]
        gate_index: usize,
        #[clap(long)]
        is_entry_gate: bool,
        #[clap(long)]
        description: String,
    },
    /// Mark a gate as satisfied
    SatisfyGate {
        #[clap(long)]
        phase_id: String,
        #[clap(long)]
        gate_index: usize,
        #[clap(long)]
        is_entry_gate: bool,
    },
    /// Enter a phase (verify entry gates are satisfied)
    EnterPhase {
        #[clap(long)]
        phase_id: String,
    },
    /// Exit a phase (verify exit gates are satisfied)
    ExitPhase {
        #[clap(long)]
        phase_id: String,
    },
    /// Derive ordinary professional responsibilities and standing delivery endpoint (#1981/#1983)
    DeriveDuties {
        #[clap(long)]
        original_request: Option<String>,
        #[clap(long = "clarification")]
        clarifications: Vec<String>,
        #[clap(long = "affected-path")]
        affected_paths: Vec<String>,
        #[clap(long)]
        owner: Option<String>,
    },
    /// Record behavior-relevant evidence or justified exclusion for a derived duty (#1982)
    RefineDuty {
        #[clap(long)]
        duty_id: String,
        #[clap(long, value_enum)]
        disposition: crate::core::professional_defaults::DutyDisposition,
        #[clap(long, default_value_t = false)]
        check_executed: bool,
        #[clap(long, default_value_t = false)]
        check_passed: bool,
        #[clap(long, default_value_t = false)]
        requested_behavior_covered: bool,
        #[clap(long, default_value_t = false)]
        observed_execution: bool,
        #[clap(long, default_value_t = false)]
        negative_control_verified: bool,
        #[clap(long)]
        evidence_ref: Option<String>,
        #[clap(long)]
        assertion_count: Option<usize>,
        #[clap(long)]
        collected_test_count: Option<usize>,
        #[clap(long)]
        subject_commit: Option<String>,
        #[clap(long)]
        target_commit: Option<String>,
        #[clap(long)]
        exclusion_rationale: Option<String>,
        #[clap(long)]
        requested_required_flag: Option<bool>,
        #[clap(long, default_value_t = false)]
        source_backed_rationale: bool,
    },
    /// Verify outcome-relevant evidence coverage against current candidate/target/policy (#1982)
    VerifyCoverage {
        #[clap(long)]
        candidate_commit: Option<String>,
        #[clap(long)]
        target_commit: Option<String>,
        #[clap(long)]
        policy_revision: Option<String>,
    },
    /// Advance or evaluate delivery endpoint progression without unnecessary human interruption (#1983)
    AdvanceDelivery {
        #[clap(long, value_enum)]
        phase_status: crate::core::professional_defaults::DeliveryPhaseStatus,
        #[clap(long)]
        pr_number: Option<u64>,
        #[clap(long, default_value_t = false)]
        pr_checks_green: bool,
        /// The forge confirms all applicable review rules are satisfied, including no required reviews.
        #[clap(long, default_value_t = false)]
        pr_reviews_satisfied: bool,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        forge_merge_observed: Option<bool>,
        #[clap(long)]
        validated_candidate_commit: Option<String>,
        #[clap(long)]
        current_candidate_commit: Option<String>,
        #[clap(long)]
        validated_target_commit: Option<String>,
        #[clap(long)]
        current_target_commit: Option<String>,
        #[clap(long, default_value_t = false)]
        full_validation_passed: bool,
    },
    /// Emit the concise, evidence-backed canonical outcome handoff summary (#1983)
    DeliveryHandoff {
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long, value_enum)]
        phase_status: Option<crate::core::professional_defaults::DeliveryPhaseStatus>,
        #[clap(long)]
        pr_number: Option<u64>,
        #[clap(long)]
        pr_url: Option<String>,
        #[clap(long)]
        delivered_commit: Option<String>,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        validated_candidate_commit: Option<String>,
        #[clap(long)]
        current_candidate_commit: Option<String>,
        #[clap(long)]
        validated_target_commit: Option<String>,
        #[clap(long)]
        current_target_commit: Option<String>,
        #[clap(long, default_value_t = false)]
        full_validation_passed: bool,
        #[clap(long, default_value_t = false)]
        authority_revoked: bool,
        #[clap(long, default_value_t = false)]
        budget_or_host_terminated: bool,
        #[clap(long)]
        missing_human_decision: Option<String>,
        #[clap(long)]
        human_decision_scope: Option<String>,
        #[clap(long)]
        resumes_after: Option<String>,
    },
    /// Run bounded pre-execution reflection / escalation or inspect persisted headless resume state (#2271)
    Reflect {
        /// Bounded reflection request JSON (task_id, submission_id, op, touched_paths, escalation, etc.)
        #[clap(long, conflicts_with_all = ["stdin", "status"])]
        request: Option<String>,
        /// Read the bounded reflection request JSON from stdin
        #[clap(long, conflicts_with_all = ["request", "status"])]
        stdin: bool,
        /// Inspect persisted reflection / headless escalation state and resume handle without mutating
        #[clap(long, conflicts_with_all = ["request", "stdin"])]
        status: bool,
        /// Optional task ID filter when inspecting persisted state with --status
        #[clap(long)]
        task_id: Option<String>,
        /// Output format: 'json' or 'text' (headless mode forces 'json')
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct WorkunitCli {
    #[clap(subcommand)]
    pub command: WorkunitCommand,
}

#[derive(clap::Args, Debug)]
pub(crate) struct TrajectoryCli {
    #[clap(subcommand)]
    pub command: TrajectoryCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum TrajectoryCommand {
    /// Observe an exact GitHub comment through the official client and append it;
    /// an observed account is not authenticated human consent
    ClarifyGithubComment {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        revision_id: String,
        #[clap(long)]
        expected_revision: String,
        #[clap(long)]
        repository: String,
        #[clap(long)]
        comment_id: u64,
        #[clap(long)]
        expected_body_digest: String,
        /// Select anonymous HTTPS reads before execution; never an auth-error fallback
        #[clap(long)]
        public: bool,
        #[clap(long, value_enum, default_value = "clarification")]
        kind: crate::core::custody::RecordedInstructionKind,
        #[clap(long = "supersedes")]
        supersedes: Vec<String>,
        #[clap(long)]
        derived_intent: Option<String>,
    },
    /// Record a same-lineage instruction revision; source/principal are unverified claims
    Clarify {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        revision_id: String,
        #[clap(long)]
        expected_revision: String,
        /// Bounded recorded instruction, redacted before persistence
        #[clap(long)]
        instruction: String,
        #[clap(long)]
        source_ref: String,
        #[clap(long)]
        principal_claim: Option<String>,
        #[clap(long, value_enum, default_value = "clarification")]
        kind: crate::core::custody::RecordedInstructionKind,
        #[clap(long = "supersedes")]
        supersedes: Vec<String>,
        #[clap(long)]
        derived_intent: Option<String>,
    },
    /// Bind an execution checkpoint to current source, intent and authority
    Checkpoint {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        checkpoint_id: String,
        /// Existing applicable approval references; references do not grant approval
        #[clap(long = "approval-id")]
        approval_ids: Vec<String>,
    },
    /// Verify current continuation authority without changing proof or state
    VerifyResume {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        checkpoint_id: String,
    },
    /// Create a trajectory artifact for an agent run
    Init {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        task_id: Option<String>,
        /// Stable intent boundary shared by loop records; defaults to intent:<run-id>
        #[clap(long)]
        intent_id: Option<String>,
        #[clap(long)]
        original_intent: String,
        #[clap(long)]
        derived_intent: String,
        #[clap(long)]
        destination: Option<String>,
        #[clap(long = "phase")]
        current_phase: Option<String>,
        #[clap(long = "next-transition")]
        next_transitions: Vec<String>,
        #[clap(long = "blocker")]
        blockers: Vec<String>,
        #[clap(long = "boundary")]
        active_boundaries: Vec<String>,
        #[clap(long = "scope")]
        repo_scope: Vec<String>,
    },
    /// Record inspected files, actions, checks, assumptions, and completion claims
    Record {
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        destination: Option<String>,
        #[clap(long = "phase")]
        current_phase: Option<String>,
        #[clap(long = "next-transition")]
        next_transitions: Vec<String>,
        #[clap(long = "blocker")]
        blockers: Vec<String>,
        #[clap(long, default_value_t = false)]
        clear_blockers: bool,
        #[clap(long = "boundary")]
        active_boundaries: Vec<String>,
        #[clap(long = "scope")]
        repo_scope: Vec<String>,
        #[clap(long = "inspected-file")]
        inspected_files: Vec<String>,
        #[clap(long = "modified-file")]
        modified_files: Vec<String>,
        #[clap(long = "command")]
        declared_commands: Vec<String>,
        #[clap(long = "tool-call")]
        tool_calls: Vec<String>,
        /// Typed trajectory loop record as a JSON object; repeat for attempts or nested loops
        #[clap(long = "loop-json")]
        loops: Vec<String>,
        /// Check in name=status form: passed, failed, partial, or unavailable
        #[clap(long = "check")]
        checks: Vec<String>,
        #[clap(long = "evidence")]
        evidence: Vec<String>,
        #[clap(long = "shortcut-signal")]
        shortcut_risk_signals: Vec<String>,
        #[clap(long = "assumption")]
        unresolved_assumptions: Vec<String>,
        #[clap(long)]
        completion_claim: Option<String>,
    },
    /// Inspect a trajectory artifact and its computed proof/verdict status
    Get {
        #[clap(long)]
        run_id: String,
    },
    /// Show compact trajectory proof status
    Status {
        #[clap(long)]
        run_id: String,
    },
    /// Repair fragmented explicit path scope projections in the current governance document
    ReconcileScope {
        /// Optional task ID when not uniquely implied by trajectory or plan metadata
        #[clap(long)]
        task_id: Option<String>,
        /// Optional run ID guard matching the active trajectory
        #[clap(long)]
        run_id: Option<String>,
    },
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub(crate) enum WorkunitStatusArg {
    Draft,
    Executing,
    Claimed,
    Verified,
}

impl From<WorkunitStatusArg> for workunit::WorkUnitStatus {
    fn from(value: WorkunitStatusArg) -> Self {
        match value {
            WorkunitStatusArg::Draft => Self::Draft,
            WorkunitStatusArg::Executing => Self::Executing,
            WorkunitStatusArg::Claimed => Self::Claimed,
            WorkunitStatusArg::Verified => Self::Verified,
        }
    }
}

#[derive(Subcommand, Debug)]
pub(crate) enum WorkunitCommand {
    /// Record a current-state checkpoint without inventing missing history
    Checkpoint {
        #[clap(long)]
        task_id: String,
        #[clap(long)]
        operation_id: String,
        #[clap(long)]
        expected_generation: Option<u64>,
    },
    /// Inspect journal integrity and manifest projection consistency
    JournalStatus {
        #[clap(long)]
        task_id: String,
    },
    /// Restore the exact journaled manifest; recovery does not refresh proof
    Recover {
        #[clap(long)]
        task_id: String,
    },
    /// Resume only against the checkpoint's current source and authority
    Resume {
        #[clap(long)]
        task_id: String,
        #[clap(long)]
        operation_id: String,
        #[clap(long)]
        expected_generation: Option<u64>,
    },
    /// Initialize a work unit manifest for a task
    Init {
        #[clap(long)]
        task_id: String,
        #[clap(long)]
        intent_ref: String,
    },
    /// Get full work unit manifest JSON
    Get {
        #[clap(long)]
        task_id: String,
    },
    /// Show compact work unit status
    Status {
        #[clap(long)]
        task_id: String,
    },
    /// Attach a spec reference to a work unit
    AttachSpec {
        #[clap(long)]
        task_id: String,
        #[clap(long = "ref")]
        reference: String,
    },
    /// Attach a state reference to a work unit
    AttachState {
        #[clap(long)]
        task_id: String,
        #[clap(long = "ref")]
        reference: String,
    },
    /// Replace proof plan gates for a work unit
    SetProofPlan {
        #[clap(long)]
        task_id: String,
        #[clap(long = "gate")]
        gates: Vec<String>,
    },
    /// Record proof result for a gate
    RecordProof {
        #[clap(long)]
        task_id: String,
        #[clap(long)]
        gate: String,
        #[clap(long)]
        status: String,
        #[clap(long)]
        artifact: Option<String>,
    },
    /// Transition workunit status through governed state machine
    Transition {
        #[clap(long)]
        task_id: String,
        #[clap(long, value_enum)]
        to: WorkunitStatusArg,
    },
    /// Inspect or converge a split workspace-local workunit datastore onto the canonical atomic store
    Converge {
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        dry_run: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct CapsuleCli {
    #[clap(subcommand)]
    pub command: CapsuleCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum CapsuleCommand {
    /// Query a deterministic context capsule from embedded docs
    Query {
        #[clap(long)]
        topic: String,
        #[clap(long)]
        scope: String,
        #[clap(long)]
        risk_tier: Option<String>,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        workunit_id: Option<String>,
        #[clap(long, default_value_t = 6)]
        limit: usize,
        #[clap(long, default_value_t = false)]
        write: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct DataCli {
    #[clap(subcommand)]
    pub command: DataCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DataCommand {
    /// Repository knowledge base
    Knowledge(KnowledgeCli),

    /// Subsystem schemas and discovery
    Schema(SchemaCli),

    /// Repository structure and dependencies
    Repo(RepoCli),

    /// Audit log access (The Thin Waist)
    Broker(BrokerCli),

    /// Explicit maintenance workflows for the canonical local datastore
    #[clap(alias = "db")]
    Database(DatabaseCli),

    /// Lossless measured compaction and explicit page reclamation for canonical decapod.db (#1630)
    Compact {
        /// Preview compaction candidates and current byte metrics without mutating storage.
        #[clap(long)]
        dry_run: bool,
        /// Explicitly run SQLite VACUUM page reclamation after transactional compaction.
        #[clap(long)]
        reclaim_pages: bool,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },

    /// Governed agent memory — typed knowledge graph
    Federation(federation::FederationCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct DatabaseCli {
    #[clap(subcommand)]
    pub command: DatabaseCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DatabaseCommand {
    /// Inventory local storage through Dactyl without initialization or maintenance.
    Inspect {
        /// Non-secret repository label for independently attributed reports.
        #[clap(long, default_value = "repository")]
        scope: String,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
        #[clap(flatten)]
        options: crate::core::storage_inventory::InventoryOptions,
    },
    /// Discover project-opted agent database maintenance capabilities and reason codes.
    Capabilities {
        /// Additional capability names to evaluate (for example, unmodeled operations).
        #[clap(long = "probe")]
        probes: Vec<String>,
        /// Optional asserted actor label (must match authenticated DECAPOD_AGENT_ID).
        #[clap(long)]
        actor: Option<String>,
        /// Optional Propodus 037 delegated grant identifier for Cloud capability evaluation.
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed lock contention diagnostics, bounded retry, and owned-lease release.
    Lock(DatabaseLockCli),
    /// Governed agent database maintenance operations bound to canonical project policy.
    Maintain(DatabaseMaintainCli),
    /// Read recent redacted append-only database maintenance audit records.
    Audit {
        /// Maximum number of recent audit records to return (1..=500).
        #[clap(long, default_value_t = 50)]
        limit: usize,
    },
    /// Run Dactyl's read-only SQLite integrity check without modifying storage.
    Verify {
        /// Force governed agent policy admission even outside Git worktrees.
        #[clap(long)]
        governed: bool,
        /// Optional idempotency/audit correlation identifier.
        #[clap(long)]
        operation_id: Option<String>,
        /// Optional expected canonical `.decapod/config.toml` SHA-256 digest.
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        /// Optional asserted actor label (must match authenticated DECAPOD_AGENT_ID).
        #[clap(long)]
        actor: Option<String>,
        /// Optional Propodus 037 delegated grant identifier for Cloud mode admission.
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Create a Dactyl online-backup snapshot at an operator- or policy-scoped path.
    Backup {
        /// Destination database path. It must not already exist.
        #[clap(long)]
        destination: PathBuf,
        /// Force governed agent policy admission even outside Git worktrees.
        #[clap(long)]
        governed: bool,
        /// Optional idempotency/replay-guard identifier for mutating backups.
        #[clap(long)]
        operation_id: Option<String>,
        /// Optional expected canonical `.decapod/config.toml` SHA-256 digest.
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        /// Optional asserted actor label (must match authenticated DECAPOD_AGENT_ID).
        #[clap(long)]
        actor: Option<String>,
        /// Optional Propodus 037 delegated grant identifier for Cloud mode admission.
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Explicitly recover via Dactyl's verified logical dump/reload workflow.
    Recover {
        /// Archive path for the original database and any WAL/SHM sidecars.
        #[clap(long = "preserve-original-at")]
        preserve_original_at: PathBuf,
        /// Force governed agent policy admission even outside Git worktrees.
        #[clap(long)]
        governed: bool,
        /// Optional idempotency/audit correlation identifier.
        #[clap(long)]
        operation_id: Option<String>,
        /// Optional expected canonical `.decapod/config.toml` SHA-256 digest.
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        /// Optional asserted actor label (must match authenticated DECAPOD_AGENT_ID).
        #[clap(long)]
        actor: Option<String>,
        /// Optional Propodus 037 delegated grant identifier for Cloud mode admission.
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct DatabaseLockCli {
    #[clap(subcommand)]
    pub command: DatabaseLockCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DatabaseLockCommand {
    /// Non-destructively diagnose datastore lock contention, owner scope, and sidecars.
    Diagnose {
        /// Bounded lock probe timeout in milliseconds (0..=5000).
        #[clap(long, default_value_t = 0)]
        timeout_ms: u64,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Retry an authorized safe maintenance operation with bounded backoff and deadline.
    Retry {
        /// Authorized safe operation to retry (`inspect`, `verify`, or `backup`).
        #[clap(long, value_enum)]
        target: crate::core::db_maintenance::RetryTargetCapability,
        /// Required when `--target backup`; must reside under `.decapod/backups/`.
        #[clap(long)]
        destination: Option<PathBuf>,
        /// Maximum attempts (1..=10).
        #[clap(long, default_value_t = 4)]
        max_attempts: u32,
        /// Initial backoff in milliseconds (1..=1000).
        #[clap(long, default_value_t = 50)]
        initial_backoff_ms: u64,
        /// Total retry deadline in milliseconds (1..=10000).
        #[clap(long, default_value_t = 2_000)]
        deadline_ms: u64,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Safely relinquish only an explicitly registered idle current-process lease.
    ReleaseOwn {
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct DatabaseMaintainCli {
    #[clap(subcommand)]
    pub command: DatabaseMaintainCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DatabaseMaintainCommand {
    /// Governed `db.inspect` (Dactyl inventory + non-destructive lock snapshot).
    #[clap(visible_alias = "diagnose")]
    Inspect {
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed `db.verify` (read-only Dactyl SQLite integrity probe).
    #[clap(visible_alias = "integrity-check")]
    Verify {
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed `db.lock.diagnose` (non-destructive lock & sidecar inspection).
    #[clap(name = "lock-inspect")]
    LockInspect {
        /// Bounded lock probe timeout in milliseconds (0..=5000).
        #[clap(long, default_value_t = 0)]
        timeout_ms: u64,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed `db.wal.checkpoint` (bounded non-destructive SQLite PASSIVE WAL checkpoint).
    #[clap(name = "wal-checkpoint")]
    WalCheckpoint {
        /// Bounded lock/busy timeout in milliseconds (0..=5000).
        #[clap(long, default_value_t = 500)]
        timeout_ms: u64,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed `db.backup` (bounded Dactyl online backup under `.decapod/backups/`).
    Backup {
        #[clap(long)]
        destination: PathBuf,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
    /// Governed `db.recover` (denied without repository owner repair authority, #1590).
    Recover {
        #[clap(long = "preserve-original-at")]
        preserve_original_at: PathBuf,
        #[clap(long)]
        operation_id: Option<String>,
        #[clap(long)]
        expected_policy_sha256: Option<String>,
        #[clap(long)]
        actor: Option<String>,
        #[clap(long = "delegated-grant-id", alias = "grant-id")]
        delegated_grant_id: Option<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct AutoCli {
    #[clap(subcommand)]
    pub command: AutoCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum AutoCommand {
    /// Ephemeral isolated container execution
    Container(container::ContainerCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct QaCli {
    #[clap(subcommand)]
    pub command: QaCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum QaCommand {
    /// Inspect validation, proof, task, and workspace recovery state without mutating it.
    Diagnose(crate::plugins::verify::DiagnoseCli),

    /// Verify previously completed work (proof replay + drift checks)
    Verify(verify::VerifyCli),

    /// CI validation checks
    Check {
        /// Check crate description matches expected
        #[clap(long)]
        crate_description: bool,
        /// Smoke-check all discoverable command help surfaces
        #[clap(long)]
        commands: bool,
        /// Run all checks
        #[clap(long)]
        all: bool,
    },

    /// Run demonstrations of Decapod features
    Demo(DemoCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct HandshakeCli {
    /// Intended scope of work for this agent/session
    #[clap(long)]
    pub scope: String,
    /// Proof commands this agent commits to run
    #[clap(long = "proof")]
    pub proofs: Vec<String>,
}

#[derive(clap::Args, Debug)]
pub(crate) struct ReleaseCli {
    #[clap(subcommand)]
    pub command: ReleaseCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ReleaseCommand {
    /// Validate release readiness (versioning, changelog, manifests, lockfile)
    Check,
    /// Emit deterministic repository inventory JSON for CI artifacts
    Inventory,
    /// Normalize and stamp deterministic policy lineage across provenance manifests
    LineageSync,
}

// ===== Main Command Enum =====

#[derive(clap::Args, Debug)]
pub(crate) struct TraceCli {
    #[clap(subcommand)]
    pub command: TraceCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum TraceCommand {
    /// Export local traces
    Export {
        /// Number of last traces to export
        #[clap(long, default_value = "10")]
        last: usize,
    },
    /// Governance Flight Recorder - render timeline from event logs
    FlightRecorder(flight_recorder::FlightRecorderCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct SystemCli {
    #[clap(subcommand)]
    pub command: SystemCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum SystemCommand {
    /// Show version information (including embedded Memoria core version)
    Version {
        /// Output format: 'text' or 'json'
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Preflight health checks for the workspace
    Doctor(doctor::DoctorCli),
    /// Show Decapod capabilities (for agent discovery)
    Capabilities(CapabilitiesCli),
    /// Inspect migration notices, applied ledger, catalog, and resolved decapod_root (read-only, non-initializing)
    Migrations(MigrationsCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct MigrationsCli {
    /// Output format: 'json' or 'text'
    #[clap(long, default_value = "json", value_parser = ["json", "text"])]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct ContextGroupCli {
    #[clap(subcommand)]
    pub command: ContextGroupCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ContextGroupCommand {
    /// Inference governance: shape context before model, validate after
    Infer(InferCli),
    /// Preflight check: before any operation, predict what will fail
    Preflight(PreflightCli),
    /// Impact analysis: predict validation outcomes for changed files
    Impact(ImpactCli),
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Show the installed Decapod binary version without touching repository state.
    #[clap(name = "version")]
    Version,

    /// Evaluate an untrusted agent prompt before any repository or tool action.
    #[clap(name = "eval")]
    Eval(AgentEvalCli),

    /// Lower-level zero-mutation read-only repository analysis mode (#1279).
    #[clap(name = "analyze")]
    Analyze(AnalyzeCli),

    /// Zero-config read-only committed-tree repository discovery (#2458).
    #[clap(name = "discover")]
    Discover(DiscoverCli),

    /// Inspect repository onboarding state read-only and emit exact supported bootstrap or resume steps (#2710).
    #[clap(name = "onboarding")]
    Onboarding(OnboardingCli),

    /// Activate local control plane state and run startup migrations
    #[clap(name = "activate")]
    Activate,

    /// Bootstrap system and manage lifecycle
    #[clap(name = "init", visible_alias = "i")]
    Init(InitGroupCli),

    /// Configure repository (hooks, settings)
    #[clap(name = "setup")]
    Setup(SetupCli),

    /// Session token management (required for agent operation)
    #[clap(name = "session", visible_alias = "s")]
    Session(SessionCli),

    /// Optional Darkmatter credential and project commands
    #[clap(name = "cloud", alias = "darkmatter")]
    Cloud(CloudCli),

    /// Embedded Constitution Graph queries and lookups
    #[clap(name = "constitution", visible_alias = "c")]
    Constitution(constitution_cli::ConstitutionCli),

    /// Access agent-facing methodology documentation (restricted to docs/agent/)
    #[clap(name = "docs", visible_alias = "d")]
    Docs(docs_cli::DocsCli),

    /// Track tasks and work items
    #[clap(name = "todo", visible_alias = "t")]
    Todo(todo::TodoCli),

    /// Governance-native obligation graph
    #[clap(name = "obligation", visible_alias = "o")]
    Obligation(obligation::ObligationCli),

    /// Prove complete current-workbranch readiness before pull request creation
    #[clap(name = "validate", visible_alias = "v")]
    Validate(ValidateCli),

    /// Internal bounded project-check worker; never a publication-readiness result.
    #[clap(name = "__project-check-worker", hide = true)]
    ProjectCheckWorker(ValidateCli),

    /// Governance: policy, health, proofs, audits
    #[clap(name = "govern", visible_alias = "g")]
    Govern(GovernCli),

    /// Data: knowledge, schemas, repo, broker, database, federation
    #[clap(name = "data")]
    Data(DataCli),

    /// Automation: ephemeral container execution
    #[clap(name = "auto", visible_alias = "a")]
    Auto(AutoCli),

    /// Quality assurance: verification and checks
    #[clap(name = "qa", visible_alias = "q")]
    Qa(QaCli),

    /// Agent workspace management
    #[clap(name = "workspace", visible_alias = "w")]
    Workspace(WorkspaceCli),

    /// Decapod-specific structured RPC interface for agents
    #[clap(name = "rpc")]
    Rpc(RpcCli),

    /// Release lifecycle checks and guards
    #[clap(name = "release")]
    Release(ReleaseCli),

    /// Show Decapod capabilities (for agent discovery)
    #[clap(name = "capabilities")]
    Capabilities(CapabilitiesCli),

    /// Inference governance: shape context before model, validate after
    #[clap(name = "infer")]
    Infer(InferCli),

    /// Local trace management
    #[clap(name = "trace")]
    Trace(TraceCli),

    /// System: capabilities, version, doctor, migrations
    #[clap(name = "system")]
    System(SystemCli),

    /// Context: infer, preflight, impact
    #[clap(name = "context")]
    Context(ContextGroupCli),

    /// Preview, reversibly remove, or restore repository integration without deleting project state
    #[clap(name = "integration")]
    Integration(IntegrationCli),

    /// Houseboat core engine: fleet coordination, mooring, resilience, budgets, benchmarks & read-only contracts
    #[clap(name = "houseboat")]
    Houseboat(crate::core::houseboat::HouseboatCli),

    /// Bounded local stdio MCP JSON-RPC 2.0 adapter and schema/config exporter (#872)
    #[clap(name = "mcp")]
    Mcp(McpCli),

    /// Bounded A2A Agent Card and task/handoff envelope validator (#873)
    #[clap(name = "a2a")]
    A2a(A2aCli),

    /// Strictly read-only observability projections and optional authenticated loopback HTTP server
    #[clap(name = "observe")]
    Observe(ObserveCli),

    /// Physically zero-write causal, epistemic, and delivery interrogation engine over decapod.causal-graph.v1 (#2446, #2447)
    #[clap(name = "inquisition")]
    Inquisition(InquisitionCli),

    /// Independently authorized action admission, confined execution, causal witnesses, and security readiness (#2031, #2032, #2145)
    #[clap(name = "action")]
    Action(ActionCli),

    /// Enterprise workforce and non-human agent authentication (OIDC/SAML/SPIFFE/DPoP/AAL2) (#2483)
    #[clap(name = "auth")]
    Auth(AuthCli),

    /// Strictly read-only effective runtime configuration view (#2483)
    #[clap(name = "config")]
    Config(ConfigCli),

    /// Zero-plaintext secret reference registry (decapod.secret.ref.v1) and static-vs-target drift inspection (#2449)
    #[clap(name = "secret")]
    Secret(SecretCli),

    /// Universal Extension SDK manifest verification, author SDK, simulator & runtime admission (#2450, #2764, #2765)
    #[clap(name = "ext")]
    Ext(ExtCli),

    /// Public Marketplace plugin client, governed live host & verified outside-repo binary installer (#2768, #2816)
    #[clap(name = "marketplace", visible_aliases = ["plugin", "plugins"])]
    Marketplace(MarketplaceCli),

    /// Per-repository <project>.decapod machine registration & cached offline lease status (#2775)
    #[clap(name = "machines")]
    Machines(MachinesCli),

    /// Post-Quantum crypto-agility descriptors and zero-write repository CBOM scanner (#2454)
    #[clap(name = "crypto")]
    Crypto(CryptoCli),

    /// Deterministic Merkle compliance pack compiler and offline verifier (#2454)
    #[clap(name = "compliance")]
    Compliance(ComplianceCli),

    /// Federated repo-group manifest, local-first zero-egress discovery, and bounded cross-repo inquisition (#2448)
    #[clap(name = "group")]
    Group(crate::core::federation_group::GroupCli),

    /// Repo-local zero-egress SBOM, SLSA/in-toto/Sigstore provenance, and runtime-digest verification (#2451)
    #[clap(name = "supply-chain")]
    SupplyChain(crate::core::supply_chain::SupplyChainCli),

    /// Heterogeneous agent fleet presence, context-capsule drift receipts, FleetDispute arena, and zero-transcript handoffs (#2455)
    #[clap(name = "fleet")]
    Fleet(crate::core::fleet_workforce::FleetCli),

    /// Tri-mode delivery policy (observe_only | operator_governed_execute | autonomous_hook_delivery), lifecycle hooks, and BYO executor contract (#2457)
    #[clap(name = "delivery")]
    Delivery(crate::core::delivery_execution::DeliveryCli),

    /// Verification depth envelopes (flakiness, mutation/fuzz, perf, chaos/DR) and AI/ML artifact lineage gates (#2452)
    #[clap(name = "verify-envelope")]
    VerifyEnvelope(VerifyEnvelopeCli),

    /// Offline cryptographic verification of a detached admission receipt against a pinned trust root and exact candidate bindings
    #[clap(name = "verify-admission")]
    VerifyAdmission(VerifyAdmissionCli),

    /// Deterministic schema-evolution compatibility proofs and metadata-only PII/egress data governance (#2453)
    #[clap(name = "data-gov")]
    DataGov(DataGovCli),

    /// Vendor-neutral exact-integer commit-correlated resource metering and regression checks (#2453)
    #[clap(name = "meter")]
    Meter(MeterCli),

    /// Human & Non-Human principal contracts, compositional RBAC/ABAC/ReBAC, and bidirectional OIDC/SPIFFE federation (#2456)
    #[clap(name = "identity")]
    Identity(IdentityCli),

    /// Evidence-backed engineering maturity scorecards & declarative production-readiness rubrics (#2459)
    #[clap(name = "scorecard")]
    Scorecard(ScorecardCli),

    /// Federated post-quantum attestation exchange and 30-year archival custody sealing (#2463)
    #[clap(name = "attest")]
    Attest(AttestCli),

    /// Operational state repository (`<repo>.decapod` sidecar, Terraform state/ops model, pre-v1 migration & rollback, #2650/#2652/#2660)
    #[clap(name = "state")]
    State(StateCli),

    /// Embedded Memoria knowledge engine (`memoria-core`) and standalone `memoria` CLI bridge
    #[clap(name = "memoria")]
    Memoria(MemoriaCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct MemoriaCli {
    /// Optional external Git-native Memoria store directory (overrides repo-owned `.decapod/memoria/`; also honors `MEMORIA_STORE`).
    #[clap(long, global = true)]
    pub store: Option<PathBuf>,
    #[clap(subcommand)]
    pub command: MemoriaCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum MemoriaCommand {
    /// Show embedded Memoria core engine version and standalone `memoria` CLI availability.
    Version {
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Emit the machine-readable Memoria wire contract and embedded capability manifest.
    Discover,
    /// Emit the mandatory v2 14-field Memoria classification schema contract.
    Schema,
    /// Initialize repository-owned `.decapod/memoria/` or an external Git-native Memoria store (`--store`).
    Init {
        /// Repository directory when targeting `.decapod/memoria/` (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect status of `.decapod/memoria/` or an external Git-native Memoria store (`--store`).
    Status {
        /// Repository directory when targeting `.decapod/memoria/` (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Git revision to inspect when targeting an external Git-native Memoria store (`--store`).
        #[clap(long, default_value = "HEAD")]
        rev: String,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Persist durable knowledge into `.decapod/memoria/` or an external Git-native Memoria store (`--store`).
    Remember {
        /// Knowledge content text to persist.
        #[clap(long)]
        content: String,
        /// Optional short title.
        #[clap(long)]
        title: Option<String>,
        /// Optional scope label (e.g., repo, architecture, operations).
        #[clap(long)]
        scope: Option<String>,
        /// Optional comma-separated tags/labels.
        #[clap(long)]
        tags: Option<String>,
        /// Provenance identifier for this record.
        #[clap(long, default_value = "cli:decapod-memoria")]
        provenance: String,
        /// Sensitivity classification: public_safe, internal, confidential, or restricted.
        #[clap(long, default_value = "internal")]
        sensitivity: String,
        /// Repository directory when targeting `.decapod/memoria/` (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Recall ranked knowledge from `.decapod/memoria/` or an external Git-native Memoria store (`--store`).
    Recall {
        /// Search query string.
        query: String,
        /// Repository directory when targeting `.decapod/memoria/` (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Git revision to query when targeting an external Git-native Memoria store (`--store`).
        #[clap(long, default_value = "HEAD")]
        rev: String,
        /// Maximum number of matches to return.
        #[clap(long, default_value_t = 10)]
        limit: usize,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Search knowledge entries in `.decapod/memoria/` or an external Git-native Memoria store (`--store`).
    Search {
        /// Search query string.
        query: String,
        /// Repository directory when targeting `.decapod/memoria/` (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Git revision to query when targeting an external Git-native Memoria store (`--store`).
        #[clap(long, default_value = "HEAD")]
        rev: String,
        /// Maximum number of matches to return.
        #[clap(long, default_value_t = 10)]
        limit: usize,
        /// Output format: json or text.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Transparently hand off to a verified standalone `memoria` CLI binary outside the checkout.
    Exec {
        /// Repository directory for checkout-isolation enforcement (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Arguments forwarded verbatim to the standalone `memoria` binary (use `--` before flags).
        #[clap(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct StateCli {
    #[clap(subcommand)]
    pub command: StateCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum StateCommand {
    /// Explain the Terraform state/ops separation between `<repo>/.decapod/` (Plane 1) and sibling `<repo>.decapod` (Planes 2 & 3).
    Explain {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Inspect current state backend, `<repo>.decapod` sidecar status, and Plane 4 host witness count.
    Status {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Autonomously initialize the sibling `<parent>/<repo>.decapod` Git-native state repository (local-only until private remote is attached).
    Init {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Create a working-tree Git repository instead of the default bare state repository.
        #[clap(long = "non-bare")]
        non_bare: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Stream pre-v1 `.decapod/data/decapod.db` (+ `.decapod/memoria/`) into `<repo>.decapod` and Plane 4 `witnesses.db` with verified parity.
    Migrate {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Preview table counts, broker read-bloat reclamation, and provisioning steps without writing.
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Retain read-only broker read-amplification events in the archive instead of reclaiming them.
        #[clap(long = "preserve-broker-reads")]
        preserve_broker_reads: bool,
        /// Create a working-tree Git repository instead of the default bare state repository.
        #[clap(long = "non-bare")]
        non_bare: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Independently re-read `<repo>.decapod` to verify row counts, per-table SHA-256 parity, and live query parity against `migration_receipt.json`.
    Verify {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Non-destructively roll back to legacy `sqlite` mode, verifying exact pre-migration backup SHA-256 while preserving `<repo>.decapod`.
    Rollback {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Permanently retire legacy pre-v1 SQLite backup (`decapod.db.pre-v1-backup`) and empty `.decapod/data/` after verifying cutover parity (disables SQLite rollback).
    Finalize {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Preview eligible paths, reclaimable bytes, proof status, active blockers, and rollback loss without deleting anything.
        #[clap(long = "dry-run")]
        dry_run: bool,
        /// Explicit confirmation required to permanently delete the legacy SQLite backup and disable SQLite rollback.
        #[clap(long = "confirm")]
        confirm: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Reconcile local offline provisional lease refs (`refs/decapod/provisional/leases/*`) against remote CAS.
    ReconcileLeases {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Inspect or forensically quarantine and recover the Plane 4 host-local `witnesses.db` store.
    Witness(StateWitnessCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct StateWitnessCli {
    #[clap(subcommand)]
    pub command: StateWitnessCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum StateWitnessCommand {
    /// Non-destructively verify SQLite header magic, journal mode, and `PRAGMA quick_check` on Plane 4 `witnesses.db`.
    Inspect {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Forensically quarantine a corrupt Plane 4 `witnesses.db` (+ sidecars and SHA-256 receipt) and reinitialize a clean rollback-journal store.
    Recover {
        /// Project repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional quarantine directory for preserved corrupt bytes and `quarantine-receipt.json` (defaults under `<repo>.decapod/.local/quarantine/`).
        #[clap(long = "quarantine-dir")]
        quarantine_dir: Option<PathBuf>,
        /// Allow quarantine and reinitialization even when `witnesses.db` currently passes integrity checks.
        #[clap(long)]
        force: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct AttestCli {
    #[clap(subcommand)]
    pub command: AttestCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum AttestCommand {
    /// Publish a selective-disclosure decapod.federated-attestation.v1 (or wrap in a 30-year archival seal).
    Publish {
        /// JSON file describing PublishAttestationInput.
        #[clap(long)]
        input: PathBuf,
        /// Optional output path to write the signed attestation or archival seal JSON.
        #[clap(long)]
        out: Option<PathBuf>,
        /// Wrap the attestation in a 30-year decapod.archival-seal.v1 custody seal.
        #[clap(long)]
        seal: bool,
        /// Archival retention horizon in years (minimum 10, default 30).
        #[clap(long, default_value_t = 30)]
        retention_years: u32,
        /// Key identifier for the Ed25519 classical signing key.
        #[clap(long, default_value = "ed25519-local")]
        key_id: String,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Verify an upstream federated attestation or 30-year archival custody seal completely offline.
    VerifyUpstream {
        /// Path to a decapod.federated-attestation.v1 or decapod.archival-seal.v1 JSON file.
        #[clap(long)]
        artifact: PathBuf,
        /// Optional JSON file containing OfflineTrustPolicy (trusted Ed25519 key pins, expected anchors).
        #[clap(long)]
        policy: Option<PathBuf>,
        /// Optional expected repository ID.
        #[clap(long)]
        expected_repo_id: Option<String>,
        /// Optional expected commit SHA (matched against SHA-1 or SHA-256 anchor).
        #[clap(long)]
        expected_commit: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Append a tamper-evident hash-chained archival renewal / algorithm-migration link to an existing seal.
    Renew {
        /// Path to an existing decapod.archival-seal.v1 JSON file.
        #[clap(long)]
        seal: PathBuf,
        /// Renewal reason: scheduled-rollover, algorithm-migration, key-rotation, or hash-transition.
        #[clap(long, default_value = "algorithm-migration")]
        reason: String,
        /// Target NIST FIPS 204/205 PQ signature algorithm (ml-dsa-65, ml-dsa-87, slh-dsa-sha2-128s, slh-dsa-shake-256f).
        #[clap(long, default_value = "ml-dsa-87")]
        pq_alg: String,
        /// New PQ key identifier.
        #[clap(long, default_value = "pq-renewed-key")]
        pq_key_id: String,
        /// SHA-256 digest of the new PQ public key (sha256:<64-hex>).
        #[clap(long)]
        pq_public_key_sha256: String,
        /// Classical Ed25519 renewal signing key ID.
        #[clap(long, default_value = "ed25519-renewed")]
        key_id: String,
        /// Optional output path for the renewed seal JSON.
        #[clap(long)]
        out: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ActionCli {
    #[clap(subcommand)]
    pub command: ActionCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ActionCommand {
    /// Inspect the versioned host enforcement matrix without mutating state.
    Matrix {
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect accepted security policy, durable flow taint, causal witnesses, and readiness status for this workspace.
    Status {
        /// Claimed task ID for custody and witness binding.
        #[clap(long)]
        task_id: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Evaluate the four-question Intent · Custody · Trajectory · Proof security audit for the active task (#2047).
    Audit {
        /// Claimed task ID for audit binding.
        #[clap(long)]
        task_id: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Admit, execute through the required confined boundary, and reconcile a workspace file write with a causal witness.
    Write {
        /// Claimed task ID providing live execution custody.
        #[clap(long)]
        task_id: String,
        /// Repository-relative path to write inside the isolated worktree.
        #[clap(long)]
        path: String,
        /// UTF-8 file content to write (mutually exclusive with --from-file).
        #[clap(long, conflicts_with = "from_file")]
        content: Option<String>,
        /// Path to a local file whose UTF-8 content will be written atomically (mutually exclusive with --content).
        #[clap(long, conflicts_with = "content")]
        from_file: Option<PathBuf>,
        /// Stated engineering purpose bound to the admission decision and receipt.
        #[clap(long)]
        purpose: String,
        /// Optional OCI image reference when running under oci_confined profile.
        #[clap(long)]
        oci_image: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Admit, execute a command inside a rootless OCI container (--network=none, --cap-drop=ALL, --read-only), and reconcile causal witnesses.
    Exec {
        /// Claimed task ID providing live execution custody.
        #[clap(long)]
        task_id: String,
        /// OCI container image reference (falls back to accepted security.oci_image if configured).
        #[clap(long)]
        image: Option<String>,
        /// Repository-relative target paths expected to be written or observed (repeatable).
        #[clap(long = "target")]
        targets: Vec<String>,
        /// Stated engineering purpose bound to the admission decision and receipt.
        #[clap(long)]
        purpose: String,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
        /// Command and arguments to execute inside the confined OCI container.
        #[clap(last = true, required = true)]
        argv: Vec<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct AuthCli {
    #[clap(subcommand)]
    pub command: AuthCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum AuthCommand {
    /// Inspect enterprise auth session status read-only (zero-write, zero plaintext tokens, zero egress).
    Status {
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Inspect canonical decapod.principal.v1 identity read-only (zero-write, fail-closed on expired/revoked/mismatched sessions).
    Whoami {
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Authenticate a workforce human (OIDC/SAML PKCE/device) or non-human agent/workload (short-lived OIDC/SPIFFE/X.509 + DPoP; static keys forbidden).
    Login {
        /// Identity provider identifier (e.g. oidc, saml, okta, entra, spiffe).
        #[clap(long, default_value = "oidc")]
        idp: String,
        /// Authentication flow mode: device, pkce, or workload.
        #[clap(long, value_enum, default_value_t = crate::core::enterprise_auth::AuthFlowMode::Pkce)]
        mode: crate::core::enterprise_auth::AuthFlowMode,
        /// Principal kind override: human, non-human-agent, or workload.
        #[clap(long, value_enum)]
        principal_kind: Option<crate::core::enterprise_auth::PrincipalKind>,
        /// Principal subject identifier (e.g. OIDC sub, SAML NameID, or SPIFFE ID).
        #[clap(long)]
        subject: Option<String>,
        /// Delegating human principal subject ID (required for non-human-agent sessions).
        #[clap(long)]
        delegating_human: Option<String>,
        /// Principal role scope: admin, contributor, or observer.
        #[clap(long, value_enum, default_value_t = crate::core::enterprise_auth::PrincipalRole::Contributor)]
        role: crate::core::enterprise_auth::PrincipalRole,
        /// Organization scope grants (repeatable).
        #[clap(long = "org-scope")]
        org_scopes: Vec<String>,
        /// Repository scope grants (repeatable).
        #[clap(long = "repo-scope")]
        repo_scopes: Vec<String>,
        /// Initial assurance level: aal1 or aal2.
        #[clap(long, value_enum, default_value_t = crate::core::enterprise_auth::AssuranceLevel::Aal1)]
        aal: crate::core::enterprise_auth::AssuranceLevel,
        /// Bounded session lifetime in seconds (short-lived cap enforced for non-human principals).
        #[clap(long, default_value_t = crate::core::enterprise_auth::DEFAULT_SESSION_TTL_SECONDS)]
        ttl_seconds: i64,
        /// Principal revocation epoch at issuance.
        #[clap(long, default_value_t = 1)]
        revocation_epoch: u64,
        /// Delegating human SCIM/directory revocation epoch at issuance.
        #[clap(long)]
        delegator_revocation_epoch: Option<u64>,
        /// Credential assertion class (static-api-key is explicitly rejected with AUTH_STATIC_KEY_FORBIDDEN).
        #[clap(long, value_enum)]
        credential_type: Option<crate::core::enterprise_auth::AuthCredentialType>,
        /// Read credential/token assertion payload from stdin instead of argv.
        #[clap(long)]
        assertion_stdin: bool,
        /// Optional origin scope override (must be `local` or clean https:// origin).
        #[clap(long)]
        origin: Option<String>,
        /// Optional non-secret remote effective-policy snapshot JSON file to bind to this session.
        #[clap(long)]
        remote_snapshot: Option<PathBuf>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Elevate an active session to AAL2 for a bounded window when required by governed operations.
    #[clap(name = "step-up")]
    StepUp {
        /// Optional step-up challenge identifier.
        #[clap(long)]
        challenge_id: Option<String>,
        /// Step-up verification method: webauthn, fido2, totp, hardware_key, or passkey.
        #[clap(long, default_value = "webauthn")]
        method: String,
        /// Read step-up verification assertion from stdin (never echoed or logged).
        #[clap(long)]
        assertion_stdin: bool,
        /// Bounded AAL2 elevation lifetime in seconds.
        #[clap(long, default_value_t = crate::core::enterprise_auth::DEFAULT_STEP_UP_TTL_SECONDS)]
        ttl_seconds: i64,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Verify active session against principal and delegating-human/SCIM revocation epochs (fail-closed; invalidates local custody on revocation).
    #[clap(name = "verify-revocation")]
    VerifyRevocation {
        /// Observed authoritative principal revocation epoch.
        #[clap(long)]
        principal_epoch: Option<u64>,
        /// Observed authoritative delegating-human / SCIM revocation epoch.
        #[clap(long)]
        delegator_epoch: Option<u64>,
        /// Explicitly revoked subject identifiers (repeatable).
        #[clap(long = "revoked-subject")]
        revoked_subjects: Vec<String>,
        /// Path to authoritative JSON revocation feed file.
        #[clap(long)]
        epoch_file: Option<PathBuf>,
        /// Mark remote revocation authority explicitly offline/unavailable (fail-closed for active sessions).
        #[clap(long)]
        offline: bool,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Immediately invalidate local enterprise auth session custody and bound device key.
    Logout {
        /// Retain the bound Ed25519 DPoP device signing key while deleting the session record.
        #[clap(long)]
        keep_device_key: bool,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ConfigCli {
    #[clap(subcommand)]
    pub command: ConfigCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ConfigCommand {
    /// Inspect merged, strictly read-only effective runtime configuration (decapod.effective-config.v1) with zero writes and zero secrets.
    Effective {
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
        /// Skip remote policy observation and report remote status honestly as unobserved/unavailable.
        #[clap(long)]
        offline: bool,
        /// Optional path to a non-secret remote effective-config snapshot JSON file.
        #[clap(long)]
        remote_snapshot: Option<PathBuf>,
    },
    /// Resolve declared instance-owned external TOML configurations without granting governance authority (decapod.external-config.v1, #2602).
    External {
        /// Optional namespace filter.
        #[clap(long)]
        namespace: Option<String>,
        /// Include validated application values in output (default omits values for redacted provenance).
        #[clap(long)]
        include_values: bool,
        /// Redact fields marked sensitive when --include-values is set.
        #[clap(long)]
        redact_sensitive: bool,
        /// Optional Git revision to read .decapod/config.toml and external files from.
        #[clap(long)]
        rev: Option<String>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Expose the effective instance-owned path preservation set resolved from accepted local policy (decapod.upgrade.preservation.v1, #2601).
    Preservation {
        /// Optional Git revision to resolve accepted preservation policy from.
        #[clap(long)]
        rev: Option<String>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Plan a governed template upgrade without modifying the working tree (decapod.upgrade.plan.v1, #2601).
    UpgradePlan {
        /// Local accepted base commit revision (e.g., HEAD).
        #[clap(long)]
        base: String,
        /// Upstream template commit revision.
        #[clap(long)]
        upstream: String,
        /// Optional target branch ref (under refs/heads/) to write the single-parent candidate commit to.
        #[clap(long)]
        branch: Option<String>,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Verify a candidate upgrade commit against accepted local preservation policy (decapod.upgrade.verify.v1, #2601).
    UpgradeVerify {
        /// Local accepted base commit revision.
        #[clap(long)]
        base: String,
        /// Upstream template commit revision.
        #[clap(long)]
        upstream: String,
        /// Candidate upgrade commit or ref to verify.
        #[clap(long)]
        candidate: String,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
    /// Apply a verified upgrade candidate via fast-forward merge after re-checking base and cleanliness (decapod.upgrade.apply.v1, #2601).
    UpgradeApply {
        /// Local accepted base commit revision (must still equal HEAD).
        #[clap(long)]
        base: String,
        /// Upstream template commit revision.
        #[clap(long)]
        upstream: String,
        /// Verified candidate upgrade commit or ref to apply.
        #[clap(long)]
        candidate: String,
        /// Output format: 'text' or 'json'.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
        /// Shorthand for --format json.
        #[clap(long, conflicts_with = "format")]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct SecretCli {
    #[clap(subcommand)]
    pub command: SecretCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum SecretCommand {
    /// Zero-plaintext secret reference registry operations (`decapod.secret.ref.v1`).
    Ref(SecretRefCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct SecretRefCli {
    #[clap(subcommand)]
    pub command: SecretRefCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum SecretRefCommand {
    /// List validated zero-plaintext secret references from a registry JSON file.
    List {
        /// Path to a `decapod.secret.ref.v1` registry JSON file.
        #[clap(long)]
        registry: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect one validated secret reference by ID (metadata only; zero plaintext).
    Inspect {
        /// Path to a `decapod.secret.ref.v1` registry JSON file.
        #[clap(long)]
        registry: PathBuf,
        /// Secret reference ID (`secret_ref_id`).
        #[clap(long)]
        id: String,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Classify deterministic static-vs-target secret drift without storing secret values.
    Drift {
        /// Path to a `decapod.secret.ref.v1` registry JSON file.
        #[clap(long)]
        registry: PathBuf,
        /// Optional path to JSON array of target metadata observations.
        #[clap(long)]
        observations: Option<PathBuf>,
        /// Optional repeatable secret_ref_id values referenced in code/IaC.
        #[clap(long = "referenced")]
        referenced: Vec<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ExtCli {
    #[clap(subcommand)]
    pub command: ExtCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ExtCommand {
    /// Scaffold a deterministic starter plugin with manifest and sample RPC fixture (#2765).
    Init {
        /// Destination directory for the starter plugin.
        dir: PathBuf,
        /// Extension identifier (e.g. `acme.ext.observer`).
        #[clap(long)]
        name: String,
        /// Confinement carrier: `stdio` or `wasm`.
        #[clap(long, value_parser = ["stdio", "wasm"])]
        carrier: String,
        /// Packaging model: `open` (open source) or `closed` (closed-source compiled binary).
        #[clap(long, default_value = "open", value_parser = ["open", "closed"])]
        license: String,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Run author-lint checks only against a `decapod.extension-manifest.v1` file (`grants_readiness: false`, #2765).
    Lint {
        /// Path to a `decapod.extension-manifest.v1` JSON manifest.
        #[clap(long)]
        manifest: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Run the adversarial conformance harness against a `decapod.extension-manifest.v1` file.
    Verify {
        /// Path to a `decapod.extension-manifest.v1` JSON manifest.
        #[clap(long)]
        manifest: PathBuf,
        /// Optional path to the extension artifact bytes for SHA-256 verification.
        #[clap(long)]
        artifact: Option<PathBuf>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Run the sandboxed offline simulator exercising `decapod.plugin.rpc.v1` against a sample fixture (#2765).
    Simulate {
        /// Path to a `decapod.extension-manifest.v1` JSON manifest.
        #[clap(long)]
        manifest: PathBuf,
        /// Path to the local plugin executable or WASM component artifact.
        #[clap(long)]
        executable: PathBuf,
        /// Path to a `decapod.plugin.rpc.v1` sample JSON request fixture.
        #[clap(long)]
        fixture: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Build an immutable `decapod.plugin-release.v1` package and offline review evidence bundle (#2765).
    Package {
        /// Path to a `decapod.extension-manifest.v1` JSON manifest.
        #[clap(long)]
        manifest: PathBuf,
        /// Path to the compiled artifact bytes.
        #[clap(long)]
        artifact: PathBuf,
        /// Target triple (e.g. `wasm32-wasip2`, `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`).
        #[clap(long)]
        target: String,
        /// Output path for the release package JSON or bundle directory.
        #[clap(long)]
        out: PathBuf,
        /// Optional architecture override.
        #[clap(long)]
        arch: Option<String>,
        /// Optional ABI override.
        #[clap(long)]
        abi: Option<String>,
        /// Minimum Decapod runtime version required.
        #[clap(long, default_value = env!("CARGO_PKG_VERSION"))]
        min_runtime: String,
        /// Compatible plugin API version range.
        #[clap(long, default_value = "^1.0")]
        api_range: String,
        /// License packaging model: `open` or `closed`.
        #[clap(long, default_value = "open", value_parser = ["open", "closed"])]
        license: String,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Evaluate fail-closed Marketplace runtime admission (`decapod.marketplace-admission.v1`, #2764).
    Admit {
        /// Path to a `decapod.extension-manifest.v1` JSON manifest.
        #[clap(long)]
        manifest: PathBuf,
        /// Path to the extension artifact bytes.
        #[clap(long)]
        artifact: PathBuf,
        /// Target triple to cross-check against manifest carrier.
        #[clap(long)]
        target: String,
        /// Operation class: `install` or `run`.
        #[clap(long, default_value = "run", value_parser = ["install", "run"])]
        operation: String,
        /// Active Marketplace listing identifier.
        #[clap(long)]
        listing: Option<String>,
        /// Listing revision number.
        #[clap(long, default_value_t = 0)]
        listing_revision: u64,
        /// Publisher identifier.
        #[clap(long, default_value = "")]
        publisher_id: String,
        /// Host plugin API version.
        #[clap(long, default_value = "v1")]
        host_api: String,
        /// Monotonic policy epoch.
        #[clap(long, default_value_t = 0)]
        policy_epoch: u64,
        /// Optional JSON file containing platform release/grant signature proof envelope.
        #[clap(long)]
        proof: Option<PathBuf>,
        /// Optional JSON file containing revocation/permission admission policy.
        #[clap(long)]
        policy: Option<PathBuf>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// List open-source Tier-1 and Tier-2 reference read-only infrastructure providers.
    Providers {
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Preview a single self-contained `SKILL.md` offline before any account or upload (#2765).
    #[clap(name = "skill-preview")]
    SkillPreview {
        /// Path to a self-contained UTF-8 `SKILL.md` file.
        path: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct MarketplaceCli {
    #[clap(subcommand)]
    pub command: MarketplaceCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum MarketplaceCommand {
    /// Search public Marketplace listings.
    Search {
        #[clap(long)]
        query: Option<String>,
        #[clap(long)]
        carrier: Option<String>,
        #[clap(long, default_value_t = 20)]
        limit: usize,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect a Marketplace listing's compatible targets, carrier, and manifest.
    Inspect {
        listing_id: String,
        #[clap(long)]
        version: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Start or complete Marketplace browser/device authentication exchange.
    Login {
        /// Complete exchange using a previously issued device_code.
        #[clap(long)]
        device_code: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// List previously acquired Marketplace plugins for the active account.
    Library {
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Restore previously acquired plugins onto this device without re-acquiring.
    Restore {
        listing_id: Option<String>,
        #[clap(long)]
        target: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Download to staging, verify length/SHA-256/dual-root admission, and atomically install outside repo.
    Install {
        listing_id: String,
        #[clap(long)]
        version: Option<String>,
        #[clap(long)]
        target: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Stage and verify updates, preserving the prior admissible version on failure.
    Update {
        listing_id: Option<String>,
        #[clap(long)]
        target: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Pin or unpin an installed Marketplace plugin version.
    Pin {
        listing_id: String,
        #[clap(long)]
        version: Option<String>,
        #[clap(long)]
        unpin: bool,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect local outside-repo Marketplace store state, installed versions, pins, and receipts.
    Status {
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Atomically switch an installed plugin back to its prior verified version.
    Rollback {
        listing_id: String,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Remove an installed plugin binary while preserving independent offline install receipts.
    Remove {
        listing_id: String,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Clear local Marketplace session credentials.
    Logout {
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Synchronize explicit `[plugins]` pins from `.decapod/config.toml` via `#2768` (#2816).
    Sync {
        /// Synchronize from the current repository's `.decapod/config.toml` `[plugins]` pins.
        #[clap(long)]
        repo: bool,
        /// Optional target triple override.
        #[clap(long)]
        target: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Execute an admitted installed plugin through the governed `decapod.plugin.rpc.v1` host (#2816).
    Run {
        /// Installed plugin listing identifier (e.g. `official.handoff`).
        listing_id: String,
        /// Strict `decapod.plugin.rpc.v1` method (`capabilities`, `observe_graph`, `observe_delta`, `health`).
        method: String,
        /// JSON payload, or "-" to read one bounded JSON value from stdin.
        #[clap(long)]
        params: Option<String>,
        /// Optional domain operation name wrapped in `decapod.official.operation.v1` for `observe_delta`/`observe_graph`.
        #[clap(long)]
        operation: Option<String>,
        /// Optional explicit worktree directory bound to this invocation.
        #[clap(long)]
        worktree: Option<PathBuf>,
        /// Optional wall-time deadline override in milliseconds (clamped to manifest bounds).
        #[clap(long)]
        timeout_ms: Option<u64>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Verify a retained plugin run or install receipt offline with zero execution, network, or state mutation (#2816).
    #[clap(name = "verify-receipt")]
    VerifyReceipt {
        /// Retained receipt identifier (`run-...` or `rcpt-...`).
        receipt_id: String,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Request an authoritative purchase offer for the current principal (Pro, paid plugin, or approved service quote).
    Offer {
        /// Item kind (`pro`, `paid_plugin`, or `service_quote`).
        #[clap(long)]
        kind: String,
        /// Target item identifier (plan slug, plugin listing_id, or quote_id).
        #[clap(long)]
        item: String,
        /// Purchase scope (e.g., `organization:<id>`, `repository:<slug>`, `account`, or `engagement:<id>`).
        #[clap(long)]
        scope: String,
        /// Optional repository seat quantity (for Pro allocations).
        #[clap(long)]
        repo_seats: Option<u32>,
        /// Optional plugin release version (for paid plugins).
        #[clap(long)]
        version: Option<String>,
        /// Optional organization identifier.
        #[clap(long)]
        organization_id: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Initiate or idempotently resume a buyer-approved authenticated checkout handoff.
    Checkout {
        /// Item kind (`pro`, `paid_plugin`, or `service_quote`).
        #[clap(long)]
        kind: String,
        /// Target item identifier (plan slug, plugin listing_id, or quote_id).
        #[clap(long)]
        item: String,
        /// Purchase scope.
        #[clap(long)]
        scope: String,
        /// Optional repository seat quantity (for Pro allocations).
        #[clap(long)]
        repo_seats: Option<u32>,
        /// Optional plugin release version (for paid plugins).
        #[clap(long)]
        version: Option<String>,
        /// Optional organization identifier.
        #[clap(long)]
        organization_id: Option<String>,
        /// Explicit human-confirmed offer identifier (all `--confirm-*` flags required to initiate).
        #[clap(long)]
        confirm_offer_id: Option<String>,
        /// Explicit human-confirmed SHA-256 offer digest.
        #[clap(long)]
        confirm_offer_digest: Option<String>,
        /// Explicit human-confirmed amount in minor currency units.
        #[clap(long)]
        confirm_amount_minor: Option<u64>,
        /// Explicit human-confirmed ISO currency code.
        #[clap(long)]
        confirm_currency: Option<String>,
        /// Explicit human decline (leaves zero checkout and zero purchase).
        #[clap(long)]
        decline: bool,
        /// Run in headless short-lived browser handoff mode.
        #[clap(long)]
        headless: bool,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Resume and verify a durable checkout operation in a fresh process via authenticated provider-backed state.
    #[clap(name = "checkout-status")]
    CheckoutStatus {
        /// Opaque durable operation reference returned at checkout handoff.
        #[clap(long)]
        operation_ref: String,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// List locally persisted opaque checkout operation references (zero URLs, tokens, or card data).
    #[clap(name = "checkout-ops")]
    CheckoutOps {
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct WatcherCli {
    #[clap(subcommand)]
    pub command: WatcherCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum WatcherCommand {
    /// Run all checks in the offline one-shot watchlist
    Run,
}

#[derive(clap::Args, Debug)]
pub(crate) struct MachinesCli {
    #[clap(subcommand)]
    pub command: MachinesCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum MachinesCommand {
    /// Inspect current host's derived machine_id, registered slots, and offline lease status.
    Status {
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// List registered machines from `<project>.decapod` `refs/decapod/machines/*`.
    List {
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long)]
        include_retired: bool,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Monotonically retire a registered machine slot in `<project>.decapod`.
    Retire {
        #[clap(long = "machine-id")]
        machine_id: String,
        #[clap(long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct CryptoCli {
    #[clap(subcommand)]
    pub command: CryptoCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum CryptoCommand {
    /// Run a deterministic zero-write Cryptographic Bill of Materials (`decapod.cbom.v1`) scan.
    Cbom {
        /// Target directory to scan (defaults to current working directory).
        #[clap(long)]
        path: Option<PathBuf>,
        /// Optional bounded file limit.
        #[clap(long)]
        max_files: Option<usize>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ComplianceCli {
    #[clap(subcommand)]
    pub command: ComplianceCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ComplianceCommand {
    /// Evaluate declarative control mappings (`soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, `eu_ai_act.v1`).
    Check {
        /// Compliance framework identifier.
        #[clap(long, default_value = "soc2.v1")]
        framework: String,
        /// Optional path to JSON array of `ComplianceEvidenceItem` records.
        #[clap(long)]
        evidence: Option<PathBuf>,
        /// Repository identifier anchored into the pack.
        #[clap(long, default_value = "local/repository")]
        repo_id: String,
        /// Commit SHA (40-hex SHA-1 or 64-hex SHA-256) anchored into the pack.
        #[clap(long)]
        commit_sha: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Compile a deterministic Merkle-rooted `decapod.compliance_pack.v1` bundle.
    CompilePack {
        /// Compliance framework identifier.
        #[clap(long, default_value = "soc2.v1")]
        framework: String,
        /// Optional path to JSON array of `ComplianceEvidenceItem` records.
        #[clap(long)]
        evidence: Option<PathBuf>,
        /// Repository identifier anchored into the pack.
        #[clap(long, default_value = "local/repository")]
        repo_id: String,
        /// Commit SHA (40-hex SHA-1 or 64-hex SHA-256) anchored into the pack.
        #[clap(long)]
        commit_sha: Option<String>,
        /// Hash algorithm for Merkle tree: 'sha256' or 'sha3_256'.
        #[clap(long, default_value = "sha3_256", value_parser = ["sha256", "sha3_256"])]
        hash_alg: String,
        /// Optional output path to write the compiled compliance pack JSON.
        #[clap(long)]
        output: Option<PathBuf>,
    },
    /// Verify a compiled `decapod.compliance_pack.v1` bundle completely offline.
    VerifyPack {
        /// Path to the compiled compliance pack JSON file.
        #[clap(long)]
        pack: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct McpCli {
    #[clap(subcommand)]
    pub command: McpCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum McpCommand {
    /// Serve the bounded local stdio MCP JSON-RPC 2.0 adapter (exits cleanly on EOF/one-shot/shutdown)
    Serve {
        /// Handle a single JSON-RPC request frame and exit cleanly (test-safe)
        #[clap(long)]
        one_shot: bool,
        /// Optional maximum number of request frames to process before exiting
        #[clap(long)]
        max_requests: Option<usize>,
        /// Maximum incoming frame size in bytes
        #[clap(long, default_value_t = 262_144)]
        max_frame_bytes: usize,
        /// Maximum bytes per successful tools/list response, up to the server response limit
        #[clap(long)]
        tool_list_bytes: Option<std::num::NonZeroUsize>,
        /// Framing mode: auto, jsonl, or content-length
        #[clap(long, default_value = "auto", value_parser = ["auto", "jsonl", "content-length"])]
        framing: String,
        /// Opt-in mutating tool gate evaluation (verifies active local session and isolated worktree custody; fails closed otherwise)
        #[clap(long)]
        allow_mutations: bool,
    },
    /// Export deterministic MCP tool and resource schemas
    Schema {
        /// Output format: json or text
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Generate conflict-safe host MCP server configuration
    Config {
        /// Repository root directory (defaults to current working directory)
        #[clap(long)]
        root: Option<PathBuf>,
        /// Executable path override (defaults to current decapod binary path)
        #[clap(long)]
        executable: Option<PathBuf>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct A2aCli {
    #[clap(subcommand)]
    pub command: A2aCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum A2aCommand {
    /// Print the truthful A2A Agent Card describing only executable governance skills
    Card {
        /// Output format: json or text
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Validate a bounded A2A task/handoff envelope against local repository context
    Handoff {
        /// Path to JSON file containing `{ "envelope": ..., "local_context": ... }`
        #[clap(long, conflicts_with = "json")]
        input: Option<PathBuf>,
        /// Inline JSON containing `{ "envelope": ..., "local_context": ... }`
        #[clap(long, conflicts_with = "input")]
        json: Option<String>,
    },
    /// Serve the opt-in authenticated loopback HTTP A2A adapter (#873)
    Serve {
        /// Repository root directory (defaults to current working directory)
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Socket bind address (loopback required unless --allow-remote)
        #[clap(long, default_value = "127.0.0.1:0")]
        bind: String,
        /// Read Bearer auth token from stdin (recommended over argv)
        #[clap(long)]
        token_stdin: bool,
        /// Bearer auth token (or set DECAPOD_A2A_TOKEN)
        #[clap(long)]
        auth_token: Option<String>,
        /// Allow non-loopback bind/Host headers (default: loopback only)
        #[clap(long)]
        allow_remote: bool,
        /// Optional maximum number of HTTP requests to serve before exiting (INV-DAEMONLESS)
        #[clap(long)]
        max_requests: Option<usize>,
        /// Maximum incoming HTTP body size in bytes
        #[clap(long, default_value_t = 262_144)]
        max_body_bytes: usize,
        /// Repository identifier expected in incoming handoff envelopes
        #[clap(long)]
        repo_id: Option<String>,
        /// Expected accepted base commit SHA (defaults to current HEAD if omitted)
        #[clap(long)]
        base_sha: Option<String>,
        /// Expected current owner agent ID in local repository ground truth
        #[clap(long)]
        owner_agent: Option<String>,
        /// Minimum local custody lease generation
        #[clap(long, default_value_t = 1)]
        lease_generation: u64,
        /// Expected receiving agent ID for incoming handoffs
        #[clap(long)]
        receiver_agent: Option<String>,
        /// Override local verification epoch timestamp (for deterministic tests)
        #[clap(long)]
        now_epoch: Option<u64>,
    },
    /// Send a bounded A2A handoff envelope to a running `decapod a2a serve` endpoint (#873)
    Send {
        /// Target A2A HTTP endpoint URL (e.g. http://127.0.0.1:8080)
        #[clap(long)]
        url: String,
        /// Read Bearer auth token from stdin
        #[clap(long)]
        token_stdin: bool,
        /// Bearer auth token (or set DECAPOD_A2A_TOKEN)
        #[clap(long)]
        auth_token: Option<String>,
        /// Path to JSON file containing an `A2aHandoffEnvelope`
        #[clap(long, conflicts_with = "json")]
        input: Option<PathBuf>,
        /// Inline JSON `A2aHandoffEnvelope`
        #[clap(long, conflicts_with = "input")]
        json: Option<String>,
        /// Explicit Idempotency-Key header value (defaults to envelope content digest)
        #[clap(long)]
        idempotency_key: Option<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ObserveCli {
    #[clap(subcommand)]
    pub command: ObserveCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ObserveCommand {
    /// Read-only repository-bounded specs, manifest, and governance state projection (#1712)
    Specs {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value_t = 0)]
        offset: usize,
        #[clap(long, default_value_t = 64)]
        limit: usize,
        #[clap(long)]
        include_excerpts: bool,
        #[clap(long)]
        anchor_path: Option<String>,
        #[clap(long, default_value_t = 1)]
        start_line: usize,
        #[clap(long, default_value_t = 0)]
        end_line: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only agent activity, custody, witnessed-vs-declared path, and proof timeline (#1713)
    Timeline {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value_t = 0)]
        after_seq: u64,
        #[clap(long, default_value_t = 256)]
        limit: usize,
        #[clap(long)]
        stream: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only consistent Git + SQLite live workspace inventory, workunit activity, and source anchors (#860, #1714, #1723, #1727, #1728)
    Workspace {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value_t = 0)]
        offset: usize,
        #[clap(long, default_value_t = 512)]
        limit: usize,
        #[clap(long)]
        anchor_path: Option<String>,
        #[clap(long, default_value_t = 1)]
        start_line: usize,
        #[clap(long, default_value_t = 0)]
        end_line: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only validation-plan applicability, requirement coverage, and joint checks (#1730, #2239)
    ValidationPlan {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long = "require")]
        accepted_requirements: Vec<String>,
        #[clap(long)]
        subject_sha: Option<String>,
        #[clap(long)]
        expected_repo_id: Option<String>,
        #[clap(long)]
        expected_task_id: Option<String>,
        #[clap(long)]
        expected_policy_revision: Option<String>,
        #[clap(long)]
        expected_custody_holder: Option<String>,
        #[clap(long)]
        expected_lease_generation: Option<i64>,
        #[clap(long)]
        expected_grant_ref: Option<String>,
        #[clap(long)]
        backend_profile: Option<String>,
        #[clap(long)]
        schema_version: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only prospective PR manifest and verified publication correspondence (#1731)
    PrManifest {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long = "planned-file")]
        planned_scope_files: Vec<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only redacted provenance for agent context consultations (#1732)
    ContextProvenance {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value_t = 0)]
        offset: usize,
        #[clap(long, default_value_t = 64)]
        limit: usize,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        repo_id: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only deterministic time-series execution telemetry over governance and trajectory events (#1095)
    Telemetry {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long, default_value_t = 0)]
        after_seq: u64,
        #[clap(long, default_value_t = 256)]
        limit: usize,
        #[clap(long, default_value_t = 60)]
        bucket_seconds: u64,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        repo_id: Option<String>,
        #[clap(long)]
        expected_head_sha: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only supervisory re-entry revision-relative delta and bounded actionable human dependencies (#2053, #2054)
    Supervisory {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long)]
        baseline_ref: Option<String>,
        #[clap(long)]
        since_seq: Option<u64>,
        #[clap(long)]
        since_revision: Option<String>,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        intent_id: Option<String>,
        #[clap(long)]
        scope_filter: Option<String>,
        #[clap(long, default_value_t = 0)]
        offset: usize,
        #[clap(long, default_value_t = 64)]
        limit: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Read-only bounded logical evidence reference and historical accepted-branch revision resolution (#2127)
    EvidenceRef {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        #[clap(long)]
        kind: Option<String>,
        #[clap(long)]
        subject_id: Option<String>,
        #[clap(long)]
        repo_id: Option<String>,
        #[clap(long)]
        scope: Option<String>,
        #[clap(long)]
        revision: Option<String>,
        #[clap(long)]
        digest: Option<String>,
        #[clap(long)]
        expected_ref: Option<String>,
        #[clap(long)]
        purpose: Option<String>,
        #[clap(long)]
        max_bytes: Option<usize>,
        #[clap(long)]
        include_excerpt: bool,
        #[clap(long, default_value_t = true)]
        include_relations: bool,
        #[clap(long)]
        list_available: bool,
        #[clap(long, default_value_t = 32)]
        limit: usize,
        /// Full immutable commit OID for source-led provenance tracing (#2394)
        #[clap(long)]
        source_commit: Option<String>,
        /// Exact repo-relative file path at --source-commit (#2394)
        #[clap(long)]
        source_path: Option<String>,
        /// Optional expected sha256:<64hex> content digest of --source-commit:--source-path (#2394)
        #[clap(long)]
        source_content_sha256: Option<String>,
        /// Optional 1-based inclusive start line (reported honestly as file-level-only when unsupported)
        #[clap(long)]
        source_line_start: Option<usize>,
        /// Optional 1-based inclusive end line
        #[clap(long)]
        source_line_end: Option<usize>,
        /// Opaque pagination cursor returned by a prior source-provenance query
        #[clap(long)]
        cursor: Option<String>,
        /// Maximum commits scanned along --source-commit history (clamped to 1..=256)
        #[clap(long, default_value_t = 64)]
        max_commits_scanned: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Serve strictly read-only observability projections over authenticated loopback HTTP (#874, #1719, #1720)
    Serve {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Loopback bind address (fail-closed on non-loopback unless --allow-remote).
        #[clap(long, default_value = "127.0.0.1:0")]
        bind: String,
        /// Read bearer token from stdin so credentials never appear in argv.
        #[clap(long, conflicts_with = "auth_token")]
        token_stdin: bool,
        /// Bearer token (prefer --token-stdin or DECAPOD_OBSERVE_TOKEN).
        #[clap(long, conflicts_with = "token_stdin")]
        auth_token: Option<String>,
        /// Explicitly allow binding beyond loopback.
        #[clap(long)]
        allow_remote: bool,
        /// Bounded request cap for daemonless/test runs (INV-DAEMONLESS).
        #[clap(long)]
        max_requests: Option<usize>,
        /// Maximum request body size in bytes.
        #[clap(long, default_value_t = 262_144)]
        max_body_bytes: usize,
        /// Optional tenant scope enforcement header (`X-Decapod-Tenant`).
        #[clap(long)]
        tenant_id: Option<String>,
        /// Optional allowed repository IDs (`X-Decapod-Repo-Id`).
        #[clap(long = "repo-id")]
        allowed_repo_ids: Vec<String>,
        /// Explicitly revoked token IDs (`X-Decapod-Token-Id`).
        #[clap(long = "revoked-token-id")]
        revoked_token_ids: Vec<String>,
    },
    /// Read-only Commit-Throughline 22-entity 6-stratum Causal Graph projection (decapod.causal-graph.v1, #2446)
    Graph {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional validated SHA-1 or SHA-256 commit anchor.
        #[clap(long)]
        commit: Option<String>,
        /// Optional stratum filter (repeatable).
        #[clap(long = "stratum")]
        strata: Vec<String>,
        /// Optional entity kind filter (repeatable).
        #[clap(long = "entity-kind")]
        entity_kinds: Vec<String>,
        #[clap(long, default_value_t = 512)]
        max_nodes: usize,
        #[clap(long, default_value_t = 1024)]
        max_edges: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Local-first, zero-egress ingestion of non-authoritative external SDLC observations (#2446)
    Ingest {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Read JSON observation envelope from a local file.
        #[clap(long, conflicts_with = "stdin")]
        file: Option<PathBuf>,
        /// Read JSON observation envelope from stdin.
        #[clap(long, conflicts_with = "file")]
        stdin: bool,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Physically zero-write causal, epistemic, and delivery inquisition queries (#2447)
    Inquisition(InquisitionCli),
    /// Physically zero-write pre-merge counterfactual impact & what-if simulation kernel (#2460)
    Simulate {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional base Git ref/SHA for read-only diff simulation.
        #[clap(long)]
        base: Option<String>,
        /// Optional head Git ref/SHA for read-only diff simulation.
        #[clap(long)]
        head: Option<String>,
        /// Optional unified diff patch file evaluated purely in memory.
        #[clap(long)]
        patch: Option<PathBuf>,
        /// Optional JSON SimulationRequest file.
        #[clap(long)]
        request: Option<PathBuf>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Verify epistemic honesty and digest integrity of a decapod.simulation-report.v1 artifact (#2460)
    SimulateVerify {
        #[clap(long)]
        report: PathBuf,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct InquisitionCli {
    #[clap(subcommand)]
    pub command: InquisitionCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum InquisitionCommand {
    /// Bounded multi-hop blast-radius interrogation across specs, claims, proof gates, IaC, environments, and SLOs (#2447)
    Impact {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Target commit, file path, symbol, component, IaC unit, or entity ID (repeatable).
        #[clap(long = "target")]
        targets: Vec<String>,
        /// Optional base Git ref/SHA for base..head diff impact.
        #[clap(long)]
        base: Option<String>,
        /// Optional head Git ref/SHA for base..head diff impact.
        #[clap(long)]
        head: Option<String>,
        #[clap(long, default_value_t = 2)]
        max_hops: usize,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// 6-bucket epistemic coverage matrix with exact integer denominators and zero synthetic percentages (#2447)
    Coverage {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional stratum filter (repeatable).
        #[clap(long = "stratum")]
        strata: Vec<String>,
        /// Optional entity kind filter (repeatable).
        #[clap(long = "entity-kind")]
        entity_kinds: Vec<String>,
        /// Optional target commit SHA (40-hex SHA-1 or 64-hex SHA-256).
        #[clap(long)]
        commit: Option<String>,
        /// Optional repository scope path filter (repeatable).
        #[clap(long = "scope-path")]
        scope_paths: Vec<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Domain-agnostic SDLC causal attribution with ranked competing hypotheses and CauseUnknown abstention (#2447)
    RootCause {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Baseline known-good Git ref or commit anchor.
        #[clap(long)]
        baseline: Option<String>,
        /// Failure/incident Git ref or commit anchor.
        #[clap(long)]
        failure: Option<String>,
        /// Subject identifier for the observed failure, alert, or incident.
        #[clap(long)]
        subject: Option<String>,
        #[clap(long)]
        baseline_epoch: Option<i64>,
        #[clap(long)]
        failure_epoch: Option<i64>,
        /// Claimed conclusion scope (symbol|file|module|commit|service|iac_stack|environment|fleet).
        #[clap(long, default_value = "service")]
        scope: String,
        /// Claimed conclusion metric (build_success|test_pass_rate|error_rate|latency_slo|availability_slo|drift_state|security_posture|proof_freshness).
        #[clap(long, default_value = "error_rate")]
        metric: String,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Trace the 8-link end-to-end custody chain and pin first_broken_link (#2447)
    DeliveryChain {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional target commit SHA (40-hex SHA-1 or 64-hex SHA-256).
        #[clap(long)]
        commit: Option<String>,
        /// Optional claimed task ID to verify custody linkage.
        #[clap(long)]
        task_id: Option<String>,
        /// Optional deployment environment filter.
        #[clap(long)]
        environment: Option<String>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Compose a zero-transcript PortableContextBundle v2 handoff envelope (#2447, #2881)
    Handoff {
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional claimed task ID to focus active custody.
        #[clap(long)]
        task_id: Option<String>,
        /// Optional decide session ID to include ADR rejected alternatives.
        #[clap(long)]
        session_id: Option<String>,
        /// Optional deployment environment filter.
        #[clap(long)]
        environment: Option<String>,
        /// Optional opaque continuation cursor returned by a prior paged handoff response.
        #[clap(long)]
        continuation_cursor: Option<String>,
        /// Maximum open obligations returned per page (1..=128, default 128).
        #[clap(long)]
        max_obligations_per_page: Option<usize>,
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct IntegrationCli {
    #[clap(subcommand)]
    pub command: IntegrationCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum IntegrationCommand {
    /// Read-only preview of Decapod repository integration ownership, edits, and active blockers.
    Preview {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text")]
        format: String,
    },
    /// Remove positively owned, unchanged Decapod repository integration while preserving project state.
    #[clap(alias = "uninstall")]
    Remove {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Explicitly authorize bounded removal of unchanged generated integration.
        #[clap(long)]
        authorize: bool,
        /// Reject mutations and direct caller to `decapod integration preview`.
        #[clap(long)]
        dry_run: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text")]
        format: String,
        /// Separate authority boundary flag for permanent state deletion (refused).
        #[clap(long)]
        purge_state: bool,
        /// Separate authority boundary flag for protected governance removal (refused).
        #[clap(long)]
        remove_protected_governance: bool,
    },
    /// Restore previously removed Decapod repository integration from a restoration manifest.
    Restore {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional path to a restoration manifest JSON file.
        #[clap(long)]
        manifest: Option<PathBuf>,
        /// Output format: text or json.
        #[clap(long, default_value = "text")]
        format: String,
    },
    /// Generate, install, or remove harness-native discovery and pre-bundling manifests (#875).
    Harness(HarnessCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct HarnessCli {
    #[clap(subcommand)]
    pub command: HarnessCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum HarnessCommand {
    /// Emit the honest 6-host harness compatibility matrix.
    Matrix {
        /// Output format: text or json.
        #[clap(long, default_value = "json", value_parser = ["text", "json"])]
        format: String,
    },
    /// Generate a harness-native discovery package manifest (JSON) without mutating disk.
    Generate {
        /// Target harness: codex, claude-code, antigravity, opencode, grok-build, pi.
        #[clap(long)]
        harness: String,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Executable path override (defaults to current decapod binary path).
        #[clap(long)]
        executable: Option<PathBuf>,
        /// Minimum required Decapod semver (refuses with version_skew when newer than binary).
        #[clap(long, default_value = "0.0.0")]
        min_version: String,
    },
    /// Install conflict-safe harness discovery configs and SKILL.md manifests into a repository.
    Install {
        /// Target harness (codex, claude-code, antigravity, opencode, grok-build, pi).
        #[clap(long, conflicts_with = "all")]
        harness: Option<String>,
        /// Install packages for all supported harnesses.
        #[clap(long, conflicts_with = "harness")]
        all: bool,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Executable path override (defaults to current decapod binary path).
        #[clap(long)]
        executable: Option<PathBuf>,
        /// Minimum required Decapod semver.
        #[clap(long, default_value = "0.0.0")]
        min_version: String,
    },
    /// Remove Decapod-owned entries from harness configs while preserving user settings.
    Remove {
        /// Target harness (codex, claude-code, antigravity, opencode, grok-build, pi).
        #[clap(long, conflicts_with = "all")]
        harness: Option<String>,
        /// Remove Decapod entries for all supported harnesses.
        #[clap(long, conflicts_with = "harness")]
        all: bool,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
    },
    /// Inspect installed harness config status, version skew, disabled state, and missing binary (#875).
    Status {
        /// Target harness (codex, claude-code, antigravity, opencode, grok-build, pi).
        #[clap(long, conflicts_with = "all")]
        harness: Option<String>,
        /// Inspect all supported harnesses.
        #[clap(long, conflicts_with = "harness")]
        all: bool,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
    },
    /// Update installed harness discovery packages with rollback snapshot and binary verification (#875).
    Update {
        /// Target harness (codex, claude-code, antigravity, opencode, grok-build, pi).
        #[clap(long, conflicts_with = "all")]
        harness: Option<String>,
        /// Update packages for all supported harnesses.
        #[clap(long, conflicts_with = "harness")]
        all: bool,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Executable path override (defaults to current decapod binary path).
        #[clap(long)]
        executable: Option<PathBuf>,
        /// Minimum required Decapod semver.
        #[clap(long, default_value = "0.0.0")]
        min_version: String,
    },
    /// Roll back the most recent harness install/update while preserving authored user config (#875).
    Rollback {
        /// Target harness (codex, claude-code, antigravity, opencode, grok-build, pi).
        #[clap(long, conflicts_with = "all")]
        harness: Option<String>,
        /// Roll back all harnesses that have a stored rollback snapshot.
        #[clap(long, conflicts_with = "harness")]
        all: bool,
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct BrokerCli {
    #[clap(subcommand)]
    pub command: BrokerCommand,
}

#[derive(clap::Args, Debug)]
pub(crate) struct StateCommitCli {
    #[clap(subcommand)]
    pub command: StateCommitCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum StateCommitCommand {
    /// Compute STATE_COMMIT for the current workspace
    Prove {
        /// Base commit SHA (required)
        #[clap(long)]
        base: String,
        /// Head commit SHA (defaults to current HEAD)
        #[clap(long)]
        head: Option<String>,
        /// Output file for scope_record.cbor
        #[clap(long, default_value = "scope_record.cbor")]
        output: PathBuf,
    },
    /// Verify a STATE_COMMIT matches current workspace
    Verify {
        /// Path to scope_record.cbor
        #[clap(long)]
        scope_record: PathBuf,
        /// Expected state_commit_root
        #[clap(long)]
        expected_root: Option<String>,
    },
    /// Explain the contents of a scope_record.cbor file
    Explain {
        /// Path to scope_record.cbor
        #[clap(long)]
        scope_record: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub(crate) enum BrokerCommand {
    /// Show the audit log of brokered mutations.
    Audit,
    /// Verify audit log integrity and detect crash-induced divergence.
    Verify,
    /// Preview or acknowledge a selected orphan audit entry; never repair database corruption.
    Repair {
        /// Pending event ID reported by `data broker verify`.
        #[clap(long)]
        event_id: String,
        /// Why the original writer is known to have stopped; preserved in the audit log.
        #[clap(long)]
        reason: String,
        /// Append an abandonment acknowledgment (default: read-only preview).
        #[clap(long)]
        apply: bool,
        /// Explicit human-reviewed confirmation required to `--apply` repair when writer
        /// liveness is `unknown` (e.g. legacy events lacking provenance or cross-host writes).
        #[clap(long)]
        acknowledge_unknown_writer: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct KnowledgeCli {
    #[clap(subcommand)]
    pub command: KnowledgeCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum KnowledgeCommand {
    /// Trace an exact advice item revision or the original advisory reference behind an adopted decision (#2737).
    Trace {
        #[clap(
            long,
            required_unless_present = "decision_record_id",
            requires = "item_revision",
            conflicts_with = "decision_record_id"
        )]
        item_id: Option<String>,
        #[clap(long, requires = "item_id")]
        item_revision: Option<String>,
        #[clap(long)]
        decision_record_id: Option<String>,
        #[clap(long, value_parser = ["repo", "root"])]
        scope: String,
        #[clap(long)]
        repo_id: Option<String>,
        #[clap(long)]
        cursor: Option<String>,
        #[clap(long, default_value_t = 32)]
        limit: usize,
        #[clap(long, default_value = "json", value_parser = ["json"])]
        format: String,
    },
    /// Add an entry to project knowledge
    Add {
        #[clap(long)]
        id: String,
        #[clap(long, default_value = "knowledge", value_parser = ["knowledge", "decision"])]
        kind: String,
        #[clap(long)]
        title: String,
        #[clap(long)]
        text: String,
        #[clap(long)]
        provenance: String,
        #[clap(long)]
        claim_id: Option<String>,
        #[clap(long)]
        merge_key: Option<String>,
        #[clap(long, default_value = "merge", value_parser = ["merge", "supersede", "reject"])]
        on_conflict: String,
        #[clap(long)]
        supersedes: Option<String>,
        /// Require the currently active entry (or active merge_key entry) to match this observed ID (#2126).
        #[clap(long)]
        expected_supersedes_id: Option<String>,
        #[clap(long, default_value = "root")]
        scope: String,
    },
    /// Search project knowledge
    Search {
        #[clap(long)]
        query: String,
    },
    /// Inspect one immutable record and its current or historical status
    Show {
        #[clap(long)]
        id: String,
    },
    /// Record explicit promotion of advisory/episodic knowledge into procedural class
    Promote {
        #[clap(long)]
        source_entry_id: String,
        #[clap(long = "evidence-ref")]
        evidence_refs: Vec<String>,
        #[clap(long)]
        approved_by: String,
        #[clap(long)]
        reason: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct RepoCli {
    #[clap(subcommand)]
    pub command: RepoCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum RepoCommand {
    /// Generate a deterministic summary of the repo
    Map,
    /// Generate a Markdown dependency graph (Mermaid format)
    Graph,
}

#[derive(clap::Args, Debug)]
pub(crate) struct GatekeeperCli {
    #[clap(subcommand)]
    pub command: GatekeeperCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum GatekeeperCommand {
    /// Check staged/changed files against safety gates
    Check {
        /// Files to check; repeat --paths for each file (defaults to Git staged files)
        #[clap(long)]
        paths: Option<Vec<String>>,
        /// Maximum diff size in bytes (default 10MB)
        #[clap(long)]
        max_diff_bytes: Option<u64>,
        /// Disable secret scanning
        #[clap(long)]
        no_secrets: bool,
        /// Disable dangerous pattern scanning
        #[clap(long)]
        no_dangerous: bool,
        /// Output format: text (default) or json
        #[clap(long, default_value = "text")]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub struct ProofCommandCli {
    #[clap(subcommand)]
    pub command: ProofSubCommand,
}

#[derive(Subcommand, Debug)]
pub enum ProofSubCommand {
    /// Run all configured proofs
    Run,
    /// Run a specific proof by name
    Test {
        #[clap(long)]
        name: String,
    },
    /// Show proof configuration and results
    List,
    /// Reconcile executed proof observations from the verification journal into authoritative health evidence
    Reconcile {
        /// Optional specific operation/event ID to reconcile
        #[clap(long)]
        operation_id: Option<String>,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct SchemaCli {
    /// Format: json | md
    #[clap(long, default_value = "json")]
    pub format: String,
    /// Optional: filter by subsystem name
    #[clap(long)]
    pub subsystem: Option<String>,
    /// Force deterministic output (removes volatile timestamps)
    #[clap(long)]
    pub deterministic: bool,
}

#[derive(clap::Args, Debug)]
pub(crate) struct PreflightCli {
    /// Operation to preflight (e.g., todo.add, validate, workspace.ensure)
    #[clap(long)]
    pub op: Option<String>,
    /// Output format: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
    /// Session ID to preflight for
    #[clap(long)]
    pub session: Option<String>,
}

#[derive(clap::Args, Debug)]
pub(crate) struct ImpactCli {
    /// Comma-separated list of changed files
    #[clap(long)]
    pub changed_files: Option<String>,
    /// Output format: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
    /// Predict mode: don't actually run gates, just predict
    #[clap(long)]
    pub predict: bool,
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferCli {
    /// Subcommand: boundary, init, orientation, validate, budget, or qualify-local
    #[clap(subcommand)]
    pub command: InferCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum InferCommand {
    /// Cooperative host boundary over existing kernel owners; never executes arbitrary tools
    Boundary(crate::core::interop::native_boundary::Cli),
    /// Initialize inference context: returns selected_context, excluded_context, token_budget
    Init(InferInitCli),
    /// Return a precise orientation packet before agent inference
    Orientation(InferOrientationCli),
    /// Validate inference result against intent and proof expectations
    Validate(InferValidateCli),
    /// Estimate token budget for a given intent and context
    Budget(InferBudgetCli),
    /// Qualify a loopback-only local open-weight inference endpoint (read-only, non-authoritative)
    QualifyLocal(InferQualifyLocalCli),
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferQualifyLocalCli {
    /// Loopback HTTP endpoint base URL (127.0.0.1, localhost, or [::1] only)
    #[clap(long)]
    pub endpoint: String,
    /// Requested model identifier on the local endpoint
    #[clap(long)]
    pub model: String,
    /// Local server API dialect: openai | ollama | custom
    #[clap(long, default_value = "openai", value_parser = ["openai", "ollama", "custom"])]
    pub dialect: String,
    /// Optional expected model revision pin
    #[clap(long)]
    pub revision: Option<String>,
    /// Optional expected model digest pin (sha256:<64 lowercase hex>)
    #[clap(long)]
    pub digest: Option<String>,
    /// Per-request wall-clock timeout in milliseconds
    #[clap(long, default_value_t = 10_000)]
    pub timeout_ms: u64,
    /// Probe model identity and capabilities only without running an advisory smoke request
    #[clap(long)]
    pub probe_only: bool,
    /// Output format: json | text
    #[clap(long, default_value = "json", value_parser = ["json", "text"])]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferOrientationCli {
    /// Task intent (what the human asked for)
    #[clap(long)]
    pub intent: Option<String>,
    /// Optional specific task ID
    #[clap(long)]
    pub task_id: Option<String>,
    /// Accepted clarifications fused into full governing intent (#1981)
    #[clap(long = "clarification")]
    pub clarifications: Vec<String>,
    /// Affected workspace-relative paths used for surface/domain discovery (#1981)
    #[clap(long = "affected-path")]
    pub affected_paths: Vec<String>,
    /// Optional bounded reflection request JSON (task, submission, operation, paths).
    #[clap(long)]
    pub reflection: Option<String>,
    /// Format output: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferInitCli {
    /// Task intent (what the human asked for)
    #[clap(long)]
    pub intent: String,
    /// Comma-separated list of relevant files/directories to consider
    #[clap(long)]
    pub context: Option<String>,
    /// Format output: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferValidateCli {
    /// The model output to validate
    #[clap(long)]
    pub result: String,
    /// Original intent
    #[clap(long)]
    pub intent: String,
    /// Format output: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct InferBudgetCli {
    /// Task intent
    #[clap(long)]
    pub intent: String,
    /// Files to include in context
    #[clap(long)]
    pub context: Option<String>,
    /// Format output: json | text
    #[clap(long, default_value = "json")]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct AnalyzeCli {
    /// Target directory to analyze (defaults to current working directory).
    pub path: Option<PathBuf>,
    /// Explicitly assert zero-mutation read-only analysis mode (always enforced).
    #[clap(long = "read-only")]
    pub read_only: bool,
    /// Output format: text or json.
    #[clap(long, default_value = "text", value_parser = ["text", "json"])]
    pub format: String,
    /// Maximum number of files inspected during bounded traversal (1..=50000).
    #[clap(long, default_value_t = 2_000)]
    pub max_files: usize,
    /// Maximum cumulative file bytes read during bounded traversal.
    #[clap(long, default_value_t = 4 * 1024 * 1024)]
    pub max_bytes: u64,
    /// Wall-clock analysis timeout in milliseconds (100..=60000).
    #[clap(long, default_value_t = 15_000)]
    pub timeout_ms: u64,
    /// Emit an advisory draft capability/spec report in output without writing files.
    #[clap(long = "draft-spec")]
    pub draft_spec: bool,
}

#[derive(clap::Args, Debug)]
pub(crate) struct DiscoverCli {
    /// Target Git repository path to discover (defaults to current working directory).
    pub path: Option<PathBuf>,
    /// Output format: text or json.
    #[clap(long, default_value = "text", value_parser = ["text", "json"])]
    pub format: String,
    /// Committed Git revision to inspect (defaults to HEAD).
    #[clap(long, default_value = "HEAD")]
    pub rev: String,
    /// Maximum committed tree entries scanned (1..=200000).
    #[clap(long, default_value_t = 50_000)]
    pub max_files: usize,
    /// Maximum cumulative committed blob bytes inspected (1..=67108864).
    #[clap(long, default_value_t = 8 * 1024 * 1024)]
    pub max_bytes: u64,
}

#[derive(clap::Args, Debug, Clone)]
pub(crate) struct OnboardingCli {
    /// Target directory to inspect (defaults to current working directory).
    #[clap(short, long)]
    pub dir: Option<PathBuf>,
    /// Output format: text or json.
    #[clap(long, default_value = "text", value_parser = ["text", "json"])]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct VerifyAdmissionCli {
    /// Path to the detached admission receipt envelope JSON file.
    #[clap(long, value_name = "PATH")]
    pub receipt: PathBuf,
    /// Path to the pinned public trust root JSON file.
    #[clap(long, value_name = "PATH")]
    pub trust_root: PathBuf,
    /// Expected candidate Git commit OID (SHA-1 or SHA-256).
    #[clap(long = "candidate-commit", value_name = "SHA")]
    pub candidate_commit: String,
    /// Expected candidate Git tree OID.
    #[clap(long = "candidate-tree", value_name = "SHA")]
    pub candidate_tree: String,
    /// Expected accepted base Git commit OID.
    #[clap(long = "accepted-base-commit", value_name = "SHA")]
    pub accepted_base_commit: String,
    /// Expected accepted base Git tree OID.
    #[clap(long = "accepted-base-tree", value_name = "SHA")]
    pub accepted_base_tree: String,
    /// Expected canonical Git target ref (e.g. refs/heads/main).
    #[clap(long = "target-ref", value_name = "REF")]
    pub target_ref: String,
    /// Expected policy digest (`sha256:<64hex>`).
    #[clap(long = "policy-digest", value_name = "SHA256")]
    pub policy_digest: String,
    /// Expected specs manifest digest (`sha256:<64hex>`).
    #[clap(long = "manifest-digest", value_name = "SHA256")]
    pub manifest_digest: String,
    /// Expected release entrypoint fingerprints digest (`sha256:<64hex>`).
    #[clap(long = "release-fingerprints-digest", value_name = "SHA256")]
    pub release_fingerprints_digest: String,
    /// Expected governance checkpoints digest (`sha256:<64hex>`).
    #[clap(long = "checkpoints-digest", value_name = "SHA256")]
    pub checkpoints_digest: String,
    /// Optional expected project identifier (defaults to trust_root.project_id).
    #[clap(long = "project-id", value_name = "ID")]
    pub project_id: Option<String>,
    /// Optional expected tenant identifier (defaults to trust_root.tenant_id).
    #[clap(long = "tenant-id", value_name = "ID")]
    pub tenant_id: Option<String>,
    /// Optional evaluation Unix timestamp in seconds (defaults to current UTC time).
    #[clap(long = "now-epoch", value_name = "SECS")]
    pub now_epoch: Option<u64>,
    /// Maximum tolerated clock skew in seconds (defaults to 300).
    #[clap(long = "max-clock-skew-secs", default_value_t = crate::core::admission_receipt::DEFAULT_ADMISSION_CLOCK_SKEW_SECS)]
    pub max_clock_skew_secs: u64,
    /// Output format: 'json' or 'text'.
    #[clap(long, default_value = "json", value_parser = ["json", "text"])]
    pub format: String,
}

#[derive(clap::Args, Debug)]
pub(crate) struct VerifyEnvelopeCli {
    #[clap(subcommand)]
    pub command: VerifyEnvelopeCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum VerifyEnvelopeCommand {
    /// Evaluate a `decapod.verification-envelope.v1` JSON receipt bundle without mutating repository state.
    Evaluate {
        /// Path to the verification envelope JSON file.
        #[clap(long)]
        input: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Validate a content-addressed `decapod.ai-lineage.v1` AI/ML artifact lineage manifest.
    #[clap(name = "ai-lineage")]
    AiLineage {
        /// Path to the AI/ML lineage manifest JSON file.
        #[clap(long)]
        input: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct DataGovCli {
    #[clap(subcommand)]
    pub command: DataGovCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum DataGovCommand {
    /// Classify a schema evolution diff (SQL, Protobuf, OpenAPI 3.x, JSON Schema, GraphQL) fail-closed.
    #[clap(name = "schema-diff")]
    SchemaDiff {
        /// Schema format: sql, protobuf, openapi3, json_schema, or graphql.
        #[clap(long = "schema-format")]
        schema_format: String,
        /// Path to the accepted base schema file.
        #[clap(long)]
        before: PathBuf,
        /// Path to the candidate schema file.
        #[clap(long)]
        after: PathBuf,
        /// Optional sha256:<64-hex> approval receipt digest.
        #[clap(long)]
        approval_digest: Option<String>,
        /// Optional sha256:<64-hex> backup receipt digest.
        #[clap(long)]
        backup_receipt_digest: Option<String>,
        /// Optional expand-contract obligation identifier.
        #[clap(long)]
        expand_contract_id: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Classify field names strictly via metadata against `.decapod/data-catalog.toml` (zero row sampling).
    Classify {
        /// Optional explicit data-catalog TOML path (defaults to .decapod/data-catalog.toml if present).
        #[clap(long)]
        catalog: Option<PathBuf>,
        /// Comma-separated field names to classify.
        #[clap(long)]
        fields: String,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Audit declared sinks and repo-local egress allowlists strictly via metadata (zero row sampling).
    #[clap(name = "egress-audit")]
    EgressAudit {
        /// Optional explicit data-catalog TOML path.
        #[clap(long)]
        catalog: Option<PathBuf>,
        /// Path to a JSON file containing declared `SinkBinding` entries.
        #[clap(long)]
        sinks: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct MeterCli {
    #[clap(subcommand)]
    pub command: MeterCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum MeterCommand {
    /// Normalize and validate commit-correlated exact-integer resource counters (zero floats).
    Record {
        /// Path to a JSON payload with `correlation` and `counters`.
        #[clap(long)]
        input: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Ingest vendor-neutral FinOps FOCUS 1.0 / OpenCost usage JSON into `decapod.resource-metering.v1`.
    #[clap(name = "ingest-focus")]
    IngestFocus {
        /// Path to a JSON array of `FocusUsageRecord` entries.
        #[clap(long)]
        input: PathBuf,
        /// 40-char lowercase hex commit SHA.
        #[clap(long)]
        commit_sha: String,
        /// Optional branch name.
        #[clap(long)]
        branch: Option<String>,
        /// Optional release tag.
        #[clap(long)]
        tag: Option<String>,
        /// Optional IaC apply reference.
        #[clap(long)]
        iac_apply_ref: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Render a validated exact-integer resource metering report without mutating state.
    Report {
        /// Path to a `decapod.resource-metering.v1` JSON report.
        #[clap(long)]
        input: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Compare candidate vs base exact-integer resource metering reports for regressions.
    #[clap(name = "regression-check")]
    RegressionCheck {
        /// Path to base commit `decapod.resource-metering.v1` JSON report.
        #[clap(long)]
        base: PathBuf,
        /// Path to candidate commit `decapod.resource-metering.v1` JSON report.
        #[clap(long)]
        candidate: PathBuf,
        /// Maximum tolerated regression in basis points (default 1000 = 10%).
        #[clap(long, default_value_t = 1_000)]
        max_regression_bps: u32,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct IdentityCli {
    #[clap(subcommand)]
    pub command: IdentityCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum IdentityCommand {
    /// Validate a `decapod.principal.v1` descriptor (zero static keys on NHI, leases, revocation fencing).
    Principal {
        /// Path to a principal descriptor JSON file.
        #[clap(long)]
        input: PathBuf,
        /// Authoritative current Unix timestamp in seconds.
        #[clap(long)]
        now_unix: u64,
        /// Minimum valid monotonic revocation epoch floor.
        #[clap(long, default_value_t = 0)]
        min_revocation_epoch: u64,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Evaluate a compositional RBAC + ABAC + ReBAC authorization request fail-closed.
    Authz {
        /// Path to a `CompositionalAuthzRequest` JSON file.
        #[clap(long)]
        input: PathBuf,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Validate inbound/outbound OIDC/SAML/SPIFFE/X.509 federation claims metadata (zero static secrets).
    Federation {
        /// Path to a `FederationDescriptor` JSON file.
        #[clap(long)]
        input: PathBuf,
        /// Authoritative current Unix timestamp in seconds.
        #[clap(long)]
        now_unix: u64,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct ScorecardCli {
    #[clap(subcommand)]
    pub command: ScorecardCommand,
}

#[derive(Subcommand, Debug)]
pub(crate) enum ScorecardCommand {
    /// Evaluate evidence-backed engineering maturity scorecard read-only (`grants_readiness=false`).
    #[clap(name = "evaluate", visible_alias = "eval")]
    Evaluate {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional path to a declarative rubric file (TOML or JSON).
        #[clap(long)]
        rubric: Option<PathBuf>,
        /// Optional path to a JSON array of digested `RuleEvidenceInput` observations.
        #[clap(long)]
        evidence: Option<PathBuf>,
        /// Optional minimum required maturity tier policy (`bronze|silver|gold|platinum`).
        #[clap(long)]
        min_tier: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Explain per-rule scorecard verdicts, evidence digests, and missing-proof remediation hints.
    Explain {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional path to a declarative rubric file (TOML or JSON).
        #[clap(long)]
        rubric: Option<PathBuf>,
        /// Optional path to a JSON array of digested `RuleEvidenceInput` observations.
        #[clap(long)]
        evidence: Option<PathBuf>,
        /// Optional rule ID filter.
        #[clap(long)]
        rule: Option<String>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Inspect the active declarative production-readiness rubric schema without mutating state.
    Rubric {
        /// Repository root directory (defaults to current working directory).
        #[clap(short, long)]
        dir: Option<PathBuf>,
        /// Optional path to a declarative rubric file (TOML or JSON).
        #[clap(long)]
        rubric: Option<PathBuf>,
        /// Output format: 'json' or 'text'.
        #[clap(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct DemoCli {
    /// Demo to run: interlock
    #[clap(long, default_value = "interlock")]
    pub demo: String,
}

#[cfg(test)]
#[path = "../../tests/unit/cli_tests.rs"]
mod tests;
