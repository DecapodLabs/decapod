use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use crate::core::capabilities::reconcile_capability_overlays;
use crate::core::error;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const LOCAL_PROJECT_SPECS_DIR: &str = ".decapod/managed/specs";
pub const LOCAL_PROJECT_SPECS_README: &str = ".decapod/managed/specs/README.md";
pub const LOCAL_PROJECT_SPECS_INTENT: &str = ".decapod/managed/specs/INTENT.md";
pub const LOCAL_PROJECT_SPECS_ARCHITECTURE: &str = ".decapod/managed/specs/ARCHITECTURE.md";
pub const LOCAL_PROJECT_SPECS_INTERFACES: &str = ".decapod/managed/specs/INTERFACES.md";
pub const LOCAL_PROJECT_SPECS_VALIDATION: &str = ".decapod/managed/specs/VALIDATION.md";
pub const LOCAL_PROJECT_SPECS_SEMANTICS: &str = ".decapod/managed/specs/SEMANTICS.md";
pub const LOCAL_PROJECT_SPECS_OPERATIONS: &str = ".decapod/managed/specs/OPERATIONS.md";
pub const LOCAL_PROJECT_SPECS_SECURITY: &str = ".decapod/managed/specs/SECURITY.md";
pub const LOCAL_PROJECT_SPECS_MANIFEST: &str = ".decapod/managed/.manifest.json";
pub const LEGACY_PROJECT_SPECS_MANIFEST: &str = ".decapod/managed/specs/.manifest.json";
pub const LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA: &str = "1.1.0";
pub const CAPABILITY_DEFINITION_VERSION: &str = "1.0.0";

#[derive(Clone, Copy, Debug)]
pub struct LocalProjectSpec {
    pub path: &'static str,
    pub role: &'static str,
    pub constitution_ref: &'static str,
}

pub const LOCAL_PROJECT_SPECS: &[LocalProjectSpec] = &[
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_README,
        role: "specs_index",
        constitution_ref: "interfaces/PROJECT_SPECS#Canonical Local Project Specs Set",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_INTENT,
        role: "intent_purpose",
        constitution_ref: "specs/INTENT",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_ARCHITECTURE,
        role: "implementation_architecture",
        constitution_ref: "interfaces/ARCHITECTURE_FOUNDATIONS",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_INTERFACES,
        role: "service_contracts",
        constitution_ref: "interfaces/CONTROL_PLANE",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_VALIDATION,
        role: "proof_and_gate_plan",
        constitution_ref: "interfaces/TESTING",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_SEMANTICS,
        role: "state_machines_and_invariants",
        constitution_ref: "interfaces/PROJECT_SPECS",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_OPERATIONS,
        role: "operational_readiness",
        constitution_ref: "interfaces/PROJECT_SPECS",
    },
    LocalProjectSpec {
        path: LOCAL_PROJECT_SPECS_SECURITY,
        role: "security_posture",
        constitution_ref: "interfaces/PROJECT_SPECS",
    },
];

#[derive(Debug, Clone, Default)]
pub struct LocalProjectSpecsContext {
    pub intent: Option<String>,
    pub architecture: Option<String>,
    pub interfaces: Option<String>,
    pub validation: Option<String>,
    pub semantics: Option<String>,
    pub operations: Option<String>,
    pub security: Option<String>,
    pub canonical_paths: Vec<String>,
    pub constitution_refs: Vec<String>,
    pub update_guidance: String,
}

fn read_if_exists(project_root: &Path, rel_path: &str) -> Option<String> {
    let path = project_root.join(rel_path);
    if !path.exists() {
        return None;
    }
    fs::read_to_string(path).ok()
}

pub fn first_markdown_content_line(markdown: &str) -> Option<String> {
    let mut in_fence = false;
    for line in markdown.lines() {
        let mut trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence
            || trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('<')
            || trimmed.starts_with("![")
            || trimmed.starts_with('|')
            || trimmed == "---"
        {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ") {
            trimmed = rest.trim();
        } else if let Some(rest) = trimmed.strip_prefix("* ") {
            trimmed = rest.trim();
        }
        if trimmed.is_empty() || trimmed.starts_with("[ ]") || trimmed.starts_with("[x]") {
            continue;
        }
        return Some(trimmed.to_string());
    }
    None
}

/// The specs describe the configured repository, while the current task only
/// selects the changed part of that description. Keep this guidance shared by
/// scaffold generation and context.resolve so both entry points teach the same
/// authoring boundary. It is guidance, not a semantic correctness verdict.
pub const PROJECT_SPEC_AUTHORING_GUIDANCE: &str = "Describe the configured project from purpose to architecture to implementation depth. Start with the whole product: its users, problem, outcomes, and boundaries; then explain the system and its components, interfaces, state, operations, security, and proof. Ground factual prose in the repository's config, README/product documentation, source paths and symbols, contracts, and tests. Distinguish implemented behavior, intended behavior, assumptions, and unresolved gaps. A narrow task changes the relevant part of this whole-project account; it must not replace project-wide identity with the latest task, release workflow, or tooling. Record task-specific scope and evidence in the current change's governance record. Templates and declared capabilities are authoring/proof obligations, not evidence that a runtime guarantee exists. Preserve authored prose during generated refreshes. If configured metadata and explicit project-level sections are absent, leave project identity unknown and ask for or author grounded context rather than promoting an arbitrary legacy/task line.";

/// Prefer an explicitly named project-level section over a leading task update.
/// Ignore generated projections and fenced examples when locating headings.
fn project_section_summary(markdown: &str, headings: &[&str]) -> Option<String> {
    let authored = strip_auto_generated_spec_blocks(markdown);
    for wanted in headings {
        let mut in_fence = false;
        let mut active = false;
        let mut section = String::new();
        for line in authored.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
            } else if !in_fence && trimmed.starts_with('#') {
                if active {
                    if let Some(summary) = first_markdown_content_line(&section) {
                        return Some(summary);
                    }
                    section.clear();
                }
                let title = trimmed.trim_start_matches('#');
                let depth = trimmed.len() - title.len();
                active = depth <= 2 && title.trim().eq_ignore_ascii_case(wanted);
                continue;
            }
            if active {
                section.push_str(line);
                section.push('\n');
            }
        }
        if active && let Some(summary) = first_markdown_content_line(&section) {
            return Some(summary);
        }
    }
    // Do not promote arbitrary legacy prose or a task update to project identity.
    // Documents without a named project section remain intact and readable, but
    // need authoritative configuration or an authored project-level section.
    None
}

pub fn project_purpose_summary(markdown: &str) -> Option<String> {
    project_section_summary(
        markdown,
        &[
            "Project Purpose",
            "Product Purpose",
            "Product Outcome",
            "What This Project Is",
            "Product Overview",
            "Introduction",
            "Purpose",
            "Overview",
        ],
    )
}

