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
        hasher.update(spec.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(hash_text(&body).as_bytes());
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

fn collect_significant_repo_paths(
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
        if path.is_dir() {
            collect_significant_repo_paths(root, &path, out)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let rel = match path.strip_prefix(root) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let rel_str = rel.to_string_lossy();
        let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if significant_repo_path(&rel_str, file_name) {
            out.push(path);
        }
    }
    Ok(())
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
            let stable_path = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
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
            let content_hash = hash_text(&String::from_utf8_lossy(&content));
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
            let relative = relative.to_str().ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "EPOCH_INPUT_UNSUPPORTED: non-UTF-8 source path".into(),
                )
            })?;
            if significant_repo_path(relative, name.to_str().unwrap_or_default()) {
                files.push(path);
            }
        }
        Ok(())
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
#[cfg(test)]
#[path = "../../../tests/unit/core/project_specs_tests.rs"]
mod tests;
