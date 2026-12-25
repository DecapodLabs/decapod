//! Read-only, zero-network agent onboarding inspection entrypoint (`decapod onboarding`).
//!
//! Inspects the exact Git root, installed Decapod version, whether `.decapod/`
//! is already initialized (`initialized_resume` vs `uninitialized_bootstrap`),
//! existing repository instruction files to preserve, and active backend, then
//! emits only exact supported CLI commands verified in this binary.
//!
//! Invariants:
//! - Strictly read-only (`OperationClass::AnalyzeReadOnly`, `mutations_performed = 0`).
//! - Zero network probes (`network_probes_performed = 0`) and zero automatic
//!   enrollment, checkout, or sign-in mutations.
//! - Never instructs an agent to reinitialize an already-governed repository.

use crate::cli::{BackendType, DecapodProjectConfig, OnboardingCli};
use crate::core::analyze::OperationClass;
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Versioned schema identifier for `decapod onboarding --format json`.
pub const ONBOARDING_SCHEMA_VERSION: &str = "decapod.onboarding.v1";

/// Embedded agent documentation ID for the truthful product field guide.
pub const PRODUCT_FIELD_GUIDE_DOC_ID: &str = "docs/agent/product-field-guide.md";

/// Canonical public documentation URL.
pub const DOCUMENTATION_URL: &str = "https://decapodlabs.ai/docs/decapod/";

const MAX_INSTRUCTION_PEEK_BYTES: u64 = 64 * 1024;

const INSTRUCTION_CANDIDATE_PATHS: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    "CODEX.md",
    ".cursorrules",
    ".github/copilot-instructions.md",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingState {
    InitializedResume,
    UninitializedBootstrap,
}