/// Strip common inline Markdown formatting (`**bold**`, `__bold__`, `` `code` ``,
/// `[label](url)`, `*italic*`) so inferred README summaries stay clean plain text.
pub fn strip_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;
    while i < len {
        // Inline link `[label](url)` -> `label`
        if chars[i] == '['
            && let Some(close_bracket) = (i + 1..len).find(|&j| chars[j] == ']')
            && close_bracket + 1 < len
            && chars[close_bracket + 1] == '('
            && let Some(close_paren) = (close_bracket + 2..len).find(|&j| chars[j] == ')')
        {
            let label: String = chars[i + 1..close_bracket].iter().collect();
            out.push_str(&strip_inline_markdown(&label));
            i = close_paren + 1;
            continue;
        }
        // Double emphasis markers `**` or `__`
        if i + 1 < len
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_'))
        {
            i += 2;
            continue;
        }
        // Inline code backticks `` ` ``
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        // Single `*italic*` when flanking non-whitespace
        if chars[i] == '*' {
            let prev_space = i == 0 || chars[i - 1].is_whitespace();
            let next_space = i + 1 >= len || chars[i + 1].is_whitespace();
            if !(prev_space && next_space) {
                i += 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A README may introduce the product directly beneath its title. Preserve
/// that established input without searching arbitrary task/changelog sections.
pub fn readme_project_summary(markdown: &str) -> Option<String> {
    if let Some(summary) = project_purpose_summary(markdown) {
        let cleaned = strip_inline_markdown(&summary);
        return (!cleaned.is_empty()).then_some(cleaned);
    }
    let mut introduction = String::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence && trimmed.starts_with("##") {
            break;
        }
        introduction.push_str(line);
        introduction.push('\n');
    }
    first_markdown_content_line(&introduction)
        .map(|s| strip_inline_markdown(&s))
        .filter(|s| !s.is_empty())
}

pub fn project_architecture_summary(markdown: &str) -> Option<String> {
    project_section_summary(
        markdown,
        &[
            "Architecture Overview",
            "Direction",
            "Architecture Direction",
            "Integrated Surface",
            "System Overview",
            "What This Project Is",
        ],
    )
}

pub fn local_project_specs_context(project_root: &Path) -> LocalProjectSpecsContext {
    let mut ctx = LocalProjectSpecsContext::default();
    for spec in LOCAL_PROJECT_SPECS {
        ctx.canonical_paths.push(spec.path.to_string());
        ctx.constitution_refs
            .push(spec.constitution_ref.to_string());
    }
    ctx.constitution_refs.sort();
    ctx.constitution_refs.dedup();

    // Match init's authority ordering: configured project identity wins over
    // inferred snippets. Failure to read it does not authorize task-line inference.
    let configured = crate::cli::DecapodProjectConfig::load(project_root).ok();
    ctx.intent = configured
        .as_ref()
        .and_then(|config| config.repo.product_summary.clone())
        .filter(|summary| !summary.trim().is_empty())
        .or_else(|| {
            read_if_exists(project_root, LOCAL_PROJECT_SPECS_INTENT)
                .and_then(|s| project_purpose_summary(&s))
        });
    ctx.architecture = configured
        .as_ref()
        .and_then(|config| config.repo.architecture_direction.clone())
        .filter(|summary| !summary.trim().is_empty())
        .or_else(|| {
            read_if_exists(project_root, LOCAL_PROJECT_SPECS_ARCHITECTURE)
                .and_then(|s| project_architecture_summary(&s))
        });
    ctx.interfaces = read_if_exists(project_root, LOCAL_PROJECT_SPECS_INTERFACES).and_then(|s| {
        project_section_summary(
            &s,
            &[
                "Interface Overview",
                "Contract Overview",
                "Contract Principles",
                "Inbound Contracts",
            ],
        )
    });
    ctx.validation = read_if_exists(project_root, LOCAL_PROJECT_SPECS_VALIDATION).and_then(|s| {
        project_section_summary(
            &s,
            &[
                "Validation Overview",
                "Validation Philosophy",
                "Validation Strategy",
                "Proof Surfaces",
                "Validation Harness",
            ],
        )
    });
    ctx.semantics = read_if_exists(project_root, LOCAL_PROJECT_SPECS_SEMANTICS).and_then(|s| {
        project_section_summary(&s, &["Semantics Overview", "State Machines", "Invariants"])
    });
    ctx.operations = read_if_exists(project_root, LOCAL_PROJECT_SPECS_OPERATIONS).and_then(|s| {
        project_section_summary(
            &s,
            &[
                "Operations Overview",
                "Deployment Model",
                "Operational Readiness Checklist",
            ],
        )
    });
    ctx.security = read_if_exists(project_root, LOCAL_PROJECT_SPECS_SECURITY).and_then(|s| {
        project_section_summary(
            &s,
            &[
                "Security Overview",
                "Threat Model",
                "Security Posture",
                "Authentication",
            ],
        )
    });
    ctx.update_guidance = PROJECT_SPEC_AUTHORING_GUIDANCE.to_string();
    ctx
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSpecManifestEntry {
    pub path: String,
    pub template_hash: String,
    pub content_hash: String,
    #[serde(default)]
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSpecsManifest {
    pub schema_version: String,
    pub template_version: String,
    pub generated_at: String,
    pub repo_signal_fingerprint: String,
    /// Optional for manifests written before capability provenance was added.
    /// Refresh upgrades legacy manifests to the current schema deterministically.
    #[serde(default)]
    pub declared_capabilities: Vec<String>,
    #[serde(default)]
    pub capability_definition_version: String,
    /// Hash of the normalized `.decapod/config.toml` and override inputs.
    #[serde(default)]
    pub config_input_hash: String,
    /// Hash of the ordered living-spec inputs, excluding this manifest.
    #[serde(default)]
    pub spec_input_hash: String,
    /// Release identity of the Decapod binary that produced the projections.
    #[serde(default)]
    pub decapod_release: String,
    /// Generated agent entrypoints attested using the same template/content
    /// hash shape as the living spec files above.
    #[serde(default)]
    pub entrypoints: Vec<ProjectSpecManifestEntry>,
    pub files: Vec<ProjectSpecManifestEntry>,
    /// Optional non-secret cryptographic assurance signing key identity (omitted in local/state mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assurance_key_id: Option<String>,
    /// Optional active key epoch for cryptographic admission receipts (omitted in local/state mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assurance_key_epoch: Option<u64>,
    /// Optional SHA-256 fingerprint of the active assurance public key (omitted in local/state mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assurance_public_key_fingerprint: Option<String>,
}

pub fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub fn config_input_hash(project_root: &Path) -> Result<String, error::DecapodError> {
    if !project_root.join(".decapod/config.toml").exists() {
        return Ok(String::new());
    }
    // Hash the declared TOML document rather than a runtime config struct.
    // Deserialization can fill defaults from environment or platform-specific
    // runtime state. Hashing the source text also avoids parser/serializer
    // differences between evaluators, while newline normalization keeps a
    // checkout with different line-ending settings equivalent (#1296).
    let config_content = fs::read_to_string(project_root.join(".decapod/config.toml"))
        .map_err(error::DecapodError::IoError)?;
    toml::from_str::<toml::Value>(&config_content).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to parse config.toml: {e}"))
    })?;
    let override_content =
        fs::read_to_string(project_root.join(".decapod/OVERRIDE.md")).unwrap_or_default();
    let mut input = normalize_text_for_hash(&config_content);
    input.push_str("\n-- OVERRIDE.md --\n");
    input.push_str(&normalize_text_for_hash(&override_content));
    Ok(hash_text(&input))
}

fn normalize_text_for_hash(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn spec_input_hash(project_root: &Path) -> Result<String, error::DecapodError> {
    let mut hasher = Sha256::new();
    for spec in LOCAL_PROJECT_SPECS {
        let path = project_root.join(spec.path);
        if !path.exists() {
            hasher.update(spec.path.as_bytes());
            hasher.update(b"\0absent\n");
            continue;
        }
        let body = fs::read_to_string(path).map_err(error::DecapodError::IoError)?;
        let normalized = normalize_text_for_hash(&body);
        hasher.update(spec.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(hash_text(&normalized).as_bytes());
        hasher.update(b"\n");
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Shared publication surface classification. Root-level and assets source
/// files are implementation too; directory-only heuristics miss Go main.go or
/// build tools, while governance receipts and authored docs remain excluded.
pub(crate) fn is_implementation_path(path: &str) -> bool {
    [
        "src/",
        "app/",
        "api/",
        "backend/",
        "frontend/",
        "web/",
        "services/",
        "infra/",
        "deploy/",
        "k8s/",
        ".github/workflows/",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
        || matches!(
            Path::new(path).extension().and_then(|ext| ext.to_str()),
            Some(
                "rs" | "go"
                    | "py"
                    | "js"
                    | "jsx"
                    | "ts"
                    | "tsx"
                    | "java"
                    | "kt"
                    | "rb"
                    | "php"
                    | "c"
                    | "h"
                    | "cpp"
                    | "hpp"
                    | "cs"
                    | "swift"
                    | "sql"
            )
        )
}

fn repo_signal_requires_content_hash(rel_path: &str) -> bool {
    is_implementation_path(rel_path)
        || rel_path == "AGENTS.md"
        || rel_path == "CLAUDE.md"
        || rel_path == "CODEX.md"
        || rel_path == "GEMINI.md"
        || rel_path == "Cargo.toml"
        || rel_path == "Cargo.lock"
        || rel_path == "package.json"
        || rel_path == "package-lock.json"
        || rel_path == "pyproject.toml"
        || rel_path == "requirements.txt"
        || rel_path == "go.mod"
        || rel_path == "go.sum"
        || rel_path == "Dockerfile"
        || rel_path == "docker-compose.yml"
        || rel_path == "docker-compose.yaml"
        || rel_path == "compose.yml"
        || rel_path == "compose.yaml"
        || rel_path == "README.md"
        || rel_path == "Makefile"
        || rel_path.starts_with("infra/")
        || rel_path.starts_with("deploy/")
        || rel_path.starts_with("k8s/")
        || rel_path.starts_with("src/")
        || rel_path.starts_with("app/")
        || rel_path.starts_with("api/")
        || rel_path.starts_with("backend/")
        || rel_path.starts_with("frontend/")
        || rel_path.starts_with("web/")
        || rel_path.starts_with("services/")
        || rel_path.starts_with("tests/")
        || rel_path.starts_with(".github/workflows/")
        || rel_path.ends_with(".sql")
}

fn significant_repo_path(rel_str: &str, file_name: &str) -> bool {
    let top_level_signal = matches!(
        file_name,
        "Cargo.toml"
            | "Cargo.lock"
            | "package.json"
            | "package-lock.json"
            | "pyproject.toml"
            | "requirements.txt"
            | "go.mod"
            | "go.sum"
            | "Dockerfile"
            | "docker-compose.yml"
            | "docker-compose.yaml"
            | "compose.yml"
            | "compose.yaml"
            | "README.md"
            | "Makefile"
    );
    let path_signal = rel_str.starts_with(".github/workflows/")
        || rel_str.starts_with("src/")
        || rel_str.starts_with("app/")
        || rel_str.starts_with("api/")
        || rel_str.starts_with("backend/")
        || rel_str.starts_with("frontend/")
        || rel_str.starts_with("web/")
        || rel_str.starts_with("services/")
        || rel_str.starts_with("infra/")
        || rel_str.starts_with("deploy/")
        || rel_str.starts_with("k8s/")
        || rel_str.ends_with(".sql");
    top_level_signal || path_signal || is_implementation_path(rel_str)
}

fn path_has_excluded_component(posix_rel: &str) -> bool {
    if posix_rel == ".git" {
        return true;
    }
    let mut parts = posix_rel.split('/').peekable();
    while let Some(component) = parts.next() {
        // Only directory components (not a regular leaf file named e.g. `src/target`)
        // are excluded, matching `repo_signal_fingerprint_with_io`.
        if parts.peek().is_some()
            && matches!(
                component,
                ".git" | ".decapod" | "target" | "node_modules" | ".venv"
            )
        {
            return true;
        }
    }
    false
}

fn posix_relative_path(relative: &Path) -> String {
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Enumerate significant repository paths directly from the Git index when
/// `project_root` is a Git repository root (normal clone or linked worktree).
/// This eliminates OS, filesystem, worktree `.git`-file, untracked-file,
/// `.gitignore`d build-output, and path-separator variance (#2598).
///
/// Returns `None` when `project_root` is not a Git checkout root or has an
/// empty index (e.g. a freshly initialized test fixture before `git add`),
/// allowing callers to fall back to the deterministic filesystem walk.
fn git_tracked_significant_paths(project_root: &Path) -> Option<Vec<PathBuf>> {
    if !project_root.join(".git").exists() {
        return None;
    }
    let toplevel = std::process::Command::new("git")
        .current_dir(project_root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !toplevel.status.success() {
        return None;
    }
    let toplevel_str = String::from_utf8(toplevel.stdout).ok()?;
    let toplevel_path = PathBuf::from(toplevel_str.trim());
    let canonical_root = project_root.canonicalize().ok()?;
    let canonical_top = toplevel_path.canonicalize().ok()?;
    if canonical_root != canonical_top {
        return None;
    }

    let output = std::process::Command::new("git")
        .current_dir(project_root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let records: Vec<&[u8]> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .collect();
    if records.is_empty() {
        return None;
    }
    let mut significant = BTreeMap::new();
    for record in records {
        let Ok(raw_rel) = std::str::from_utf8(record) else {
            continue;
        };
        let posix_rel = raw_rel.replace('\\', "/");
        if posix_rel.is_empty() || path_has_excluded_component(&posix_rel) {
            continue;
        }
        let full_path = project_root.join(&posix_rel);
        if !full_path.is_file() {
            continue;
        }
        let file_name = posix_rel.rsplit('/').next().unwrap_or(posix_rel.as_str());
        if significant_repo_path(&posix_rel, file_name) {
            significant.insert(posix_rel, full_path);
        }
    }
    Some(significant.into_values().collect())
}

fn collect_significant_repo_paths_fs(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<(), error::DecapodError> {
    if !dir.is_dir() {
        return Ok(());
    }
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if matches!(
        name,
        ".git" | ".decapod" | "target" | "node_modules" | ".venv"
    ) {
        return Ok(());
    }

    for entry in fs::read_dir(dir).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if entry.file_name().to_str() == Some(".git") {
            continue;
        }
        if path.is_dir() {
            collect_significant_repo_paths_fs(root, &path, out)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let rel = match path.strip_prefix(root) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let posix_rel = posix_relative_path(rel);
        let file_name = posix_rel.rsplit('/').next().unwrap_or(posix_rel.as_str());
        if significant_repo_path(&posix_rel, file_name) {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_significant_repo_paths(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<(), error::DecapodError> {
    if root == dir
        && let Some(tracked) = git_tracked_significant_paths(root)
    {
        out.extend(tracked);
        return Ok(());
    }
    collect_significant_repo_paths_fs(root, dir, out)
}

pub fn repo_signal_fingerprint(project_root: &Path) -> Result<String, error::DecapodError> {
    let mut files = Vec::new();
    collect_significant_repo_paths(project_root, project_root, &mut files)?;
    hash_repo_signal(project_root, files, &mut |path| Ok(fs::read(path)?))
}

fn hash_repo_signal(
    project_root: &Path,
    files: Vec<PathBuf>,
    read: &mut dyn FnMut(&Path) -> Result<Vec<u8>, error::DecapodError>,
) -> Result<String, error::DecapodError> {
    let mut files = files
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(project_root).ok()?;
            let stable_path = posix_relative_path(relative);
            Some((stable_path, path))
        })
        .collect::<Vec<_>>();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hasher = Sha256::new();
    for (rel, path) in files {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        if repo_signal_requires_content_hash(&rel) {
            let content = read(&path)?;
            let normalized = normalize_text_for_hash(&String::from_utf8_lossy(&content));
            let content_hash = hash_text(&normalized);
            hasher.update(content_hash.as_bytes());
        } else {
            hasher.update(b"path-only");
        }
        hasher.update(b"\n");
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Normalized directory metadata; enumeration remains owned by the input reader.
pub(crate) struct RepoSignalEntry {
    pub name: std::ffi::OsString,
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
}

pub(crate) type RepoSignalEntries = Box<dyn Iterator<Item = std::io::Result<RepoSignalEntry>>>;

/// I/O owner for bounded epoch capture. The fingerprint algorithm and material
/// selection stay here; callers only supply bounded reads and cancellation.
pub(crate) trait RepoSignalIo {
    fn checkpoint(&mut self) -> Result<(), error::DecapodError>;
    fn read(&mut self, path: &Path) -> Result<Vec<u8>, error::DecapodError>;
    fn directory(
        &mut self,
        path: &Path,
    ) -> Result<(fs::File, RepoSignalEntries), error::DecapodError>;
    fn regular_file(&mut self, path: &Path) -> Result<bool, error::DecapodError>;
}

pub(crate) fn repo_signal_fingerprint_with_io(
    root: &Path,
    io: &mut dyn RepoSignalIo,
) -> Result<String, error::DecapodError> {
    fn walk(
        root: &Path,
        dir: &Path,
        files: &mut Vec<PathBuf>,
        io: &mut dyn RepoSignalIo,
        depth: usize,
        entries: &mut usize,
    ) -> Result<(), error::DecapodError> {
        io.checkpoint()?;
        if depth > 64 {
            return Err(error::DecapodError::ValidationError(
                "EPOCH_INPUT_LIMIT: repository scan depth exceeded".into(),
            ));
        }
        let (_directory_owner, entries_iter) = io.directory(dir)?;
        for entry in entries_iter {
            io.checkpoint()?;
            *entries += 1;
            if *entries > 100000 {
                return Err(error::DecapodError::ValidationError(
                    "EPOCH_INPUT_LIMIT: repository scan entry limit exceeded".into(),
                ));
            }
            let entry = entry?;
            let name = entry.name;
            let path = dir.join(&name);
            // Preserve the existing generated/runtime exclusions without
            // traversing large ignored build outputs merely to reject them.
            if (entry.is_dir || entry.is_symlink)
                && matches!(
                    name.to_str(),
                    Some(".git" | ".decapod" | "target" | "node_modules" | ".venv")
                )
            {
                continue;
            }
            if (entry.is_symlink && !io.regular_file(&path)?)
                || (!entry.is_symlink && !entry.is_dir && !entry.is_file)
            {
                return Err(error::DecapodError::ValidationError("EPOCH_INPUT_UNSUPPORTED: source scan requires regular files and non-symlink directories".into()));
            }
            if entry.is_dir {
                walk(root, &path, files, io, depth + 1, entries)?;
                continue;
            }
            let relative = path.strip_prefix(root).map_err(|_| {
                error::DecapodError::ValidationError(
                    "EPOCH_INPUT_UNSUPPORTED: path escaped repository".into(),
                )
            })?;
            let _ = relative.to_str().ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "EPOCH_INPUT_UNSUPPORTED: non-UTF-8 source path".into(),
                )
            })?;
            let posix_rel = posix_relative_path(relative);
            if significant_repo_path(&posix_rel, name.to_str().unwrap_or_default()) {
                files.push(path);
            }
        }
        Ok(())
    }
    if let Some(tracked) = git_tracked_significant_paths(root) {
        for path in &tracked {
            io.checkpoint()?;
            if !io.regular_file(path)? {
                return Err(error::DecapodError::ValidationError(
                    "EPOCH_INPUT_UNSUPPORTED: source scan requires regular files and non-symlink directories".into(),
                ));
            }
        }
        return hash_repo_signal(root, tracked, &mut |path| io.read(path));
    }
    let mut files = Vec::new();
    walk(root, root, &mut files, io, 0, &mut 0)?;
    hash_repo_signal(root, files, &mut |path| io.read(path))
}

/// Resolve the specs manifest path, preferring the canonical `.decapod/managed/.manifest.json`
/// location (#1079) with backward-compatible read fallback to `.decapod/managed/specs/.manifest.json`.
pub fn resolve_specs_manifest_path(project_root: &Path) -> Option<PathBuf> {
    let canonical = project_root.join(LOCAL_PROJECT_SPECS_MANIFEST);
    if canonical.is_file() {
        return Some(canonical);
    }
    let legacy = project_root.join(LEGACY_PROJECT_SPECS_MANIFEST);
    if legacy.is_file() {
        return Some(legacy);
    }
    None
}

pub fn read_specs_manifest(
    project_root: &Path,
) -> Result<Option<ProjectSpecsManifest>, error::DecapodError> {
    let Some(path) = resolve_specs_manifest_path(project_root) else {
        return Ok(None);
    };
    let raw = fs::read_to_string(path).map_err(error::DecapodError::IoError)?;
    let manifest: ProjectSpecsManifest = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!("Invalid project specs manifest: {e}"))
    })?;
    Ok(Some(manifest))
}

pub fn entrypoint_manifest_entries(
    project_root: &Path,
) -> Result<Vec<ProjectSpecManifestEntry>, error::DecapodError> {
    let mut entries = Vec::new();
    for surface in crate::core::entrypoint_integrity::ENTRYPOINT_FILES {
        let Some(rendered) = crate::core::entrypoint_integrity::render_entrypoint(surface) else {
            continue;
        };
        let path = project_root.join(surface);
        let content_hash = if path.is_file() {
            hash_text(&fs::read_to_string(&path).map_err(error::DecapodError::IoError)?)
        } else {
            String::new()
        };
        entries.push(ProjectSpecManifestEntry {
            path: surface.to_string(),
            template_hash: hash_text(&rendered),
            content_hash,
            fingerprint: crate::core::entrypoint_integrity::expected_fingerprint(surface)
                .unwrap_or_default()
                .to_string(),
        });
    }
    Ok(entries)
}

pub fn refresh_specs_manifest(
    project_root: &Path,
    declared_capabilities: &[String],
) -> Result<ProjectSpecsManifest, error::DecapodError> {
    let existing = read_specs_manifest(project_root)?;

    let mut manifest_entries = Vec::new();
    for spec in LOCAL_PROJECT_SPECS {
        let path = project_root.join(spec.path);
        if !path.exists() {
            continue;
        }
        let body = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let content_hash = hash_text(&body);

        let template_hash = existing
            .as_ref()
            .and_then(|manifest| {
                manifest
                    .files
                    .iter()
                    .find(|f| f.path == spec.path)
                    .map(|f| f.template_hash.clone())
            })
            .unwrap_or_else(|| content_hash.clone());

        manifest_entries.push(ProjectSpecManifestEntry {
            path: spec.path.to_string(),
            template_hash,
            content_hash,
            fingerprint: String::new(),
        });
    }

    let template_version = existing
        .as_ref()
        .map(|manifest| manifest.template_version.clone())
        .unwrap_or_else(|| crate::core::scaffold::PROJECT_SPEC_TEMPLATE_VERSION.to_string());
    let canonical_capabilities =
        crate::core::capabilities::CapabilityRegistry::canonicalize_capabilities(
            declared_capabilities,
        );
    let repo_signal_fingerprint = repo_signal_fingerprint(project_root)?;
    let config_input_hash = config_input_hash(project_root)?;
    let spec_input_hash = spec_input_hash(project_root)?;
    let entrypoints = entrypoint_manifest_entries(project_root)?;
    // Preserve 100% offline, unchanged manifests in local/state modes.
    // Only darkmatter repositories carry additive non-secret public assurance key identity.
    let (assurance_key_id, assurance_key_epoch, assurance_public_key_fingerprint) =
        if crate::cli::DecapodProjectConfig::load(project_root)
            .ok()
            .is_some_and(|cfg| cfg.repo.effective_backend().is_cloud())
        {
            let runtime_assurance = crate::core::enterprise_auth::resolve_effective_config(
                project_root,
                &crate::core::enterprise_auth::EffectiveConfigQuery::default(),
            )
            .ok()
            .and_then(|eff| eff.assurance)
            .filter(|a| a.protection_state == "protected");
            if let Some(a) = runtime_assurance {
                (
                    Some(a.key_id),
                    Some(a.key_epoch),
                    Some(a.public_key_fingerprint),
                )
            } else {
                (
                    existing.as_ref().and_then(|m| m.assurance_key_id.clone()),
                    existing.as_ref().and_then(|m| m.assurance_key_epoch),
                    existing
                        .as_ref()
                        .and_then(|m| m.assurance_public_key_fingerprint.clone()),
                )
            }
        } else {
            (None, None, None)
        };
    let generated_at = existing
        .as_ref()
        .filter(|manifest| {
            manifest.schema_version == LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA
                && manifest.template_version == template_version
                && manifest.repo_signal_fingerprint == repo_signal_fingerprint
                && manifest.declared_capabilities == canonical_capabilities
                && manifest.capability_definition_version == CAPABILITY_DEFINITION_VERSION
                && manifest.config_input_hash == config_input_hash
                && manifest.spec_input_hash == spec_input_hash
                && manifest.decapod_release == crate::core::entrypoint_integrity::RELEASE_VERSION
                && manifest.entrypoints == entrypoints
                && manifest.files == manifest_entries
                && manifest.assurance_key_id == assurance_key_id
                && manifest.assurance_key_epoch == assurance_key_epoch
                && manifest.assurance_public_key_fingerprint == assurance_public_key_fingerprint
        })
        .map(|manifest| manifest.generated_at.clone())
        .unwrap_or_else(crate::core::time::now_epoch_z);
    let manifest = ProjectSpecsManifest {
        schema_version: LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA.to_string(),
        template_version,
        generated_at,
        repo_signal_fingerprint,
        declared_capabilities: canonical_capabilities,
        capability_definition_version: CAPABILITY_DEFINITION_VERSION.to_string(),
        config_input_hash,
        spec_input_hash,
        decapod_release: crate::core::entrypoint_integrity::RELEASE_VERSION.to_string(),
        entrypoints,
        files: manifest_entries,
        assurance_key_id,
        assurance_key_epoch,
        assurance_public_key_fingerprint,
    };

    let manifest_path = project_root.join(LOCAL_PROJECT_SPECS_MANIFEST);
    if let Some(parent) = manifest_path.parent() {
        crate::core::fs_permissions::ensure_private_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    let manifest_body = serde_json::to_string_pretty(&manifest).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to serialize specs manifest: {e}"))
    })?;
    crate::core::fs_permissions::write_private(&manifest_path, manifest_body)
        .map_err(error::DecapodError::IoError)?;

    // Clean up legacy `.decapod/managed/specs/.manifest.json` after writing the
    // canonical `.decapod/managed/.manifest.json` (#1079).
    let legacy_path = project_root.join(LEGACY_PROJECT_SPECS_MANIFEST);
    if legacy_path.is_file() {
        let _ = fs::remove_file(&legacy_path);
    }

    Ok(manifest)
}

const CODEBASE_ATTESTATION_START: &str = "<!-- decapod:codebase-attestation:start -->";
const CODEBASE_ATTESTATION_END: &str = "<!-- decapod:codebase-attestation:end -->";
const CODEBASE_CONTRACT_START: &str = "<!-- decapod:codebase-contract:start -->";
const CODEBASE_CONTRACT_END: &str = "<!-- decapod:codebase-contract:end -->";
const DECLARED_CAPABILITIES_START: &str = "<!-- decapod:declared-capabilities:start -->";
const DECLARED_CAPABILITIES_END: &str = "<!-- decapod:declared-capabilities:end -->";
const CAPABILITY_OVERLAY_MARKER_PREFIX: &str = "<!-- decapod:capability-overlay:";

/// Auto-generated living-spec blocks that must not count as material prose.
///
/// Fingerprint/attestation refresh, codebase contract summaries (#1122), and
/// capability overlay reconciliation are necessary hygiene, but they are not
/// evidence that agents rewrote project contracts for the change under review
/// (GitHub #1183).
const AUTO_GENERATED_SPEC_BLOCK_MARKERS: &[(&str, &str)] = &[
    (CODEBASE_ATTESTATION_START, CODEBASE_ATTESTATION_END),
    (CODEBASE_CONTRACT_START, CODEBASE_CONTRACT_END),
    (DECLARED_CAPABILITIES_START, DECLARED_CAPABILITIES_END),
];

/// Strip Decapod-owned generated sections from a living spec body.
///
/// Remaining content is the authored contract surface that agents must mutate
/// when intent, architecture, interfaces, or proof obligations change.
pub fn strip_auto_generated_spec_blocks(body: &str) -> String {
    let mut content = body.to_string();
    for (start, end) in AUTO_GENERATED_SPEC_BLOCK_MARKERS {
        content = strip_all_marked_blocks(&content, start, end);
    }
    strip_capability_overlay_blocks(&content)
}

/// Authored living-spec body used for material mutation comparisons.
pub fn material_spec_body(body: &str) -> String {
    strip_auto_generated_spec_blocks(body)
}

/// SHA-256 of the material (non-generated) living-spec body.
pub fn material_spec_body_hash(body: &str) -> String {
    hash_text(&material_spec_body(body))
}

/// True when two living-spec documents differ outside auto-generated blocks.
pub fn material_spec_bodies_differ(base_body: &str, head_body: &str) -> bool {
    material_spec_body(base_body) != material_spec_body(head_body)
}

/// Report describing whether living specs changed materially versus a base ref.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialSpecsChangeReport {
    pub base_ref: String,
    pub has_material_change: bool,
    pub material_changed_paths: Vec<String>,
    pub fingerprint_only_changed_paths: Vec<String>,
    pub unchanged_paths: Vec<String>,
}

/// Compare living specs under `.decapod/managed/specs/*.md` against a git base.
///
/// A change is material when authored prose differs after stripping codebase
/// attestation, declared-capability, and capability-overlay blocks. Manifest
/// hash churn and fingerprint-only attestation edits do not count.
pub fn material_specs_change_vs_base(
    project_root: &Path,
    base_ref: &str,
) -> Result<MaterialSpecsChangeReport, error::DecapodError> {
    material_specs_change(project_root, base_ref, None)
}

/// Compare authored specs in two immutable revisions, not a synthetic merge's
/// working files. The caller must first resolve and validate both revisions.
pub fn material_specs_change_between_refs(
    project_root: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<MaterialSpecsChangeReport, error::DecapodError> {
    material_specs_change(project_root, base_ref, Some(head_ref))
}

fn material_specs_change(
    project_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
) -> Result<MaterialSpecsChangeReport, error::DecapodError> {
    let mut material_changed_paths = Vec::new();
    let mut fingerprint_only_changed_paths = Vec::new();
    let mut unchanged_paths = Vec::new();

    for spec in LOCAL_PROJECT_SPECS {
        let path = project_root.join(spec.path);
        let head_body = if let Some(head_ref) = head_ref {
            immutable_spec_text(project_root, head_ref, spec.path)?
        } else if path.is_file() {
            fs::read_to_string(&path).map_err(error::DecapodError::IoError)?
        } else {
            String::new()
        };
        let base_body = if head_ref.is_some() {
            immutable_spec_text(project_root, base_ref, spec.path)?
        } else {
            git_show_text(project_root, base_ref, spec.path).unwrap_or_default()
        };

        if material_spec_bodies_differ(&base_body, &head_body) {
            material_changed_paths.push(spec.path.to_string());
            continue;
        }

        if base_body == head_body {
            unchanged_paths.push(spec.path.to_string());
            continue;
        }

        // Full bodies differ but material bodies do not: attestation/overlay only.
        fingerprint_only_changed_paths.push(spec.path.to_string());
    }

    Ok(MaterialSpecsChangeReport {
        base_ref: base_ref.to_string(),
        has_material_change: !material_changed_paths.is_empty(),
        material_changed_paths,
        fingerprint_only_changed_paths,
        unchanged_paths,
    })
}

/// Outcome of the authoritative living-spec materiality evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecMaterialityOutcome {
    /// Authored prose changed in at least one living spec.
    MaterialAuthoredChange { material_changed_paths: Vec<String> },
    /// No authored prose diff, admitted solely via fresh, substantive,
    /// diff-fingerprint-bound `unchanged-with-reason` attestations across all
    /// required specs with zero unresolved mechanical contract contradictions.
    ReviewedUnchangedAttested {
        attested_paths: Vec<String>,
        reviewed_diff_fingerprint: String,
    },
}

/// Authoritative verdict returned by [`verify_spec_materiality_or_reviewed_attestation`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecMaterialityVerdict {
    pub base_ref: String,
    pub outcome: SpecMaterialityOutcome,
    pub report: MaterialSpecsChangeReport,
}

/// Mechanical contradiction detected when `unchanged-with-reason` is claimed
/// across a diff that modifies contract-bearing surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialityContradiction {
    pub surface: String,
    pub detail: String,
    pub affected_specs: Vec<String>,
}

/// Deterministic authored section extracted from a living spec after stripping
/// all auto-generated Decapod blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthoredSpecSection {
    pub spec_path: String,
    pub heading: String,
    pub anchor: String,
    pub content: String,
    pub material_body_hash: String,
    pub section_hash: String,
    pub context_kind: String,
}

const TRIVIAL_SPEC_REVIEW_REASONS: &[&str] = &[
    "na",
    "n a",
    "none",
    "no change",
    "no changes",
    "unchanged",
    "not applicable",
    "skip",
    "skipped",
    "lgtm",
    "ok",
    "okay",
    "todo",
    "tbd",
    "same",
    "minor",
    "routine",
    "routine change",
    "no spec change",
    "no spec changes",
    "nothing changed",
    "not needed",
    "no update needed",
    "no updates needed",
    "bump",
    "version bump",
    "cleanup",
    "refactor",
    "test",
    "testing",
    "fix",
    "bugfix",
    "chore",
    "trivial",
    "cosmetic",
    "unchanged with reason",
];

/// Reject empty, too-short, or boilerplate `unchanged-with-reason` rationales.
pub fn is_substantive_spec_review_reason(reason: &str) -> bool {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized: String = trimmed
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let collapsed = words.join(" ");
    if TRIVIAL_SPEC_REVIEW_REASONS.contains(&collapsed.as_str()) {
        return false;
    }
    let non_ws_chars = trimmed.chars().filter(|ch| !ch.is_whitespace()).count();
    let distinct_words: std::collections::BTreeSet<&str> =
        words.iter().copied().filter(|w| w.len() >= 2).collect();
    non_ws_chars >= 16 && distinct_words.len() >= 3
}

/// True when a path belongs to operational, deployment, workflow, infra,
/// container, script, or project configuration surfaces.
pub(crate) fn is_operational_or_deploy_path(path: &str) -> bool {
    if path == ".decapod/managed/Dockerfile.decapod" {
        return false;
    }
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    path == ".decapod/config.toml"
        || path.starts_with(".github/workflows/")
        || path.starts_with(".buildkite/")
        || path.starts_with("deploy/")
        || path.starts_with("infra/")
        || path.starts_with("k8s/")
        || path.starts_with("helm/")
        || path.starts_with("terraform/")
        || path.starts_with("scripts/")
        || file_name == "Dockerfile"
        || file_name.starts_with("Dockerfile.")
        || matches!(
            file_name,
            "docker-compose.yml"
                | "docker-compose.yaml"
                | "compose.yml"
                | "compose.yaml"
                | "Makefile"
                | "justfile"
                | "Cargo.toml"
                | "package.json"
                | "pyproject.toml"
                | "go.mod"
        )
        || matches!(ext, Some("tf" | "hcl" | "sh" | "bash" | "zsh"))
}

/// True when a path directly defines deployment, CI, container, or infra contracts.
pub(crate) fn is_deployment_contract_path(path: &str) -> bool {
    if path == ".decapod/managed/Dockerfile.decapod" {
        return false;
    }
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    path.starts_with(".github/workflows/")
        || path.starts_with(".buildkite/")
        || path.starts_with("deploy/")
        || path.starts_with("infra/")
        || path.starts_with("k8s/")
        || path.starts_with("helm/")
        || path.starts_with("terraform/")
        || file_name == "Dockerfile"
        || file_name.starts_with("Dockerfile.")
        || matches!(
            file_name,
            "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml"
        )
        || matches!(ext, Some("tf" | "hcl"))
}

/// True when a path defines public schemas or interface IDL contracts.
pub(crate) fn is_schema_or_idl_path(path: &str) -> bool {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    path.starts_with("schemas/")
        || path.starts_with("docs/schemas/")
        || path.starts_with("interfaces/jsonschema/")
        || file_name.ends_with(".schema.json")
        || matches!(file_name, "openapi.yaml" | "openapi.yml" | "openapi.json")
        || matches!(ext, Some("proto" | "graphql"))
}

/// Shared subject classifier across all materiality and review gates.
/// No file/path is ever silently exempted by name alone.
pub(crate) fn is_materiality_subject_path(path: &str) -> bool {
    is_implementation_path(path)
        || is_operational_or_deploy_path(path)
        || is_schema_or_idl_path(path)
}

/// Canonical required living specs for review given the changed paths in a diff.
/// Always includes INTERFACES, ARCHITECTURE, and SECURITY, plus OPERATIONS
/// whenever operational/deploy/workflow/infra/config/script paths changed.
pub fn required_review_specs_for_paths(changed_paths: &[String]) -> Vec<String> {
    let mut required: Vec<String> = crate::plan_governance::PUBLICATION_REVIEW_SPECS
        .iter()
        .map(|p| (*p).to_string())
        .collect();
    if changed_paths
        .iter()
        .any(|p| is_operational_or_deploy_path(p))
    {
        required.push(crate::plan_governance::OPERATIONAL_REVIEW_SPEC.to_string());
    }
    required
}

fn is_self_referential_governance_or_spec_meta_path(path: &str) -> bool {
    path == ".decapod/governance.json"
        || path == LOCAL_PROJECT_SPECS_MANIFEST
        || path == LEGACY_PROJECT_SPECS_MANIFEST
        || path == LOCAL_PROJECT_SPECS_DIR
        || path.starts_with(&format!("{LOCAL_PROJECT_SPECS_DIR}/"))
        || path.starts_with(".decapod/data/")
        || path.starts_with(".decapod/workspaces/")
        || path.starts_with(".decapod/managed/artifacts/")
        || path.starts_with(".decapod/managed/awareness/")
        || path.starts_with(".decapod/managed/context/")
        || path.starts_with(".decapod/managed/migrations/")
        || path.starts_with(".decapod/managed/policy/")
        || path.starts_with(".decapod/managed/sessions/")
        || path.starts_with(".decapod/generated/")
        || path == ".decapod/managed/governance-document.lock"
        || path == ".decapod/managed/version_counter.json"
}

fn git_bytes(repo_root: &Path, args: &[&str]) -> Result<Option<Vec<u8>>, error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
        .map_err(error::DecapodError::IoError)?;
    if output.status.success() {
        Ok(Some(output.stdout))
    } else {
        Ok(None)
    }
}

fn resolve_commit_oid(repo_root: &Path, git_ref: &str) -> Result<String, error::DecapodError> {
    let Some(out) = git_bytes(
        repo_root,
        &["rev-parse", "--verify", &format!("{git_ref}^{{commit}}")],
    )?
    else {
        return Err(error::DecapodError::ValidationError(format!(
            "Cannot resolve git commit for ref '{git_ref}'"
        )));
    };
    let oid = String::from_utf8_lossy(&out).trim().to_string();
    if oid.is_empty() {
        return Err(error::DecapodError::ValidationError(format!(
            "Resolved empty git commit for ref '{git_ref}'"
        )));
    }
    Ok(oid)
}

fn resolve_merge_base(
    repo_root: &Path,
    base_oid: &str,
    head_ref: Option<&str>,
) -> Result<String, error::DecapodError> {
    // HEAD still names the first parent during reconciliation. Once the
    // accepted parent is resolved in the index, the resulting merge will
    // have that parent as its merge base. Historical reads must ignore it.
    if head_ref.is_none()
        && let Some(parent) =
            git_bytes(repo_root, &["rev-parse", "--verify", "MERGE_HEAD^{commit}"])?
        && parent.trim_ascii() == base_oid.as_bytes()
    {
        let unmerged = git_bytes(repo_root, &["ls-files", "--unmerged", "-z"])?;
        if !unmerged.is_some_and(|entries| entries.is_empty()) {
            return Err(error::DecapodError::ValidationError(
                "Resolve and stage merge conflicts before reviewing the accepted diff".into(),
            ));
        }
        return Ok(base_oid.to_owned());
    }
    let head = head_ref.unwrap_or("HEAD");
    if let Some(out) = git_bytes(repo_root, &["merge-base", base_oid, head])? {
        let mb = String::from_utf8_lossy(&out).trim().to_string();
        if !mb.is_empty() {
            return Ok(mb);
        }
    }
    Ok(base_oid.to_string())
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Collect sorted non-self-referential paths changed between the merge base
/// and the candidate, including untracked files for a live workspace review.
pub(crate) fn changed_paths_for_materiality(
    repo_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
) -> Result<Vec<String>, error::DecapodError> {
    let base_oid = resolve_commit_oid(repo_root, base_ref)?;
    let merge_base = resolve_merge_base(repo_root, &base_oid, head_ref)?;
    Ok(materiality_diff_entries(repo_root, &merge_base, head_ref)?
        .into_keys()
        .collect())
}

struct MaterialityDiffEntry {
    base_mode: String,
    head_mode: String,
    base_oid: String,
    head_oid: String,
}

fn materiality_diff_entries(
    repo_root: &Path,
    merge_base: &str,
    head_ref: Option<&str>,
) -> Result<BTreeMap<String, Option<MaterialityDiffEntry>>, error::DecapodError> {
    let invalid_diff = || {
        error::DecapodError::ValidationError(format!(
            "Cannot inspect git diff against '{merge_base}'"
        ))
    };
    let mut diff_args = vec![
        "diff",
        "--no-renames",
        "--no-ext-diff",
        "--ignore-submodules=none",
        "--raw",
        "--no-abbrev",
        "-z",
        merge_base,
    ];
    if let Some(head) = head_ref {
        diff_args.push(head);
    }
    let diff_out = git_bytes(repo_root, &diff_args)?.ok_or_else(invalid_diff)?;
    let mut records = diff_out.split(|&byte| byte == 0);
    let mut entries = BTreeMap::new();
    while let Some(header) = records.next().filter(|record| !record.is_empty()) {
        let path = std::str::from_utf8(records.next().ok_or_else(invalid_diff)?)
            .map_err(|_| invalid_diff())?;
        let header = std::str::from_utf8(header).map_err(|_| invalid_diff())?;
        let mut fields = header
            .strip_prefix(':')
            .ok_or_else(invalid_diff)?
            .split_ascii_whitespace();
        let entry = MaterialityDiffEntry {
            base_mode: fields.next().ok_or_else(invalid_diff)?.to_owned(),
            head_mode: fields.next().ok_or_else(invalid_diff)?.to_owned(),
            base_oid: fields.next().ok_or_else(invalid_diff)?.to_owned(),
            head_oid: fields.next().ok_or_else(invalid_diff)?.to_owned(),
        };
        if !is_self_referential_governance_or_spec_meta_path(path) {
            entries.insert(path.to_owned(), Some(entry));
        }
    }

    if head_ref.is_none() {
        let diff_out = git_bytes(
            repo_root,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?
        .ok_or_else(invalid_diff)?;
        for raw in diff_out
            .split(|&byte| byte == 0)
            .filter(|raw| !raw.is_empty())
        {
            let path = std::str::from_utf8(raw).map_err(|_| invalid_diff())?;
            if !is_self_referential_governance_or_spec_meta_path(path) {
                entries.entry(path.to_owned()).or_insert(None);
            }
        }
    }
    Ok(entries)
}

fn materiality_file_mode(metadata: &fs::Metadata) -> &'static str {
    if metadata.is_symlink() {
        return "120000";
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o100 != 0 {
            return "100755";
        }
    }
    "100644"
}

/// Compute a deterministic SHA-256 fingerprint binding the exact base commit,
/// changed paths, Git entry modes, and base/candidate content.
pub fn compute_diff_fingerprint(
    repo_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
) -> Result<String, error::DecapodError> {
    let base_oid = resolve_commit_oid(repo_root, base_ref)?;
    let merge_base = resolve_merge_base(repo_root, &base_oid, head_ref)?;
    let entries = materiality_diff_entries(repo_root, &merge_base, head_ref)?;
    let mut hasher = Sha256::new();
    let local_root = repo_root.canonicalize()?;
    let local_input = if head_ref.is_none() && !entries.is_empty() {
        Some(crate::core::validation_epoch::input::BoundedEpochInput::new(&local_root)?)
    } else {
        None
    };
    hasher.update(b"spec-review-diff-v2\n");
    hasher.update(format!("base:{base_oid}\n").as_bytes());
    hasher.update(format!("merge_base:{merge_base}\n").as_bytes());

    for (path, entry) in entries {
        let base_mode = entry
            .as_ref()
            .map_or("000000", |entry| entry.base_mode.as_str());
        let base_digest = match (base_mode, entry.as_ref()) {
            ("160000", Some(entry)) => entry.base_oid.clone(),
            ("000000", _) => "ABSENT".to_string(),
            _ => committed_review_digest(repo_root, &merge_base, &path)?,
        };
        let full = local_root.join(&path);
        let untracked_mode = if entry.is_none() {
            materiality_file_mode(&fs::symlink_metadata(&full)?)
        } else {
            "000000"
        };
        let head_mode = entry
            .as_ref()
            .map_or(untracked_mode, |entry| entry.head_mode.as_str());
        let head_digest = match (head_mode, head_ref, entry.as_ref()) {
            ("000000", _, _) => "ABSENT".to_string(),
            ("160000", Some(_), Some(entry)) => entry.head_oid.clone(),
            ("160000", None, _) => working_gitlink(repo_root, &merge_base, &path)?,
            (_, Some(head), _) => committed_review_digest(repo_root, head, &path)?,
            ("120000", None, _) => {
                let target = fs::read_link(&full)?;
                sha256_bytes_hex(target.as_os_str().as_encoded_bytes())
            }
            (_, None, _) => {
                let input = local_input.as_ref().ok_or_else(|| {
                    error::DecapodError::ValidationError("Missing live spec review input".into())
                })?;
                let mut file = input.open_regular_without_links(&full)?;
                let mut hash = Sha256::new();
                std::io::copy(&mut file, &mut hash)?;
                format!("{:x}", hash.finalize())
            }
        };
        if base_mode == head_mode && base_digest == head_digest {
            continue;
        }
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(format!("{base_mode}:{base_digest}\n{head_mode}:{head_digest}\n").as_bytes());
    }

    Ok(format!("{:x}", hasher.finalize()))
}

fn working_gitlink(
    repo_root: &Path,
    merge_base: &str,
    path: &str,
) -> Result<String, error::DecapodError> {
    let invalid = || {
        error::DecapodError::ValidationError(format!(
            "Cannot inspect changed Git submodule '{path}'"
        ))
    };
    let observed = git_bytes(
        repo_root,
        &[
            "--literal-pathspecs",
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-color",
            "--submodule=short",
            "--ignore-submodules=none",
            "--full-index",
            merge_base,
            "--",
            path,
        ],
    )?
    .ok_or_else(invalid)?;
    let text = std::str::from_utf8(&observed).map_err(|_| invalid())?;
    let gitlink = text
        .lines()
        .find_map(|line| line.strip_prefix("+Subproject commit "))
        .ok_or_else(invalid)?;
    // Git marks a dirty checkout with a suffix. Retain it so a committed
    // candidate cannot reuse a review of uncommitted submodule changes.
    let oid = gitlink.strip_suffix("-dirty").unwrap_or(gitlink);
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    Ok(gitlink.to_owned())
}

fn committed_review_digest(
    repo_root: &Path,
    revision: &str,
    path: &str,
) -> Result<String, error::DecapodError> {
    let bytes =
        git_bytes(repo_root, &["show", &format!("{revision}:{path}")])?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "Cannot read changed Git entry {revision}:{path}"
            ))
        })?;
    Ok(sha256_bytes_hex(&bytes))
}

/// Compute the current workspace diff fingerprint against the configured base branch
/// when inside a Git repository with a resolvable base ref; returns `Ok(None)` in
/// non-Git fixtures.
pub fn current_workspace_diff_fingerprint(
    repo_root: &Path,
) -> Result<Option<String>, error::DecapodError> {
    let base_branch = crate::core::workspace::resolve_base_branch(repo_root, None);
    let Some(base_ref) = crate::core::workspace::base_ref_for_branch(repo_root, &base_branch)
    else {
        return Ok(None);
    };
    compute_diff_fingerprint(repo_root, &base_ref, None).map(Some)
}

pub(crate) fn projection_matches_release(path: &str, content: &str, release: &str) -> bool {
    match path {
        crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH => {
            crate::plugins::container::managed_dockerfile_matches_release(content, release).is_ok()
        }
        LOCAL_PROJECT_SPECS_MANIFEST => serde_json::from_str::<serde_json::Value>(content)
            .is_ok_and(|manifest| manifest["decapod_release"].as_str() == Some(release)),
        _ => false,
    }
}

/// Give the author a chance to refresh before binding a review to the diff.
/// Publication independently reads committed objects and checks release cuts.
pub(crate) fn check_review_projections(root: &Path) -> Result<(), error::DecapodError> {
    let cargo_path = root.join("Cargo.toml");
    if !cargo_path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let Some(cargo) = fs::read_to_string(cargo_path)
        .ok()
        .and_then(|s| toml::from_str::<toml::Table>(&s).ok())
    else {
        return Ok(());
    };
    let Some(package) = cargo.get("package").and_then(toml::Value::as_table) else {
        return Ok(());
    };
    if package.get("name").and_then(toml::Value::as_str) != Some("decapod")
        || !crate::cli::DecapodProjectConfig::load(root)?
            .proof
            .validation_github_actions_preflights
    {
        return Ok(());
    }
    let Some(release) = package.get("version").and_then(toml::Value::as_str) else {
        return Ok(());
    };
    let mut stale = Vec::new();
    for path in [
        LOCAL_PROJECT_SPECS_MANIFEST,
        crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH,
    ] {
        let file = root.join(path);
        match file.symlink_metadata() {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
            Ok(meta)
                if meta.is_file()
                    && projection_matches_release(path, &fs::read_to_string(&file)?, release) =>
            {
                continue;
            }
            Ok(_) => stale.push(path),
        }
    }
    if !stale.is_empty() {
        return Err(error::DecapodError::ValidationError(format!(
            "RELEASE_PROJECTION_DRIFT: {} must match Decapod {release}. Run `decapod rpc --op specs.refresh` (or `decapod govern project-check --refresh-specs`) with that release, review the refreshed diff, then checkpoint and commit. No review was recorded.",
            stale.join(", ")
        )));
    }
    Ok(())
}