impl OnboardingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InitializedResume => "initialized_resume",
            Self::UninitializedBootstrap => "uninitialized_bootstrap",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExistingInstructionFile {
    pub path: String,
    pub decapod_managed: bool,
    pub has_custom_instructions: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProductFieldGuideRef {
    pub doc_id: String,
    pub command: String,
    pub argv: Vec<String>,
    pub distinct_from_constitution: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnboardingStep {
    pub order: usize,
    pub action: String,
    pub command: String,
    pub argv: Vec<String>,
    pub purpose: String,
    pub mutates_repo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnboardingReport {
    pub schema_version: String,
    pub operation_class: String,
    pub read_only: bool,
    pub mutations_performed: usize,
    pub network_probes_performed: usize,
    pub decapod_version: String,
    pub inspected_path: String,
    pub repo_root: String,
    pub git_root: Option<String>,
    pub in_git_repo: bool,
    pub state: OnboardingState,
    pub decapod_initialized: bool,
    pub should_reinitialize: bool,
    pub active_backend: Option<String>,
    pub default_backend: String,
    pub local_offline_usable: bool,
    pub existing_instruction_files: Vec<ExistingInstructionFile>,
    pub preserve_existing_instructions: bool,
    pub instruction_preservation_notice: String,
    pub product_field_guide: ProductFieldGuideRef,
    pub documentation_url: String,
    pub guidance: String,
    pub next_steps: Vec<OnboardingStep>,
    pub boundaries: Vec<String>,
}

/// Inspect repository onboarding state strictly read-only with zero network calls.
pub fn inspect_onboarding(target_dir: &Path) -> Result<OnboardingReport, DecapodError> {
    if !target_dir.exists() {
        return Err(DecapodError::NotFound(format!(
            "Target directory does not exist: {}",
            target_dir.display()
        )));
    }
    if !target_dir.is_dir() {
        return Err(DecapodError::ValidationError(format!(
            "Target path is not a directory: {}",
            target_dir.display()
        )));
    }

    let inspected = fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let git_root_path = detect_git_root_readonly(&inspected);
    let in_git_repo = git_root_path.is_some();
    let repo_root_path = git_root_path.clone().unwrap_or_else(|| inspected.clone());

    let decapod_dir = repo_root_path.join(".decapod");
    let decapod_initialized = decapod_dir.is_dir();
    let state = if decapod_initialized {
        OnboardingState::InitializedResume
    } else {
        OnboardingState::UninitializedBootstrap
    };

    let active_backend = if decapod_initialized {
        Some(detect_active_backend_readonly(&repo_root_path))
    } else {
        None
    };

    let existing_instruction_files = detect_existing_instruction_files(&repo_root_path);
    let preserve_existing_instructions = !existing_instruction_files.is_empty();
    let instruction_preservation_notice =
        build_instruction_preservation_notice(&existing_instruction_files, decapod_initialized);

    let product_field_guide = ProductFieldGuideRef {
        doc_id: PRODUCT_FIELD_GUIDE_DOC_ID.to_string(),
        command: "decapod docs show product-field-guide --source embedded".to_string(),
        argv: vec![
            "decapod".to_string(),
            "docs".to_string(),
            "show".to_string(),
            "product-field-guide".to_string(),
            "--source".to_string(),
            "embedded".to_string(),
        ],
        distinct_from_constitution: true,
    };

    let (guidance, next_steps) = match state {
        OnboardingState::InitializedResume => (
            "Repository already has .decapod/ governance initialized. Resume existing custody, plans, and living specifications; do NOT reinitialize or overwrite .decapod/.".to_string(),
            build_resume_steps(&product_field_guide),
        ),
        OnboardingState::UninitializedBootstrap => (
            if in_git_repo {
                "Git repository is not yet initialized for Decapod. Inspect any existing project instruction files so their rules and authority are preserved, then run the non-interactive local bootstrap steps below.".to_string()
            } else {
                "Directory is not inside a Git repository and is not initialized for Decapod. Initialize Git or target a Git repository root, preserve any existing project instructions, and run the non-interactive local bootstrap steps below.".to_string()
            },
            build_bootstrap_steps(&product_field_guide),
        ),
    };

    Ok(OnboardingReport {
        schema_version: ONBOARDING_SCHEMA_VERSION.to_string(),
        operation_class: OperationClass::AnalyzeReadOnly.as_str().to_string(),
        read_only: true,
        mutations_performed: 0,
        network_probes_performed: 0,
        decapod_version: env!("CARGO_PKG_VERSION").to_string(),
        inspected_path: inspected.display().to_string(),
        repo_root: repo_root_path.display().to_string(),
        git_root: git_root_path.map(|p| p.display().to_string()),
        in_git_repo,
        state,
        decapod_initialized,
        should_reinitialize: false,
        active_backend,
        default_backend: "state".to_string(),
        local_offline_usable: true,
        existing_instruction_files,
        preserve_existing_instructions,
        instruction_preservation_notice,
        product_field_guide,
        documentation_url: DOCUMENTATION_URL.to_string(),
        guidance,
        next_steps,
        boundaries: vec![
            "Read-only local inspection only: zero filesystem mutations, zero network probes, and zero automatic enrollment or sign-in.".to_string(),
            "Decapod State (backend = \"state\") is the free, unlimited, offline, and account-independent default for new installations (Git-native <repo>.decapod sidecar with zero local decapod.db), including single-machine multi-agent work; legacy SQLite (backend = \"local\") remains available via --backend local.".to_string(),
            "Existing project instruction files and repository authority must be preserved.".to_string(),
            "Onboarding inspection never grants validation proof, workspace custody, or publication authority.".to_string(),
        ],
    })
}

pub(crate) fn run_onboarding_cli(cli: OnboardingCli) -> Result<(), DecapodError> {
    let target_dir = match cli.dir {
        Some(dir) => dir,
        None => std::env::current_dir().map_err(DecapodError::IoError)?,
    };
    let report = inspect_onboarding(&target_dir)?;
    if cli.format.eq_ignore_ascii_case("json") {
        let json = serde_json::to_string_pretty(&report)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        println!("{json}");
    } else {
        print!("{}", format_onboarding_text(&report));
    }
    Ok(())
}

pub fn format_onboarding_text(report: &OnboardingReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Decapod Onboarding Inspection ({})\n",
        report.schema_version
    ));
    out.push_str(&format!("Decapod version: {}\n", report.decapod_version));
    out.push_str(&format!(
        "Operation class: {} (read_only={}, mutations={}, network_probes={})\n",
        report.operation_class,
        report.read_only,
        report.mutations_performed,
        report.network_probes_performed
    ));
    out.push_str(&format!("State: {}\n", report.state.as_str()));
    out.push_str(&format!(
        "Git root: {}\n",
        report
            .git_root
            .as_deref()
            .unwrap_or("(not a git repository)")
    ));
    out.push_str(&format!(
        "Active backend: {}\n",
        report
            .active_backend
            .as_deref()
            .unwrap_or("(uninitialized; default state)")
    ));
    out.push_str(&format!(
        "Should reinitialize: {}\n",
        report.should_reinitialize
    ));
    out.push_str(&format!("Guidance: {}\n", report.guidance));
    if !report.existing_instruction_files.is_empty() {
        out.push_str("Existing instruction files:\n");
        for entry in &report.existing_instruction_files {
            out.push_str(&format!(
                "  - {} (decapod_managed={}, custom_instructions={})\n",
                entry.path, entry.decapod_managed, entry.has_custom_instructions
            ));
        }
    }
    out.push_str(&format!(
        "Instruction preservation: {}\n",
        report.instruction_preservation_notice
    ));
    out.push_str(&format!(
        "Product field guide: {} (`{}`)\n",
        report.product_field_guide.doc_id, report.product_field_guide.command
    ));
    out.push_str(&format!("Documentation: {}\n", report.documentation_url));
    out.push_str("Supported next steps:\n");
    for step in &report.next_steps {
        let mode = if step.mutates_repo {
            "writes repo"
        } else {
            "read-only"
        };
        out.push_str(&format!(
            "  {}. `{}` [{}] - {}\n",
            step.order, step.command, mode, step.purpose
        ));
    }
    out
}

fn detect_git_root_readonly(dir: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .args([
            "-C",
            &dir.to_string_lossy(),
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "rev-parse",
            "--show-toplevel",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(&raw);
    Some(fs::canonicalize(&path).unwrap_or(path))
}

fn detect_active_backend_readonly(repo_root: &Path) -> String {
    match DecapodProjectConfig::load(repo_root) {
        Ok(cfg) => match cfg.repo.effective_backend() {
            BackendType::Local => "local".to_string(),
            BackendType::State => "state".to_string(),
            BackendType::Cloud => "darkmatter".to_string(),
        },
        Err(_) => "local".to_string(),
    }
}

fn detect_existing_instruction_files(repo_root: &Path) -> Vec<ExistingInstructionFile> {
    let mut found = Vec::new();
    for rel in INSTRUCTION_CANDIDATE_PATHS {
        let full = repo_root.join(rel);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let content = read_bounded_utf8(&full, MAX_INSTRUCTION_PEEK_BYTES);
        let decapod_managed = content.contains("<!-- decapod-release:")
            || content.contains("<!-- decapod-validator-anchors")
            || content.contains("<!-- decapod-managed:start -->");
        let has_custom_instructions =
            !decapod_managed || content.contains("<!-- decapod-user-authored-start -->");
        found.push(ExistingInstructionFile {
            path: (*rel).to_string(),
            decapod_managed,
            has_custom_instructions,
        });
    }
    found
}

fn read_bounded_utf8(path: &Path, limit: u64) -> String {
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = file.take(limit).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

fn build_instruction_preservation_notice(
    files: &[ExistingInstructionFile],
    decapod_initialized: bool,
) -> String {
    let custom: Vec<&str> = files
        .iter()
        .filter(|f| f.has_custom_instructions)
        .map(|f| f.path.as_str())
        .collect();
    if !custom.is_empty() {
        let joined = custom.join(", ");
        if decapod_initialized {
            format!(
                "Existing instruction file(s) with custom content detected ({joined}). Preserve existing project instructions and authority while resuming work."
            )
        } else {
            format!(
                "Existing custom repository instruction file(s) detected ({joined}). Preserve existing project instructions and authority: read them before bootstrapping, retain project-specific rules in .decapod/OVERRIDE.md (or preserved user-authored sections), and remove any temporary .bak files created by init after blending."
            )
        }
    } else if !files.is_empty() {
        let joined = files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Existing Decapod-managed instruction file(s) detected ({joined}). Preserve existing project instructions and authority."
        )
    } else {
        "No existing repository agent instruction files detected at repository root. Standard non-interactive local initialization may create entrypoints while preserving existing repository authority.".to_string()
    }
}

fn build_resume_steps(guide: &ProductFieldGuideRef) -> Vec<OnboardingStep> {
    vec![
        OnboardingStep {
            order: 1,
            action: "ingest_agent_docs".to_string(),
            command: "decapod docs ingest".to_string(),
            argv: vec![
                "decapod".to_string(),
                "docs".to_string(),
                "ingest".to_string(),
            ],
            purpose: "Ingest embedded agent API orientation and command contracts without reinitializing the repository.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 2,
            action: "read_product_field_guide".to_string(),
            command: guide.command.clone(),
            argv: guide.argv.clone(),
            purpose: "Read the factual embedded product field guide (distinct from the Governance Constitution).".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 3,
            action: "acquire_session".to_string(),
            command: "decapod session acquire".to_string(),
            argv: vec![
                "decapod".to_string(),
                "session".to_string(),
                "acquire".to_string(),
            ],
            purpose: "Acquire a local or configured session credential for governed operations.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 4,
            action: "agent_init".to_string(),
            command: "decapod rpc --op agent.init".to_string(),
            argv: vec![
                "decapod".to_string(),
                "rpc".to_string(),
                "--op".to_string(),
                "agent.init".to_string(),
            ],
            purpose: "Resume repository context, active backend, and governance orientation.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 5,
            action: "workspace_status".to_string(),
            command: "decapod workspace status".to_string(),
            argv: vec![
                "decapod".to_string(),
                "workspace".to_string(),
                "status".to_string(),
            ],
            purpose: "Inspect protected-branch and isolated worktree readiness before claiming a task.".to_string(),
            mutates_repo: false,
        },
    ]
}

fn build_bootstrap_steps(guide: &ProductFieldGuideRef) -> Vec<OnboardingStep> {
    vec![
        OnboardingStep {
            order: 1,
            action: "read_product_field_guide".to_string(),
            command: guide.command.clone(),
            argv: guide.argv.clone(),
            purpose: "Read the factual embedded product field guide (distinct from the Governance Constitution) before bootstrapping.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 2,
            action: "preview_local_init".to_string(),
            command: "decapod init with --dry-run --backend state".to_string(),
            argv: vec![
                "decapod".to_string(),
                "init".to_string(),
                "with".to_string(),
                "--dry-run".to_string(),
                "--backend".to_string(),
                "state".to_string(),
            ],
            purpose: "Preview non-interactive free offline Git-native state initialization changes without modifying repository files.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 3,
            action: "bootstrap_local_repo".to_string(),
            command: "decapod init with --backend state".to_string(),
            argv: vec![
                "decapod".to_string(),
                "init".to_string(),
                "with".to_string(),
                "--backend".to_string(),
                "state".to_string(),
            ],
            purpose: "Initialize Decapod non-interactively in free offline Git-native state mode (<repo>.decapod sidecar, zero local decapod.db) while backing up any existing custom instruction files (*.bak) so their project rules can be blended into .decapod/OVERRIDE.md.".to_string(),
            mutates_repo: true,
        },
        OnboardingStep {
            order: 4,
            action: "ingest_agent_docs".to_string(),
            command: "decapod docs ingest".to_string(),
            argv: vec![
                "decapod".to_string(),
                "docs".to_string(),
                "ingest".to_string(),
            ],
            purpose: "Ingest embedded agent contracts after repository initialization.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 5,
            action: "acquire_session".to_string(),
            command: "decapod session acquire".to_string(),
            argv: vec![
                "decapod".to_string(),
                "session".to_string(),
                "acquire".to_string(),
            ],
            purpose: "Acquire a local agent session token.".to_string(),
            mutates_repo: false,
        },
        OnboardingStep {
            order: 6,
            action: "agent_init".to_string(),
            command: "decapod rpc --op agent.init".to_string(),
            argv: vec![
                "decapod".to_string(),
                "rpc".to_string(),
                "--op".to_string(),
                "agent.init".to_string(),
            ],
            purpose: "Verify initialized governance state and orientation context.".to_string(),
            mutates_repo: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn git_init(dir: &Path) {
        let out = Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(dir)
            .output()
            .expect("git init");
        assert!(out.status.success());
    }

    #[test]
    fn clean_uninitialized_git_repo_reports_bootstrap_without_mutations() {
        let tmp = TempDir::new().unwrap();
        git_init(tmp.path());

        let report = inspect_onboarding(tmp.path()).expect("inspect onboarding");
        assert_eq!(report.schema_version, ONBOARDING_SCHEMA_VERSION);
        assert_eq!(report.operation_class, "analyze_read_only");
        assert!(report.read_only);
        assert_eq!(report.mutations_performed, 0);
        assert_eq!(report.network_probes_performed, 0);
        assert!(report.in_git_repo);
        assert!(report.git_root.is_some());
        assert_eq!(report.state, OnboardingState::UninitializedBootstrap);
        assert!(!report.decapod_initialized);
        assert!(!report.should_reinitialize);
        assert_eq!(report.active_backend, None);
        assert_eq!(report.default_backend, "state");
        assert!(report.local_offline_usable);
        assert!(report.existing_instruction_files.is_empty());
        assert!(!report.preserve_existing_instructions);
        assert_eq!(
            report.product_field_guide.doc_id,
            PRODUCT_FIELD_GUIDE_DOC_ID
        );
        assert!(report.product_field_guide.distinct_from_constitution);
        assert!(
            report
                .next_steps
                .iter()
                .any(|s| s.command == "decapod init with --backend state")
        );
        assert!(
            !tmp.path().join(".decapod").exists(),
            "inspect_onboarding must never create .decapod/"
        );
    }

    #[test]
    fn initialized_governed_repo_reports_resume_and_forbids_reinit() {
        let tmp = TempDir::new().unwrap();
        git_init(tmp.path());
        fs::create_dir_all(tmp.path().join(".decapod")).unwrap();
        fs::write(
            tmp.path().join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n[repo]\nbackend = \"darkmatter\"\nproduct_name = \"demo\"\n",
        )
        .unwrap();

        let report = inspect_onboarding(tmp.path()).expect("inspect onboarding");
        assert_eq!(report.state, OnboardingState::InitializedResume);
        assert!(report.decapod_initialized);
        assert!(!report.should_reinitialize);
        assert_eq!(report.active_backend.as_deref(), Some("darkmatter"));
        assert!(
            report
                .next_steps
                .iter()
                .all(|s| !s.command.contains("decapod init")),
            "initialized_resume must never instruct re-running decapod init"
        );
        assert!(
            report
                .next_steps
                .iter()
                .any(|s| s.command == "decapod rpc --op agent.init")
        );
    }

    #[test]
    fn custom_instruction_files_are_flagged_for_preservation() {
        let tmp = TempDir::new().unwrap();
        git_init(tmp.path());
        fs::write(
            tmp.path().join("AGENTS.md"),
            "# Custom Repo Rules\nAlways run pytest.\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("CLAUDE.md"),
            "# Claude Repo Guidance\nKeep migrations additive.\n",
        )
        .unwrap();

        let report = inspect_onboarding(tmp.path()).expect("inspect onboarding");
        assert_eq!(report.state, OnboardingState::UninitializedBootstrap);
        assert!(report.preserve_existing_instructions);
        assert_eq!(report.existing_instruction_files.len(), 2);
        assert!(
            report
                .existing_instruction_files
                .iter()
                .all(|f| !f.decapod_managed && f.has_custom_instructions)
        );
        assert!(report.instruction_preservation_notice.contains("AGENTS.md"));
        assert!(report.instruction_preservation_notice.contains("CLAUDE.md"));
        assert!(
            report
                .instruction_preservation_notice
                .contains("Preserve existing project instructions and authority")
        );
    }
}