fn read_text_at_ref_or_disk(
    repo_root: &Path,
    git_ref: Option<&str>,
    path: &str,
) -> Result<Option<String>, error::DecapodError> {
    if let Some(rev) = git_ref {
        Ok(git_show_text(repo_root, rev, path))
    } else {
        let full = repo_root.join(path);
        if full.is_file() {
            Ok(Some(
                fs::read_to_string(full).map_err(error::DecapodError::IoError)?,
            ))
        } else {
            Ok(None)
        }
    }
}

fn config_contract_changes(base_toml: Option<&str>, head_toml: Option<&str>) -> Vec<String> {
    let (Some(base_raw), Some(head_raw)) = (base_toml, head_toml) else {
        return vec![".decapod/config.toml added or removed".to_string()];
    };
    let (Ok(base_val), Ok(head_val)) = (
        toml::from_str::<toml::Value>(base_raw),
        toml::from_str::<toml::Value>(head_raw),
    ) else {
        return vec![".decapod/config.toml unparseable".to_string()];
    };
    let mut changed = Vec::new();
    for key in [
        "declared_capabilities",
        "backend",
        "container_workspaces",
        "architecture_direction",
        "product_type",
        "base_branch",
    ] {
        let b = base_val.get("repo").and_then(|r| r.get(key));
        let h = head_val.get("repo").and_then(|r| r.get(key));
        if b != h {
            changed.push(format!("repo.{key}"));
        }
    }
    for section in ["proof", "custody", "governance"] {
        if base_val.get(section) != head_val.get(section) {
            changed.push(format!("[{section}]"));
        }
    }
    changed
}

fn is_cli_or_rpc_contract_source(path: &str) -> bool {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    file_name == "cli.rs"
        || file_name == "rpc.rs"
        || path.contains("/cli/")
        || path.contains("/rpc/")
        || path == "src/decapod/lib.rs"
        || path.ends_with(".rs")
}

fn diff_alters_public_cli_rpc_contract(
    repo_root: &Path,
    merge_base: &str,
    head_ref: Option<&str>,
    path: &str,
) -> Result<bool, error::DecapodError> {
    if !is_cli_or_rpc_contract_source(path) {
        return Ok(false);
    }
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let is_dedicated_surface = file_name == "cli.rs"
        || file_name == "rpc.rs"
        || path.contains("/cli/")
        || path.contains("/rpc/")
        || path == "src/decapod/lib.rs";

    let mut args = vec!["diff", "--no-renames", "--no-ext-diff", "-U0", merge_base];
    if let Some(head) = head_ref {
        args.push(head);
    }
    args.push("--");
    args.push(path);

    let diff_text = match git_bytes(repo_root, &args)? {
        Some(bytes) if !bytes.is_empty() => String::from_utf8_lossy(&bytes).into_owned(),
        _ => {
            // Untracked new file when head_ref is None: inspect its contents as added lines.
            if head_ref.is_none() && repo_root.join(path).is_file() {
                fs::read_to_string(repo_root.join(path))
                    .map_err(error::DecapodError::IoError)?
                    .lines()
                    .map(|l| format!("+{l}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                String::new()
            }
        }
    };

    for line in diff_text.lines() {
        let Some(body) = line
            .strip_prefix('+')
            .or_else(|| line.strip_prefix('-'))
            .filter(|_| !line.starts_with("+++") && !line.starts_with("---"))
        else {
            continue;
        };
        let trimmed = body.trim();
        if trimmed.contains("RPC_OPS") {
            return Ok(true);
        }
        if is_dedicated_surface
            && (trimmed.starts_with("#[command(")
                || trimmed.starts_with("#[arg(")
                || trimmed.contains("Subcommand")
                || trimmed.starts_with("pub enum ")
                || trimmed.starts_with("pub struct ")
                || trimmed.starts_with("pub fn handle_")
                || trimmed.contains("=> rpc_handlers::")
                || (file_name == "rpc.rs" && trimmed.starts_with("pub fn ")))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Anti-falsification mechanical guard: detect contract-bearing surface changes
/// that cannot honestly leave the corresponding living specs untouched without
/// an explicit resolved human decision.
pub fn detect_materiality_contradictions(
    repo_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
    changed_paths: &[String],
) -> Result<Vec<MaterialityContradiction>, error::DecapodError> {
    let base_oid = resolve_commit_oid(repo_root, base_ref)?;
    let merge_base = resolve_merge_base(repo_root, &base_oid, head_ref)?;
    let mut contradictions = Vec::new();

    // 1. Contract-bearing .decapod/config.toml mutations
    if changed_paths.iter().any(|p| p == ".decapod/config.toml") {
        let base_cfg = git_show_text(repo_root, &merge_base, ".decapod/config.toml");
        let head_cfg = read_text_at_ref_or_disk(repo_root, head_ref, ".decapod/config.toml")?;
        let keys = config_contract_changes(base_cfg.as_deref(), head_cfg.as_deref());
        if !keys.is_empty() {
            contradictions.push(MaterialityContradiction {
                surface: ".decapod/config.toml".to_string(),
                detail: format!(
                    "Contract-bearing .decapod/config.toml settings changed: {}",
                    keys.join(", ")
                ),
                affected_specs: vec![
                    LOCAL_PROJECT_SPECS_ARCHITECTURE.to_string(),
                    LOCAL_PROJECT_SPECS_SECURITY.to_string(),
                    LOCAL_PROJECT_SPECS_OPERATIONS.to_string(),
                ],
            });
        }
    }

    // 2. Deployment / CI / Container / Infrastructure contract changes
    let deploy_paths: Vec<String> = changed_paths
        .iter()
        .filter(|p| is_deployment_contract_path(p))
        .cloned()
        .collect();
    if !deploy_paths.is_empty() {
        contradictions.push(MaterialityContradiction {
            surface: "deployment_container_workflow".to_string(),
            detail: format!(
                "Deployment/CI/container contract surfaces changed: {}",
                deploy_paths.join(", ")
            ),
            affected_specs: vec![
                LOCAL_PROJECT_SPECS_OPERATIONS.to_string(),
                LOCAL_PROJECT_SPECS_SECURITY.to_string(),
            ],
        });
    }

    // 3. Public CLI / RPC / Schema contract changes
    let mut interface_triggers = Vec::new();
    for path in changed_paths {
        if is_schema_or_idl_path(path)
            || diff_alters_public_cli_rpc_contract(repo_root, &merge_base, head_ref, path)?
        {
            interface_triggers.push(path.clone());
        }
    }
    if !interface_triggers.is_empty() {
        contradictions.push(MaterialityContradiction {
            surface: "public_cli_rpc_schema".to_string(),
            detail: format!(
                "Public CLI/RPC/schema contract surfaces changed: {}",
                interface_triggers.join(", ")
            ),
            affected_specs: vec![LOCAL_PROJECT_SPECS_INTERFACES.to_string()],
        });
    }

    Ok(contradictions)
}

fn load_plan_at_ref(
    repo_root: &Path,
    head_ref: Option<&str>,
) -> Result<Option<crate::plan_governance::GovernedPlan>, error::DecapodError> {
    let Some(head) = head_ref else {
        return crate::plan_governance::load_plan(repo_root);
    };
    let Some(raw) = git_show_text(repo_root, head, ".decapod/governance.json") else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "Invalid .decapod/governance.json at {head}: {e}"
        ))
    })?;
    let Some(plan_value) = value.get("sections").and_then(|s| s.get("plan")).cloned() else {
        return Ok(None);
    };
    if plan_value.is_null() {
        return Ok(None);
    }
    let plan = serde_json::from_value(plan_value).map_err(|e| {
        error::DecapodError::ValidationError(format!("Invalid governed plan at {head}: {e}"))
    })?;
    Ok(Some(plan))
}

fn read_spec_body_at_ref_or_disk(
    repo_root: &Path,
    head_ref: Option<&str>,
    path: &str,
) -> Result<Option<String>, error::DecapodError> {
    if let Some(head) = head_ref {
        let body = immutable_spec_text(repo_root, head, path)?;
        if body.is_empty() {
            Ok(None)
        } else {
            Ok(Some(body))
        }
    } else {
        let full = repo_root.join(path);
        if full.is_file() {
            Ok(Some(
                fs::read_to_string(full).map_err(error::DecapodError::IoError)?,
            ))
        } else {
            Ok(None)
        }
    }
}

/// Single authoritative materiality evaluator consumed by pre-build-validate,
/// validate, workspace pre-publication, remote publication, and intent reconciliation.
///
/// Admits a candidate when either:
/// 1. At least one canonical living spec has a material authored prose diff, OR
/// 2. Every required spec (`INTERFACES.md`, `ARCHITECTURE.md`, `SECURITY.md`, plus
///    `OPERATIONS.md` when operational/deploy/workflow/infra/config paths changed)
///    has a fresh, substantive `unchanged-with-reason` review in `.decapod/governance.json`
///    bound to exact current `spec_material_hash`, `repo_signal_fingerprint`, and
///    `reviewed_diff_fingerprint`, AND no unresolved mechanical contract contradiction exists.
pub fn verify_spec_materiality_or_reviewed_attestation(
    repo_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
) -> Result<SpecMaterialityVerdict, error::DecapodError> {
    let report = material_specs_change(repo_root, base_ref, head_ref)?;
    if report.has_material_change {
        return Ok(SpecMaterialityVerdict {
            base_ref: base_ref.to_string(),
            outcome: SpecMaterialityOutcome::MaterialAuthoredChange {
                material_changed_paths: report.material_changed_paths.clone(),
            },
            report,
        });
    }

    let fingerprint_only = if report.fingerprint_only_changed_paths.is_empty() {
        "none".to_string()
    } else {
        report.fingerprint_only_changed_paths.join(", ")
    };
    let fingerprint_only_err = |detail: String| {
        error::DecapodError::ValidationError(format!(
            "FINGERPRINT_ONLY_SPECS: no material authored-content change under .decapod/managed/specs/*.md versus '{base_ref}' ({detail}; fingerprint-only paths: {fingerprint_only}). \
Update the relevant living spec prose OR, for routine behavior-preserving changes that do not alter contracts, record fresh substantive reviews via `decapod govern plan review-spec --path <spec> --disposition unchanged-with-reason --reason \"<findings>\"` across all required specs, then refresh and validate."
        ))
    };

    let Some(plan) = load_plan_at_ref(repo_root, head_ref)? else {
        return Err(fingerprint_only_err(
            "no governed plan with unchanged-with-reason spec reviews recorded".to_string(),
        ));
    };
    if plan.spec_reviews.is_empty() {
        return Err(fingerprint_only_err(
            "no reviewed unchanged-with-reason spec attestations recorded".to_string(),
        ));
    }

    let changed_paths = changed_paths_for_materiality(repo_root, base_ref, head_ref)?;
    let required_specs = required_review_specs_for_paths(&changed_paths);
    let current_code_fp = repo_signal_fingerprint(repo_root)?;
    let current_diff_fp = compute_diff_fingerprint(repo_root, base_ref, head_ref)?;

    let mut reviews_by_path: BTreeMap<String, &crate::plan_governance::SpecReview> =
        BTreeMap::new();
    for req_path in &required_specs {
        let matching: Vec<_> = plan
            .spec_reviews
            .iter()
            .filter(|review| review.path == *req_path)
            .collect();
        if matching.len() != 1 {
            return Err(fingerprint_only_err(format!(
                "missing attributable unchanged-with-reason review for required spec {req_path}"
            )));
        }
        let review = matching[0];
        match review.disposition {
            crate::plan_governance::SpecReviewDisposition::RequiresDecision => {
                return Err(error::DecapodError::ValidationError(format!(
                    "SPEC_REVIEW_DECISION_REQUIRED: {req_path} records unresolved human judgment. Resolve via `decapod govern plan resolve-spec-review --path {req_path} --decision-ref <ref> --reason <rationale>`."
                )));
            }
            crate::plan_governance::SpecReviewDisposition::Updated => {
                return Err(error::DecapodError::ValidationError(format!(
                    "SPEC_REVIEW_DISPOSITION_MISMATCH: {req_path} claims 'updated' but has no material authored diff versus '{base_ref}'."
                )));
            }
            crate::plan_governance::SpecReviewDisposition::UnchangedWithReason => {}
        }

        if !is_substantive_spec_review_reason(&review.reason) {
            return Err(fingerprint_only_err(format!(
                "non-substantive or boilerplate review reason for {req_path}"
            )));
        }

        let spec_body =
            read_spec_body_at_ref_or_disk(repo_root, head_ref, req_path)?.ok_or_else(|| {
                fingerprint_only_err(format!("missing required living spec {req_path}"))
            })?;
        let observed_spec_hash = material_spec_body_hash(&spec_body);
        let diff_matches =
            review.reviewed_diff_fingerprint.as_deref() == Some(current_diff_fp.as_str());
        if review.spec_material_hash != observed_spec_hash
            || review.reviewed_code_fingerprint != current_code_fp
            || !diff_matches
        {
            return Err(error::DecapodError::ValidationError(format!(
                "STALE_SPEC_REVIEW: {req_path}, code, or base changed after review \
(base_ref={base_ref}; head_ref={}; \
observed_diff_fingerprint={current_diff_fp}; reviewed_diff_fingerprint={}; \
observed_code_fingerprint={current_code_fp}; reviewed_code_fingerprint={}; \
observed_spec_hash={observed_spec_hash}; reviewed_spec_hash={}). \
Re-review current bytes through `decapod govern plan review-spec`, refresh projections, and validate.",
                head_ref.unwrap_or("WORKTREE"),
                review
                    .reviewed_diff_fingerprint
                    .as_deref()
                    .unwrap_or("none"),
                review.reviewed_code_fingerprint,
                review.spec_material_hash
            )));
        }
        reviews_by_path.insert(req_path.clone(), review);
    }

    // Anti-falsification mechanical guard: reject unchanged-with-reason when the diff
    // alters contract-bearing surfaces unless every affected spec carries an explicit
    // resolved human decision_ref.
    let contradictions =
        detect_materiality_contradictions(repo_root, base_ref, head_ref, &changed_paths)?;
    for contradiction in contradictions {
        let resolved_by_human = contradiction.affected_specs.iter().all(|spec| {
            reviews_by_path
                .get(spec)
                .and_then(|r| r.decision_ref.as_deref())
                .is_some_and(|d| !d.trim().is_empty())
        });
        if !resolved_by_human {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_MATERIALITY_CONTRADICTION: candidate claims unchanged-with-reason across contract-bearing surface '{}' ({}), but affected living specs ({}) have no material authored update and no resolved human decision_ref. Update the affected living spec(s) materially or escalate via `review-spec --disposition requires-decision` and `resolve-spec-review`.",
                contradiction.surface,
                contradiction.detail,
                contradiction.affected_specs.join(", ")
            )));
        }
    }

    Ok(SpecMaterialityVerdict {
        base_ref: base_ref.to_string(),
        outcome: SpecMaterialityOutcome::ReviewedUnchangedAttested {
            attested_paths: required_specs,
            reviewed_diff_fingerprint: current_diff_fp,
        },
        report,
    })
}

/// Shared publication spec-review verifier enforcing current spec hashes,
/// code fingerprint, diff fingerprint, dynamic `OPERATIONS.md` coverage,
/// substantive rationales, and mechanical anti-falsification contradictions.
pub fn verify_publication_spec_reviews(
    repo_root: &Path,
    base_ref: &str,
    head_ref: Option<&str>,
) -> Result<(), error::DecapodError> {
    let changed = changed_paths_for_materiality(repo_root, base_ref, head_ref)?;
    if !changed.iter().any(|p| is_materiality_subject_path(p)) {
        return Ok(());
    }
    let plan = load_plan_at_ref(repo_root, head_ref)?.ok_or_else(|| {
        error::DecapodError::ValidationError(
            "SPEC_REVIEW_REQUIRED: initialize the governed plan and review current interfaces, architecture, and security."
                .into(),
        )
    })?;
    let required_specs = required_review_specs_for_paths(&changed);
    let fingerprint = repo_signal_fingerprint(repo_root)?;
    let current_diff_fp = compute_diff_fingerprint(repo_root, base_ref, head_ref)?;
    let report = material_specs_change(repo_root, base_ref, head_ref)?;
    let material_set: std::collections::BTreeSet<&str> = report
        .material_changed_paths
        .iter()
        .map(String::as_str)
        .collect();

    let mut reviews_by_path: BTreeMap<String, &crate::plan_governance::SpecReview> =
        BTreeMap::new();
    for path in &required_specs {
        let body = read_spec_body_at_ref_or_disk(repo_root, head_ref, path)?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "SPEC_REVIEW_REQUIRED: missing {path}. Refresh and explicitly review the current contract."
            ))
        })?;
        let hash = material_spec_body_hash(&body);
        let matching: Vec<_> = plan
            .spec_reviews
            .iter()
            .filter(|review| review.path == *path)
            .collect();
        if matching.len() != 1 {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_REVIEW_REQUIRED: explicitly review {path} against current code; use `decapod govern plan review-spec --path {path} --disposition updated|unchanged-with-reason|requires-decision --reason <review findings>`, then validate. Review does not require unnecessary prose changes."
            )));
        }
        let review = matching[0];
        if review.disposition == crate::plan_governance::SpecReviewDisposition::Updated
            && !material_set.contains(path.as_str())
        {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_REVIEW_DISPOSITION_MISMATCH: {path} has no material update. Record an honest unchanged-with-reason review instead."
            )));
        }
        if review.disposition == crate::plan_governance::SpecReviewDisposition::RequiresDecision {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_REVIEW_DECISION_REQUIRED: {path} records unresolved human judgment. Ask the human before publication; record accepted judgment using `decapod govern plan resolve-spec-review --path <path> --decision-ref <human decision reference> --reason <accepted rationale>`. Do not infer approval."
            )));
        }
        if review.disposition == crate::plan_governance::SpecReviewDisposition::UnchangedWithReason
            && !is_substantive_spec_review_reason(&review.reason)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_REVIEW_REASON_INSUFFICIENT: {path} requires substantive unchanged-with-reason review findings."
            )));
        }
        let diff_stale = match review.reviewed_diff_fingerprint.as_deref() {
            Some(recorded) => recorded != current_diff_fp,
            None => true,
        };
        if review.spec_material_hash != hash
            || review.reviewed_code_fingerprint != fingerprint
            || review.reason.trim().is_empty()
            || diff_stale
        {
            return Err(error::DecapodError::ValidationError(format!(
                "STALE_SPEC_REVIEW: {path} or code changed after review (base_ref={base_ref}; head_ref={}; observed_code_fingerprint={fingerprint}; reviewed_code_fingerprint={}; observed_spec_hash={hash}; reviewed_spec_hash={}; observed_diff_fingerprint={current_diff_fp}; reviewed_diff_fingerprint={}). Re-review current bytes through `decapod govern plan review-spec`, refresh projections, and validate.",
                head_ref.unwrap_or("WORKTREE"),
                review.reviewed_code_fingerprint,
                review.spec_material_hash,
                review
                    .reviewed_diff_fingerprint
                    .as_deref()
                    .unwrap_or("none")
            )));
        }
        reviews_by_path.insert(path.clone(), review);
    }

    let contradictions =
        detect_materiality_contradictions(repo_root, base_ref, head_ref, &changed)?;
    for contradiction in contradictions {
        let any_affected_material = contradiction
            .affected_specs
            .iter()
            .any(|spec| material_set.contains(spec.as_str()));
        if any_affected_material {
            continue;
        }
        let all_resolved_by_human = contradiction.affected_specs.iter().all(|spec| {
            reviews_by_path
                .get(spec)
                .and_then(|r| r.decision_ref.as_deref())
                .is_some_and(|d| !d.trim().is_empty())
        });
        if !all_resolved_by_human {
            return Err(error::DecapodError::ValidationError(format!(
                "SPEC_MATERIALITY_CONTRADICTION: contract-bearing surface '{}' changed ({}), but none of the affected living specs ({}) were materially updated or resolved with a human decision_ref.",
                contradiction.surface,
                contradiction.detail,
                contradiction.affected_specs.join(", ")
            )));
        }
    }

    Ok(())
}

fn slugify_anchor(heading: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in heading.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    slug.trim_end_matches('-').to_string()
}

/// Deterministically parse authored markdown sections (`##` / `###`) from a
/// living spec AFTER stripping all auto-generated Decapod blocks.
///
/// Respects fenced code blocks so shell/script `#` comments inside runbooks are
/// never split as headings. Clearly labels extracted sections as authored
/// repository context rather than binding kernel invariants.
pub fn parse_authored_spec_sections(spec_path: &str, raw_body: &str) -> Vec<AuthoredSpecSection> {
    let material = material_spec_body(raw_body);
    let material_body_hash = hash_text(&material);
    let context_kind = if spec_path == LOCAL_PROJECT_SPECS_OPERATIONS {
        "authored_repository_operational_context".to_string()
    } else {
        "authored_repository_spec_context".to_string()
    };

    let mut sections: Vec<AuthoredSpecSection> = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut fence_marker: Option<(char, usize)> = None;

    let flush = |heading: &mut Option<String>,
                 lines: &mut Vec<String>,
                 out: &mut Vec<AuthoredSpecSection>| {
        if let Some(title) = heading.take() {
            let content = lines.join("\n").trim().to_string();
            let has_body = content.lines().skip(1).any(|l| !l.trim().is_empty());
            if has_body {
                let anchor = slugify_anchor(&title);
                let section_hash = hash_text(&content);
                out.push(AuthoredSpecSection {
                    spec_path: spec_path.to_string(),
                    heading: title,
                    anchor,
                    content,
                    material_body_hash: material_body_hash.clone(),
                    section_hash,
                    context_kind: context_kind.clone(),
                });
            }
            lines.clear();
        }
    };

    for line in material.lines() {
        let trimmed = line.trim_start();
        if let Some((fch, flen)) = fence_marker {
            let count = trimmed.chars().take_while(|&c| c == fch).count();
            if count >= flen && trimmed[count..].trim().is_empty() {
                in_fence = false;
                fence_marker = None;
            }
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fch = trimmed.chars().next().unwrap_or('`');
            let flen = trimmed.chars().take_while(|&c| c == fch).count();
            if flen >= 3 {
                in_fence = true;
                fence_marker = Some((fch, flen));
            }
        }

        if !in_fence && (trimmed.starts_with("## ") || trimmed.starts_with("### ")) {
            flush(&mut current_heading, &mut current_lines, &mut sections);
            let title = trimmed.trim_start_matches('#').trim().to_string();
            if !title.is_empty() {
                current_heading = Some(title);
                current_lines.push(line.to_string());
            }
            continue;
        }

        if current_heading.is_some() {
            current_lines.push(line.to_string());
        }
    }
    flush(&mut current_heading, &mut current_lines, &mut sections);
    sections
}

/// Load deterministic authored living-spec sections for a context capsule scope
/// (`operations`, `runbooks`, or `specs`).
pub fn load_authored_spec_sections_for_scope(
    project_root: &Path,
    scope: &str,
) -> Vec<AuthoredSpecSection> {
    let spec_paths: Vec<&str> = match scope {
        "operations" | "runbooks" => vec![LOCAL_PROJECT_SPECS_OPERATIONS],
        "specs" => {
            let mut paths: Vec<&str> = LOCAL_PROJECT_SPECS.iter().map(|s| s.path).collect();
            paths.sort_unstable();
            paths
        }
        _ => return Vec::new(),
    };

    use std::io::Read;

    let Ok(root) = project_root.canonicalize() else {
        return Vec::new();
    };
    let Ok(input) = crate::core::validation_epoch::input::BoundedEpochInput::new(&root) else {
        return Vec::new();
    };
    let mut sections = Vec::new();
    for spec_path in spec_paths {
        let Ok(file) = input.open_regular_without_links(&root.join(spec_path)) else {
            continue;
        };
        const MAX_SPEC_BYTES: u64 = 64 * 1024 * 1024;
        let mut raw = String::new();
        if file
            .take(MAX_SPEC_BYTES + 1)
            .read_to_string(&mut raw)
            .is_ok()
            && raw.len() as u64 <= MAX_SPEC_BYTES
        {
            sections.extend(parse_authored_spec_sections(spec_path, &raw));
        }
    }
    sections
}

// Missing files represent an addition/deletion; a failed Git read does not.
fn immutable_spec_text(
    root: &Path,
    revision: &str,
    path: &str,
) -> Result<String, error::DecapodError> {
    let run = |args: &[&str]| -> Result<Vec<u8>, error::DecapodError> {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()?;
        if !output.status.success() {
            return Err(error::DecapodError::ValidationError(format!(
                "Cannot read immutable living spec {revision}:{path}"
            )));
        }
        Ok(output.stdout)
    };
    let entry = run(&["ls-tree", "--full-name", "-z", revision, "--", path])?;
    if entry.is_empty() {
        return Ok(String::new());
    }
    if !entry.starts_with(b"100644 blob ") {
        return Err(error::DecapodError::ValidationError(format!(
            "Immutable living spec {revision}:{path} must be a regular non-executable file"
        )));
    }
    String::from_utf8(run(&["show", &format!("{revision}:{path}")])?)
        .map_err(|_| error::DecapodError::ValidationError("Living specs must be UTF-8".into()))
}

fn strip_all_marked_blocks(body: &str, start_marker: &str, end_marker: &str) -> String {
    let mut content = body.to_string();
    while let Some(start) = content.find(start_marker) {
        let Some(end_offset) = content[start..].find(end_marker) else {
            break;
        };
        let end = start + end_offset + end_marker.len();
        content = remove_byte_range_preserving_newlines(&content, start, end);
    }
    content
}

fn strip_capability_overlay_blocks(body: &str) -> String {
    let mut content = body.to_string();
    while let Some(start) = content.find(CAPABILITY_OVERLAY_MARKER_PREFIX) {
        let after_start = &content[start..];
        let Some(start_close) = after_start.find("-->") else {
            break;
        };
        let start_marker_end = start + start_close + 3;
        let start_marker = content[start..start_marker_end].to_string();
        if !start_marker.ends_with(":start -->") {
            // Malformed marker; drop the prefix match by advancing one byte so
            // find does not re-hit the same position forever.
            content = format!("{}{}", &content[..start], &content[start + 1..]);
            continue;
        }
        // start: <!-- decapod:capability-overlay:{id}:start -->
        // end:   <!-- decapod:capability-overlay:{id}:end -->
        let end_marker = start_marker.replacen(":start -->", ":end -->", 1);
        let Some(rel_end) = content[start_marker_end..].find(&end_marker) else {
            break;
        };
        let end = start_marker_end + rel_end + end_marker.len();
        content = remove_byte_range_preserving_newlines(&content, start, end);
    }
    content
}

fn remove_byte_range_preserving_newlines(content: &str, start: usize, end: usize) -> String {
    let end = end.min(content.len());
    let start = start.min(end);
    let mut remove_start = start;
    let mut remove_end = end;
    // Expand to surrounding newline boundaries so stripping does not leave
    // double blank-line noise that could look like material churn.
    if remove_start > 0 && content.as_bytes()[remove_start - 1] == b'\n' {
        remove_start -= 1;
    }
    if remove_end < content.len() && content.as_bytes()[remove_end] == b'\n' {
        remove_end += 1;
    }
    let mut updated =
        String::with_capacity(content.len().saturating_sub(remove_end - remove_start));
    updated.push_str(&content[..remove_start]);
    updated.push_str(&content[remove_end..]);
    updated
}

fn git_show_text(project_root: &Path, git_ref: &str, rel_path: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .args([
            "-C",
            project_root.to_str().unwrap_or("."),
            "show",
            &format!("{git_ref}:{rel_path}"),
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn codebase_surface_summary(project_root: &Path) -> Result<String, error::DecapodError> {
    let mut files = Vec::new();
    collect_significant_repo_paths(project_root, project_root, &mut files)?;
    let mut counts = BTreeMap::<String, usize>::new();
    for path in files {
        let rel = path
            .strip_prefix(project_root)
            .unwrap_or(path.as_path())
            .to_string_lossy();
        let surface = rel.split('/').next().unwrap_or(".").to_string();
        *counts.entry(surface).or_default() += 1;
    }
    Ok(counts
        .into_iter()
        .map(|(surface, count)| format!("`{surface}/` ({count} files)"))
        .collect::<Vec<_>>()
        .join(", "))
}

fn format_bounded_list(items: &std::collections::BTreeSet<String>, limit: usize) -> String {
    if items.is_empty() {
        return "none detected".to_string();
    }
    let total = items.len();
    let mut rendered: Vec<String> = items
        .iter()
        .take(limit)
        .map(|item| format!("`{item}`"))
        .collect();
    if total > limit {
        rendered.push(format!("(+{} more)", total - limit));
    }
    rendered.join(", ")
}

struct CodebaseContractSnapshot {
    total_significant_files: usize,
    top_dirs: BTreeMap<String, usize>,
    core_modules: std::collections::BTreeSet<String>,
    plugin_modules: std::collections::BTreeSet<String>,
    interface_files: std::collections::BTreeSet<String>,
    workflows: std::collections::BTreeSet<String>,
    test_targets: std::collections::BTreeSet<String>,
    state_schema_files: std::collections::BTreeSet<String>,
    ops_files: std::collections::BTreeSet<String>,
    security_files: std::collections::BTreeSet<String>,
    build_manifests: std::collections::BTreeSet<String>,
}

impl CodebaseContractSnapshot {
    fn collect(project_root: &Path) -> Result<Self, error::DecapodError> {
        let mut files = Vec::new();
        collect_significant_repo_paths(project_root, project_root, &mut files)?;

        let mut top_dirs = BTreeMap::<String, usize>::new();
        let mut core_modules = std::collections::BTreeSet::new();
        let mut plugin_modules = std::collections::BTreeSet::new();
        let mut interface_files = std::collections::BTreeSet::new();
        let mut workflows = std::collections::BTreeSet::new();
        let mut test_targets = std::collections::BTreeSet::new();
        let mut state_schema_files = std::collections::BTreeSet::new();
        let mut ops_files = std::collections::BTreeSet::new();
        let mut security_files = std::collections::BTreeSet::new();
        let mut build_manifests = std::collections::BTreeSet::new();

        for path in &files {
            let rel = path
                .strip_prefix(project_root)
                .unwrap_or(path.as_path())
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let surface = rel.split('/').next().unwrap_or(".").to_string();
            *top_dirs.entry(surface).or_default() += 1;

            let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(
                file_name,
                "Cargo.toml"
                    | "package.json"
                    | "pyproject.toml"
                    | "go.mod"
                    | "BUILD.bazel"
                    | "Makefile"
                    | "flake.nix"
            ) {
                build_manifests.insert(rel.clone());
            }

            if let Some(rest) = rel.strip_prefix("src/decapod/core/") {
                if let Some(module) = rest.split('/').next() {
                    let stem = module.trim_end_matches(".rs");
                    if !stem.is_empty() && stem != "mod" {
                        core_modules.insert(stem.to_string());
                    }
                }
            } else if let Some(rest) = rel.strip_prefix("src/decapod/plugins/") {
                if let Some(module) = rest.split('/').next() {
                    let stem = module.trim_end_matches(".rs");
                    if !stem.is_empty() && stem != "mod" {
                        plugin_modules.insert(stem.to_string());
                    }
                }
            } else if let Some(rest) = rel.strip_prefix("src/")
                && let Some(module) = rest.split('/').next()
            {
                let stem = module.trim_end_matches(".rs");
                if !stem.is_empty() && stem != "mod" && stem != "decapod" {
                    core_modules.insert(stem.to_string());
                }
            }

            let lower = rel.to_ascii_lowercase();
            if rel.starts_with("api/")
                || rel.starts_with("bindings/")
                || rel.starts_with("packages/")
                || matches!(
                    file_name,
                    "cli.rs" | "rpc.rs" | "main.rs" | "lib.rs" | "interop.rs"
                )
                || lower.contains("mcp")
                || lower.contains("a2a")
                || lower.contains("http_rpc")
                || lower.contains("server")
            {
                interface_files.insert(rel.clone());
            }

            if rel.starts_with(".github/workflows/")
                && (rel.ends_with(".yml") || rel.ends_with(".yaml"))
            {
                workflows.insert(rel.clone());
            }

            if rel.starts_with("tests/") && rel.ends_with(".rs") && !rel.starts_with("tests/unit/")
            {
                test_targets.insert(rel.clone());
            }

            if rel.ends_with(".sql")
                || lower.contains("schema")
                || lower.contains("migration")
                || lower.contains("broker")
                || lower.contains("state")
                || lower.contains("workunit")
            {
                state_schema_files.insert(rel.clone());
            }

            if rel.starts_with("infra/")
                || rel.starts_with("deploy/")
                || rel.starts_with("k8s/")
                || lower.contains("dockerfile")
                || lower.contains("compose")
                || file_name == "flake.nix"
                || rel.starts_with(".github/workflows/")
            {
                ops_files.insert(rel.clone());
            }

            if lower.contains("security")
                || lower.contains("rbac")
                || lower.contains("auth")
                || lower.contains("trust")
                || lower.contains("eval")
                || lower.contains("policy")
                || lower.contains("signing")
            {
                security_files.insert(rel.clone());
            }
        }

        // Also detect top-level flake.nix / BUILD.bazel if present outside significant_repo_path.
        for extra in ["flake.nix", "BUILD.bazel"] {
            if project_root.join(extra).is_file() {
                build_manifests.insert(extra.to_string());
                if extra == "flake.nix" {
                    ops_files.insert(extra.to_string());
                }
            }
        }

        Ok(Self {
            total_significant_files: files.len(),
            top_dirs,
            core_modules,
            plugin_modules,
            interface_files,
            workflows,
            test_targets,
            state_schema_files,
            ops_files,
            security_files,
            build_manifests,
        })
    }

    fn summary_lines_for(&self, spec_path: &str) -> Vec<String> {
        match spec_path {
            LOCAL_PROJECT_SPECS_ARCHITECTURE => vec![
                format!(
                    "- Core modules ({}): {}",
                    self.core_modules.len(),
                    format_bounded_list(&self.core_modules, 16)
                ),
                format!(
                    "- Plugin/extension modules ({}): {}",
                    self.plugin_modules.len(),
                    format_bounded_list(&self.plugin_modules, 12)
                ),
                format!(
                    "- Build manifests ({}): {}",
                    self.build_manifests.len(),
                    format_bounded_list(&self.build_manifests, 8)
                ),
            ],
            LOCAL_PROJECT_SPECS_INTERFACES => vec![
                format!(
                    "- CLI/RPC/protocol surfaces ({}): {}",
                    self.interface_files.len(),
                    format_bounded_list(&self.interface_files, 16)
                ),
                format!("- Manifest authority path: `{LOCAL_PROJECT_SPECS_MANIFEST}`"),
            ],
            LOCAL_PROJECT_SPECS_VALIDATION => vec![
                format!(
                    "- CI workflows ({}): {}",
                    self.workflows.len(),
                    format_bounded_list(&self.workflows, 12)
                ),
                format!(
                    "- Integration test targets ({}): {}",
                    self.test_targets.len(),
                    format_bounded_list(&self.test_targets, 16)
                ),
            ],
            LOCAL_PROJECT_SPECS_SEMANTICS => vec![format!(
                "- State/schema/migration modules ({}): {}",
                self.state_schema_files.len(),
                format_bounded_list(&self.state_schema_files, 16)
            )],
            LOCAL_PROJECT_SPECS_OPERATIONS => vec![format!(
                "- Operational/deployment/workflow surfaces ({}): {}",
                self.ops_files.len(),
                format_bounded_list(&self.ops_files, 16)
            )],
            LOCAL_PROJECT_SPECS_SECURITY => vec![format!(
                "- Security/policy/auth surfaces ({}): {}",
                self.security_files.len(),
                format_bounded_list(&self.security_files, 16)
            )],
            _ => {
                let surfaces = self
                    .top_dirs
                    .iter()
                    .map(|(k, v)| format!("`{k}/` ({v})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                vec![
                    format!(
                        "- Tracked significant codebase files: {} across {}",
                        self.total_significant_files,
                        if surfaces.is_empty() {
                            "none detected".to_string()
                        } else {
                            surfaces
                        }
                    ),
                    format!(
                        "- Core modules: {} | Workflows: {} | Integration targets: {}",
                        self.core_modules.len(),
                        self.workflows.len(),
                        self.test_targets.len()
                    ),
                ]
            }
        }
    }
}

fn update_codebase_contract(
    body: &str,
    spec_path: &str,
    snapshot: &CodebaseContractSnapshot,
) -> String {
    let lines = snapshot.summary_lines_for(spec_path).join("\n");
    let section = format!(
        "{CODEBASE_CONTRACT_START}\n## Codebase Contract Snapshot\n\n{lines}\n{CODEBASE_CONTRACT_END}"
    );
    let cleaned = strip_all_marked_blocks(body, CODEBASE_CONTRACT_START, CODEBASE_CONTRACT_END);
    if let Some(att_pos) = cleaned.find(CODEBASE_ATTESTATION_START) {
        let before = cleaned[..att_pos].trim_end();
        let after = &cleaned[att_pos..];
        return format!("{before}\n\n{section}\n\n{after}");
    }
    format!("{}\n\n{}\n", cleaned.trim_end(), section)
}

fn update_codebase_attestation(body: &str, fingerprint: &str, surfaces: &str) -> String {
    let section = format!(
        "{CODEBASE_ATTESTATION_START}\n## Codebase Attestation\n\n- Repository signal fingerprint: `{fingerprint}`\n- Significant implementation surfaces: {surfaces}\n- Refreshed from the current codebase by `decapod rpc --op specs.refresh`\n{CODEBASE_ATTESTATION_END}"
    );
    let cleaned = canonicalize_codebase_attestation_slots(body);
    if cleaned.contains(CODEBASE_ATTESTATION_SLOT) {
        return cleaned.replace(CODEBASE_ATTESTATION_SLOT, &section);
    }
    format!("{}\n\n{}\n", cleaned.trim_end(), section)
}

const CODEBASE_ATTESTATION_SLOT: &str = "\0decapod-codebase-attestation-slot\0";

/// Remove stale attestation output while retaining the first canonical slot.
///
/// Older refreshes could leave generated headings and orphan end markers
/// outside the sentinel pair. Treat those shapes as generated residue so a
/// current refresh repairs the document in place instead of appending another
/// copy. Authored prose is preserved because only the known generated lines
/// following an attestation heading are consumed.
fn canonicalize_codebase_attestation_slots(body: &str) -> String {
    let mut content = body.to_string();
    let mut retained_slot = false;

    while let Some(start) = content.find(CODEBASE_ATTESTATION_START) {
        let end = content[start..]
            .find(CODEBASE_ATTESTATION_END)
            .map(|offset| start + offset + CODEBASE_ATTESTATION_END.len());
        match (retained_slot, end) {
            (false, Some(end)) => {
                content.replace_range(start..end, CODEBASE_ATTESTATION_SLOT);
                retained_slot = true;
            }
            (true, Some(end)) => {
                content = remove_byte_range_preserving_newlines(&content, start, end);
            }
            (false, None) => {
                content.replace_range(
                    start..start + CODEBASE_ATTESTATION_START.len(),
                    CODEBASE_ATTESTATION_SLOT,
                );
                retained_slot = true;
            }
            (true, None) => {
                content = remove_byte_range_preserving_newlines(
                    &content,
                    start,
                    start + CODEBASE_ATTESTATION_START.len(),
                );
            }
        }
    }

    let mut cleaned = String::with_capacity(content.len());
    let lines = content.split_inclusive('\n').collect::<Vec<_>>();
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if trimmed == "## Codebase Attestation" {
            index += 1;
            while index < lines.len() && is_generated_attestation_line(lines[index]) {
                index += 1;
            }
            continue;
        }
        if trimmed == CODEBASE_ATTESTATION_END || trimmed == CODEBASE_ATTESTATION_START {
            index += 1;
            continue;
        }
        cleaned.push_str(lines[index]);
        index += 1;
    }
    cleaned
}

fn is_generated_attestation_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || trimmed.starts_with("- Repository signal fingerprint:")
        || trimmed.starts_with("- Significant implementation surfaces:")
        || trimmed.starts_with("- Refreshed from the current codebase by")
        || trimmed == CODEBASE_ATTESTATION_END
}

/// Re-evaluate existing living specs against the current repository.
///
/// This intentionally preserves each document's authored content and updates
/// the bounded codebase-derived contract snapshot (#1122), codebase attestation
/// block, capability overlays, and manifest hashes. Scaffold rendering belongs
/// exclusively to fresh `decapod init`.
/// Refresh managed living-spec projections AND (when already present) the
/// release-bound `.decapod/managed/Dockerfile.decapod` pin (#2945) so
/// `decapod rpc --op specs.refresh` resolves `RELEASE_PROJECTION_DRIFT`
/// in a single fast call without creating a Dockerfile where none exists.
pub(crate) fn refresh_specs_and_existing_managed_dockerfile(
    project_root: &Path,
    declared_capabilities: &[String],
) -> Result<ProjectSpecsManifest, error::DecapodError> {
    let manifest = refresh_specs_from_codebase(project_root, declared_capabilities)?;
    if crate::plugins::container::managed_dockerfile_path(project_root).is_file() {
        crate::plugins::container::refresh_managed_dockerfile_release(project_root)?;
    }
    Ok(manifest)
}

pub fn refresh_specs_from_codebase(
    project_root: &Path,
    declared_capabilities: &[String],
) -> Result<ProjectSpecsManifest, error::DecapodError> {
    crate::core::workspace::ensure_isolated_workspace_for_projection_mutation(project_root)?;
    let fingerprint = repo_signal_fingerprint(project_root)?;
    let surfaces = codebase_surface_summary(project_root)?;
    let contract_snapshot = CodebaseContractSnapshot::collect(project_root)?;
    let mut updates = Vec::new();
    for spec in LOCAL_PROJECT_SPECS {
        let path = project_root.join(spec.path);
        if !path.exists() {
            continue;
        }
        let body = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let updated = reconcile_capability_overlays(spec.path, body.clone(), declared_capabilities);
        let updated = update_codebase_attestation(&updated, &fingerprint, &surfaces);
        let updated = update_codebase_contract(&updated, spec.path, &contract_snapshot);
        let updated = normalize_markdown_heading_boundaries(&updated);
        ensure_authored_refresh_preserved(spec.path, &body, &updated)?;
        if updated != body {
            updates.push((path, updated));
        }
    }
    // Preflight every document before writing any of them. A preservation
    // failure must be visible and leave the input specs and manifest intact.
    for (path, updated) in updates {
        crate::core::fs_permissions::write_private(path, updated)
            .map_err(error::DecapodError::IoError)?;
    }
    refresh_specs_manifest(project_root, declared_capabilities)
}

fn ensure_authored_refresh_preserved(
    path: &str,
    before: &str,
    after: &str,
) -> Result<(), error::DecapodError> {
    let authored = |body: &str| {
        let material = strip_auto_generated_spec_blocks(body);
        let material = canonicalize_codebase_attestation_slots(&material);
        normalize_markdown_heading_boundaries(&material)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Older malformed generated ranges can enclose a canonical authored
    // section. Check that section independently of marker stripping too.
    let proof_surfaces = |body: &str| {
        let normalized = normalize_markdown_heading_boundaries(body);
        let section = normalized.split_once("\n## Proof Surfaces\n")?.1;
        let section = section.split("\n## ").next().unwrap_or(section);
        Some(authored(section))
    };
    if authored(before) != authored(after) || proof_surfaces(before) != proof_surfaces(after) {
        return Err(error::DecapodError::ValidationError(format!(
            "SPEC_REFRESH_AUTHORED_CONTENT_LOSS: refresh would replace authored content in {path} (including any Proof Surfaces obligations). No specs were written by this refresh. Preserve the original document and escalate malformed generated boundaries to a human/maintainer; section headings alone never authorize regeneration."
        )));
    }
    Ok(())
}

/// Keep Markdown headings structurally separate when repairing older compacted
/// living specs. This only changes an inline `## ` heading marker outside fenced
/// code; authored prose and fenced examples remain untouched.
pub fn normalize_markdown_heading_boundaries(body: &str) -> String {
    let mut normalized = String::with_capacity(body.len());
    let mut in_fence = false;

    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            normalized.push_str(line);
            continue;
        }

        if in_fence {
            normalized.push_str(line);
            continue;
        }

        if trimmed.starts_with("## ")
            && !normalized.trim().is_empty()
            && !normalized.ends_with("\n\n")
        {
            normalized.push('\n');
        }

        let repaired_line = line.replace(":- ", ":\n- ").replace(".- [ ]", ".\n- [ ]");
        let mut remainder = repaired_line.as_str();
        loop {
            let Some(index) = remainder.find("## ") else {
                normalized.push_str(remainder);
                break;
            };
            // `### ` contains `## ` at offset one; it is already a valid
            // level-three heading and must not be split into `#` + `##`.
            if index > 0 && remainder.as_bytes()[index - 1] == b'#' {
                let end = index + 3;
                normalized.push_str(&remainder[..end]);
                remainder = &remainder[end..];
                continue;
            }
            if index == 0 {
                normalized.push_str(remainder);
                break;
            }

            normalized.push_str(&remainder[..index]);
            if !normalized.ends_with('\n') {
                normalized.push('\n');
                normalized.push('\n');
            }
            normalized.push_str("## ");
            remainder = &remainder[index + 3..];
        }

        // Older generated specs also compacted a heading's first table row,
        // checklist item, quote, or code fence onto the heading line. Repair
        // those boundaries while leaving ordinary prose and fenced examples
        // unchanged.
        if !in_fence {
            let content_end = normalized.trim_end_matches('\n').len();
            let line_start = normalized[..content_end]
                .rfind('\n')
                .map(|index| index + 1)
                .unwrap_or(0);
            let suffix = &normalized[line_start..content_end];
            if suffix.starts_with("## ") {
                let heading_end = ["| ", "- ", "> ", "```"]
                    .iter()
                    .filter_map(|marker| suffix.find(marker).filter(|index| *index > 3))
                    .min();
                if let Some(index) = heading_end {
                    normalized.insert(line_start + index, '\n');
                    normalized.insert(line_start + index + 1, '\n');
                }
            }
        }

        // A compacted table uses `||` where row boundaries were lost. This
        // conversion is restricted to non-fenced text so Rust/SQL examples
        // containing `||` remain byte-stable.
        if !in_fence {
            let content_end = normalized.trim_end_matches('\n').len();
            let line_start = normalized[..content_end]
                .rfind('\n')
                .map(|index| index + 1)
                .unwrap_or(0);
            let suffix = &normalized[line_start..content_end];
            if suffix.starts_with('|') {
                let repaired = suffix.replace("||", "|\n|");
                let trailing_newline = &normalized[content_end..];
                normalized.replace_range(line_start.., &format!("{repaired}{trailing_newline}"));
            }
        }
    }

    // A previous projection pass could join a closing fence directly to the
    // next heading. The exact marker is unambiguous in Markdown and is safe to
    // repair after the fenced-content pass above.
    normalized
        .replace("```## ", "```\n\n## ")
        .replace("\n#\n\n## ", "\n\n### ")
}

/// Validate the deterministic Mermaid subset used by generated specs.
pub fn mermaid_syntax_errors(body: &str) -> Vec<String> {
    const KINDS: &[&str] = &[
        "block-beta",
        "c4context",
        "classDiagram",
        "erDiagram",
        "flowchart",
        "gantt",
        "gitGraph",
        "graph",
        "journey",
        "mindmap",
        "pie",
        "quadrantChart",
        "sequenceDiagram",
        "stateDiagram",
        "timeline",
        "xychart-beta",
    ];
    let mut errors = Vec::new();
    let mut block_start = None;
    let mut block = Vec::new();
    for (line_no, line) in body.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed == "```mermaid" {
            if block_start.is_some() {
                errors.push(format!("line {}: nested Mermaid fence", line_no + 1));
            } else {
                block_start = Some(line_no + 1);
                block.clear();
            }
            continue;
        }
        if block_start.is_some() && trimmed == "```" {
            let start = block_start.take().unwrap_or(line_no + 1);
            let first = block
                .iter()
                .map(String::as_str)
                .map(str::trim)
                .find(|l| !l.is_empty());
            match first {
                None => errors.push(format!("line {start}: empty Mermaid diagram")),
                Some(declaration) if !KINDS.iter().any(|kind| declaration.starts_with(kind)) => {
                    errors.push(format!(
                        "line {start}: unsupported Mermaid declaration `{declaration}`"
                    ));
                }
                Some(_) => {
                    let mut stack = Vec::new();
                    for character in block.iter().flat_map(|line| line.chars()) {
                        match character {
                            '[' | '(' | '{' => stack.push(character),
                            ']' | ')' | '}' => {
                                let expected = match character {
                                    ']' => '[',
                                    ')' => '(',
                                    '}' => '{',
                                    _ => unreachable!(),
                                };
                                if stack.pop() != Some(expected) {
                                    errors.push(format!(
                                        "line {start}: unbalanced Mermaid delimiter `{character}`"
                                    ));
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if !stack.is_empty() {
                        errors.push(format!("line {start}: unbalanced Mermaid delimiters"));
                    }
                }
            }
            block.clear();
            continue;
        }
        if block_start.is_some() {
            block.push(line.to_string());
        }
    }
    if let Some(start) = block_start {
        errors.push(format!("line {start}: unclosed Mermaid fence"));
    }
    errors
}

pub const SPEC_HEADING_REGRESSION_CODE: &str = "SPEC_HEADING_REGRESSION";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpecHeadingRegression {
    pub file: String,
    pub dropped_headings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpecHeadingAuditReport {
    pub base_commit: String,
    pub target_label: String,
    pub checked_files: usize,
    pub regressions: Vec<SpecHeadingRegression>,
}

impl SpecHeadingAuditReport {
    pub fn has_regressions(&self) -> bool {
        !self.regressions.is_empty()
    }

    pub fn format_diagnostic(&self) -> String {
        let short_base = if self.base_commit.len() > 12 {
            &self.base_commit[..12]
        } else {
            &self.base_commit
        };
        let mut lines = vec![format!(
            "{SPEC_HEADING_REGRESSION_CODE}: merge dropped accepted-base `## ` Living Specs heading(s) relative to {short_base} (target: {}):",
            self.target_label
        )];
        for item in &self.regressions {
            lines.push(format!(
                "  - {}: {}",
                item.file,
                item.dropped_headings.join(", ")
            ));
        }
        lines.push(
            "Restore the dropped `## ` section(s) from the accepted base, or re-run `decapod govern artifacts reconcile-merge --allow-dropped-spec-headings` if heading removal is intentional."
                .to_string(),
        );
        lines.join("\n")
    }
}

/// Deterministically extract top-level ATX `## ` headings from a Living Spec
/// markdown document, ignoring fenced code blocks (` ``` ` / `~~~`) (#2909).
pub fn extract_top_level_spec_headings(markdown: &str) -> Vec<String> {
    let mut headings = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut active_fence: Option<(char, usize)> = None;

    for raw_line in markdown.lines() {
        let line = raw_line.trim_end();
        let trimmed_start = line.trim_start();
        if let Some((fence_char, fence_len)) = active_fence {
            let run = trimmed_start
                .chars()
                .take_while(|&c| c == fence_char)
                .count();
            if run >= fence_len && trimmed_start[run..].trim().is_empty() {
                active_fence = None;
            }
            continue;
        }
        if let Some(first) = trimmed_start.chars().next()
            && (first == '`' || first == '~')
        {
            let run = trimmed_start.chars().take_while(|&c| c == first).count();
            if run >= 3 && (first == '~' || !trimmed_start[run..].contains('`')) {
                active_fence = Some((first, run));
                continue;
            }
        }
        if line.starts_with("## ") && seen.insert(line.to_string()) {
            headings.push(line.to_string());
        }
    }
    headings
}

fn spec_audit_git_stdout(repo_root: &Path, args: &[&str]) -> Result<String, error::DecapodError> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(repo_root)
        .output()
        .map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "SPEC_HEADING_AUDIT_GIT_FAILED: git {:?}: {err}",
                args
            ))
        })?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "SPEC_HEADING_AUDIT_GIT_FAILED: git {:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn list_committed_spec_markdown_files(
    repo_root: &Path,
    rev: &str,
) -> Result<Vec<String>, error::DecapodError> {
    let raw = spec_audit_git_stdout(
        repo_root,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            rev,
            "--",
            LOCAL_PROJECT_SPECS_DIR,
        ],
    )?;
    let mut files: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|path| path.ends_with(".md"))
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

fn compute_dropped_headings(base_markdown: &str, target_markdown: Option<&str>) -> Vec<String> {
    let base_headings = extract_top_level_spec_headings(base_markdown);
    if base_headings.is_empty() {
        return Vec::new();
    }
    let current_set: std::collections::BTreeSet<String> = target_markdown
        .map(|md| extract_top_level_spec_headings(md).into_iter().collect())
        .unwrap_or_default();
    base_headings
        .into_iter()
        .filter(|heading| !current_set.contains(heading))
        .collect()
}

/// Compare top-level `## ` headings in `.decapod/managed/specs/*.md` between an
/// accepted base commit and the current working tree (#2909).
pub fn audit_spec_heading_regressions_against_working_tree(
    repo_root: &Path,
    base_commit: &str,
) -> Result<SpecHeadingAuditReport, error::DecapodError> {
    let resolved_base = spec_audit_git_stdout(
        repo_root,
        &[
            "rev-parse",
            "--verify",
            &format!("{base_commit}^{{commit}}"),
        ],
    )?
    .trim()
    .to_string();
    let base_files = list_committed_spec_markdown_files(repo_root, &resolved_base)?;
    let mut regressions = Vec::new();
    for rel_path in &base_files {
        let base_markdown =
            spec_audit_git_stdout(repo_root, &["show", &format!("{resolved_base}:{rel_path}")])?;
        let current_markdown = fs::read_to_string(repo_root.join(rel_path)).ok();
        let dropped = compute_dropped_headings(&base_markdown, current_markdown.as_deref());
        if !dropped.is_empty() {
            regressions.push(SpecHeadingRegression {
                file: rel_path.clone(),
                dropped_headings: dropped,
            });
        }
    }
    Ok(SpecHeadingAuditReport {
        base_commit: resolved_base,
        target_label: "working_tree".to_string(),
        checked_files: base_files.len(),
        regressions,
    })
}

/// Compare top-level `## ` headings in `.decapod/managed/specs/*.md` between an
/// accepted base commit and a committed target revision (`HEAD` or SHA) (#2909).
pub fn audit_spec_heading_regressions_between_commits(
    repo_root: &Path,
    base_commit: &str,
    head_commit: &str,
) -> Result<SpecHeadingAuditReport, error::DecapodError> {
    let resolved_base = spec_audit_git_stdout(
        repo_root,
        &[
            "rev-parse",
            "--verify",
            &format!("{base_commit}^{{commit}}"),
        ],
    )?
    .trim()
    .to_string();
    let resolved_head = spec_audit_git_stdout(
        repo_root,
        &[
            "rev-parse",
            "--verify",
            &format!("{head_commit}^{{commit}}"),
        ],
    )?
    .trim()
    .to_string();
    let base_files = list_committed_spec_markdown_files(repo_root, &resolved_base)?;
    let mut regressions = Vec::new();
    for rel_path in &base_files {
        let base_markdown =
            spec_audit_git_stdout(repo_root, &["show", &format!("{resolved_base}:{rel_path}")])?;
        let head_markdown =
            spec_audit_git_stdout(repo_root, &["show", &format!("{resolved_head}:{rel_path}")])
                .ok();
        let dropped = compute_dropped_headings(&base_markdown, head_markdown.as_deref());
        if !dropped.is_empty() {
            regressions.push(SpecHeadingRegression {
                file: rel_path.clone(),
                dropped_headings: dropped,
            });
        }
    }
    Ok(SpecHeadingAuditReport {
        base_commit: resolved_base,
        target_label: resolved_head,
        checked_files: base_files.len(),
        regressions,
    })
}
#[cfg(test)]
#[path = "../../../tests/unit/core/project_specs_tests.rs"]
mod tests;
