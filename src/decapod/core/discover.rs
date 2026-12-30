//! Zero-config, read-only, zero-egress committed-tree repository discovery (#2458).
//!
//! Scans committed Git trees using read-only `git` commands (`GIT_OPTIONAL_LOCKS=0`,
//! `--no-optional-locks`, `--no-renames`) without creating `.decapod/`, sessions,
//! locks, or mutating any files on disk.
//!
//! Invariants:
//! - Strictly read-only (`read_only = true`, `mutations_performed = 0`).
//! - Zero network egress and zero execution of repository code or Git hooks.
//! - Anchored explicitly to `(repo_id, commit_sha, hash_alg, branch, tag)`.
//! - Secret values are NEVER read or emitted: sensitive files (`.env`, `.pem`, `.key`,
//!   etc.) are excluded before reading; explicit `.env.example`/`.env.sample`/`.env.template`
//!   files yield validated key names ONLY.

use crate::cli::DiscoverCli;
use crate::core::analyze::OperationClass;
use crate::core::bounded_process::BoundedCommand;
use crate::core::error::DecapodError;
use crate::core::observability_projections::qualification::{
    AuthorityEvidenceClass, BoundedCoverage, EndpointSemantics, TotalsSemantics,
    build_bounded_coverage, build_endpoint_semantics, resolve_and_validate_backend_profile,
    validate_requested_schema_version,
};
use crate::core::observability_projections::snapshot::{
    OBSERVE_SCHEMA_VERSION, ObservationSnapshot, capture_observation_with, compute_repo_id,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Versioned schema identifier for `decapod discover` reports.
pub const DISCOVER_SCHEMA_VERSION: &str = "decapod.discover.v1";

/// Versioned schema identifier for initial baseline observations seed.
pub const CAUSAL_GRAPH_SCHEMA_VERSION: &str = "decapod.causal-graph.v1";

const DEFAULT_MAX_FILES: usize = 50_000;
const HARD_MAX_FILES: usize = 200_000;
const DEFAULT_MAX_CONTENT_BYTES: u64 = 8 * 1024 * 1024;
const HARD_MAX_CONTENT_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_MAX_CONTENT_FILES: usize = 1_024;
const MAX_SINGLE_BLOB_BYTES: usize = 64 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(12);

/// Bounded options for committed-tree repository discovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoverOptions {
    #[serde(default = "default_rev")]
    pub rev: String,
    #[serde(default = "default_max_files")]
    pub max_files: usize,
    #[serde(default = "default_max_content_bytes")]
    pub max_content_bytes: u64,
    #[serde(default = "default_max_content_files")]
    pub max_content_files: usize,
}

fn default_rev() -> String {
    "HEAD".to_string()
}

fn default_max_files() -> usize {
    DEFAULT_MAX_FILES
}

fn default_max_content_bytes() -> u64 {
    DEFAULT_MAX_CONTENT_BYTES
}

fn default_max_content_files() -> usize {
    DEFAULT_MAX_CONTENT_FILES
}

impl Default for DiscoverOptions {
    fn default() -> Self {
        Self {
            rev: default_rev(),
            max_files: DEFAULT_MAX_FILES,
            max_content_bytes: DEFAULT_MAX_CONTENT_BYTES,
            max_content_files: DEFAULT_MAX_CONTENT_FILES,
        }
    }
}

impl DiscoverOptions {
    fn validate(&self) -> Result<(), DecapodError> {
        let rev = self.rev.trim();
        if rev.is_empty() || rev.starts_with('-') || rev.contains('\0') {
            return Err(DecapodError::ValidationError(
                "DISCOVER_REV_INVALID: revision must be a non-empty Git revision without leading '-'"
                    .to_string(),
            ));
        }
        if self.max_files == 0 || self.max_files > HARD_MAX_FILES {
            return Err(DecapodError::ValidationError(format!(
                "DISCOVER_BOUNDS_INVALID: max_files must be in 1..={HARD_MAX_FILES}"
            )));
        }
        if self.max_content_bytes == 0 || self.max_content_bytes > HARD_MAX_CONTENT_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "DISCOVER_BOUNDS_INVALID: max_content_bytes must be in 1..={HARD_MAX_CONTENT_BYTES}"
            )));
        }
        if self.max_content_files == 0 || self.max_content_files > 10_000 {
            return Err(DecapodError::ValidationError(
                "DISCOVER_BOUNDS_INVALID: max_content_files must be in 1..=10000".to_string(),
            ));
        }
        Ok(())
    }
}

/// Immutable Git tree anchor for every discovery report (#2458).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoverAnchor {
    pub repo_id: String,
    pub commit_sha: String,
    pub tree_sha: String,
    pub hash_alg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub revision_requested: String,
    pub working_tree_dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuildSystemEntry {
    pub kind: String,
    pub manifest_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspace_members: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_test_commands: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CiWorkflowEntry {
    pub provider: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IacDefinitionEntry {
    pub kind: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DatabaseMigrationEntry {
    pub kind: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApiSpecEntry {
    pub kind: String,
    pub path: String,
}

/// Declared environment variable / secret key name parsed from template files ONLY.
/// Secret values are NEVER stored or emitted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeclaredSecretKey {
    pub key: String,
    pub source_path: String,
    pub line: usize,
}

/// Baseline static Cryptographic Bill of Materials (CBOM) algorithm occurrence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CbomAlgorithmEntry {
    pub algorithm: String,
    pub family: String,
    pub deprecated: bool,
    pub occurrence_count: usize,
    pub sample_paths: Vec<String>,
}

/// Non-destructive suggested bootstrap files (never written automatically).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootstrapSuggestion {
    pub written_to_disk: bool,
    pub mutations_performed: usize,
    pub config_toml_path: String,
    pub config_toml_suggested: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_toml_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_toml_suggested: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalGraphNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalGraphEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CausalGraphSeed {
    pub schema_version: String,
    pub anchor: DiscoverAnchor,
    pub nodes: Vec<CausalGraphNode>,
    pub edges: Vec<CausalGraphEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoverBounds {
    pub max_files: usize,
    pub max_content_bytes: u64,
    pub max_content_files: usize,
    pub tree_entries_scanned: usize,
    pub blobs_inspected: usize,
    pub content_bytes_read: u64,
    pub skipped_symlinks: usize,
    pub skipped_submodules: usize,
    pub excluded_sensitive_files: usize,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truncation_reasons: Vec<String>,
}

/// Complete deterministic discovery report emitted by `decapod discover`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoverReport {
    pub schema_version: String,
    pub operation_class: String,
    pub read_only: bool,
    pub zero_egress: bool,
    pub mutations_performed: usize,
    pub anchor: DiscoverAnchor,
    pub bounds: DiscoverBounds,
    pub languages: BTreeMap<String, usize>,
    pub build_systems: Vec<BuildSystemEntry>,
    pub package_manifests: Vec<String>,
    pub ci_workflows: Vec<CiWorkflowEntry>,
    pub iac_definitions: Vec<IacDefinitionEntry>,
    pub database_migrations: Vec<DatabaseMigrationEntry>,
    pub api_specs: Vec<ApiSpecEntry>,
    pub declared_secret_keys: Vec<DeclaredSecretKey>,
    pub cbom_algorithms: Vec<CbomAlgorithmEntry>,
    pub bootstrap_suggestion: BootstrapSuggestion,
    pub causal_graph_seed: CausalGraphSeed,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional_capability_hints:
        Option<crate::core::optional_capabilities::OptionalCapabilityDiscoveryReport>,
    pub discovery_digest: String,
}

/// Query parameters for read-only allowlisted `observe.discover` RPC and HTTP route.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoverQuery {
    #[serde(default)]
    pub rev: Option<String>,
    #[serde(default)]
    pub max_files: Option<usize>,
    #[serde(default)]
    pub max_content_bytes: Option<u64>,
    #[serde(default)]
    pub expected_schema_version: Option<String>,
    #[serde(default)]
    pub backend_profile: Option<String>,
}

/// `decapod.observe.v1` wrapper for `observe.discover` RPC and HTTP responses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoverProjection {
    pub schema_version: String,
    pub discover_schema_version: String,
    pub read_only: bool,
    pub authoritative: bool,
    pub endpoint_semantics: EndpointSemantics,
    pub coverage: BoundedCoverage,
    pub snapshot: ObservationSnapshot,
    pub discovery: DiscoverReport,
}

#[derive(Debug, Clone)]
struct TreeBlobEntry {
    oid: String,
    path: String,
}

fn run_git_readonly(repo_root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("--no-optional-locks")
        .args(args)
        .bounded_output(GIT_TIMEOUT)
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn run_git_trimmed(repo_root: &Path, args: &[&str]) -> Option<String> {
    let bytes = run_git_readonly(repo_root, args)?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn resolve_anchor(repo_root: &Path, rev: &str) -> Result<DiscoverAnchor, DecapodError> {
    let inside = run_git_trimmed(repo_root, &["rev-parse", "--is-inside-work-tree"]);
    if inside.as_deref() != Some("true") {
        return Err(DecapodError::ValidationError(format!(
            "DISCOVER_NOT_GIT_REPO: '{}' is not inside a Git repository",
            repo_root.display()
        )));
    }

    let commit_spec = format!("{rev}^{{commit}}");
    let commit_sha = run_git_trimmed(repo_root, &["rev-parse", "--verify", &commit_spec])
        .ok_or_else(|| {
            DecapodError::ValidationError(format!(
                "DISCOVER_REVISION_UNRESOLVED: cannot resolve committed revision '{rev}' (repository may have no commits yet)"
            ))
        })?;
    let tree_spec = format!("{commit_sha}^{{tree}}");
    let tree_sha =
        run_git_trimmed(repo_root, &["rev-parse", "--verify", &tree_spec]).unwrap_or_default();

    let hash_alg =
        match run_git_trimmed(repo_root, &["rev-parse", "--show-object-format"]).as_deref() {
            Some("sha256") => "sha256".to_string(),
            Some("sha1") => "sha1".to_string(),
            _ => {
                if commit_sha.len() == 64 {
                    "sha256".to_string()
                } else {
                    "sha1".to_string()
                }
            }
        };

    let branch = if rev == "HEAD" {
        run_git_trimmed(repo_root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
    } else {
        let local_ref = format!("refs/heads/{rev}");
        if run_git_trimmed(repo_root, &["rev-parse", "--verify", &local_ref]).is_some() {
            Some(rev.to_string())
        } else {
            None
        }
    };
    let tag = run_git_trimmed(
        repo_root,
        &["describe", "--tags", "--exact-match", &commit_sha],
    );

    // Explicitly use `--no-renames` to avoid O(N^2) rename detection overhead.
    let working_tree_dirty = run_git_readonly(
        repo_root,
        &["status", "--porcelain=v1", "--no-renames", "-uno"],
    )
    .map(|bytes| !bytes.is_empty())
    .unwrap_or(false);

    let repo_id = compute_repo_id(repo_root);

    Ok(DiscoverAnchor {
        repo_id,
        commit_sha,
        tree_sha,
        hash_alg,
        branch,
        tag,
        revision_requested: rev.to_string(),
        working_tree_dirty,
    })
}

fn enumerate_committed_tree(
    repo_root: &Path,
    commit_sha: &str,
    max_files: usize,
) -> Result<(Vec<TreeBlobEntry>, usize, usize, bool), DecapodError> {
    let raw = run_git_readonly(
        repo_root,
        &["ls-tree", "-r", "--full-tree", "-z", commit_sha],
    )
    .ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "DISCOVER_TREE_READ_FAILED: failed to enumerate committed tree for '{commit_sha}'"
        ))
    })?;

    let mut entries = Vec::new();
    let mut skipped_symlinks = 0usize;
    let mut skipped_submodules = 0usize;
    let mut truncated = false;

    for record in raw.split(|&b| b == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab_pos) = record.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let header = String::from_utf8_lossy(&record[..tab_pos]);
        let path = String::from_utf8_lossy(&record[tab_pos + 1..]).to_string();
        let mut parts = header.split_whitespace();
        let mode = parts.next().unwrap_or_default();
        let obj_type = parts.next().unwrap_or_default();
        let oid = parts.next().unwrap_or_default();

        if mode == "120000" {
            skipped_symlinks += 1;
            continue;
        }
        if mode == "160000" || obj_type == "commit" {
            skipped_submodules += 1;
            continue;
        }
        if obj_type != "blob" {
            continue;
        }
        if entries.len() >= max_files {
            truncated = true;
            break;
        }
        entries.push(TreeBlobEntry {
            oid: oid.to_string(),
            path,
        });
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((entries, skipped_symlinks, skipped_submodules, truncated))
}

fn is_env_example_template(rel_path: &str) -> bool {
    let base = rel_path
        .rsplit('/')
        .next()
        .unwrap_or(rel_path)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        ".env.example" | ".env.sample" | ".env.template" | ".env.dist" | "env.example"
    ) || base.ends_with(".env.example")
        || base.ends_with(".env.sample")
        || base.ends_with(".env.template")
        || base.ends_with(".env.dist")
}

fn is_excluded_sensitive_path(rel_path: &str) -> bool {
    if is_env_example_template(rel_path) {
        return false;
    }
    let lower = rel_path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    base == ".env"
        || base.starts_with(".env.")
        || base.ends_with(".env")
        || base.ends_with(".pem")
        || base.ends_with(".key")
        || base.ends_with(".p12")
        || base.ends_with(".pfx")
        || base.ends_with(".jks")
        || base.ends_with(".kdbx")
        || base == "id_rsa"
        || base == "id_ed25519"
        || base == "id_ecdsa"
        || base == ".npmrc"
        || base == ".netrc"
        || base == ".pypirc"
        || base == "credentials.json"
        || base == "secrets.yaml"
        || base == "secrets.yml"
        || base == "secrets.json"
        || base == "secrets.toml"
        || lower.contains("/.aws/")
        || lower.contains("/.ssh/")
}

fn language_for_path(rel_path: &str) -> Option<&'static str> {
    let base = rel_path.rsplit('/').next().unwrap_or(rel_path);
    if base == "Dockerfile" || base.starts_with("Dockerfile.") || base.ends_with(".Dockerfile") {
        return Some("Dockerfile");
    }
    if base == "Makefile" || base == "GNUmakefile" {
        return Some("Makefile");
    }
    if base == "Jenkinsfile" || base.starts_with("Jenkinsfile.") {
        return Some("Groovy");
    }
    let ext = Path::new(base)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "rs" => Some("Rust"),
        "go" => Some("Go"),
        "ts" | "tsx" | "mts" | "cts" => Some("TypeScript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("JavaScript"),
        "py" | "pyi" => Some("Python"),
        "java" => Some("Java"),
        "kt" | "kts" => Some("Kotlin"),
        "rb" => Some("Ruby"),
        "c" | "h" => Some("C"),
        "cc" | "cpp" | "cxx" | "hpp" => Some("C++"),
        "cs" => Some("C#"),
        "swift" => Some("Swift"),
        "sh" | "bash" | "zsh" => Some("Shell"),
        "sql" => Some("SQL"),
        "tf" | "tfvars" | "hcl" | "tofu" => Some("HCL"),
        "proto" => Some("Protobuf"),
        "graphql" | "gql" => Some("GraphQL"),
        "nix" => Some("Nix"),
        "toml" => Some("TOML"),
        "yaml" | "yml" => Some("YAML"),
        "json" | "jsonc" => Some("JSON"),
        "md" | "mdx" => Some("Markdown"),
        _ => None,
    }
}

fn build_system_kind_for_manifest(rel_path: &str) -> Option<&'static str> {
    let base = rel_path.rsplit('/').next().unwrap_or(rel_path);
    match base {
        "Cargo.toml" => Some("cargo"),
        "go.mod" | "go.work" => Some("go"),
        "package.json" => Some("node"),
        "pnpm-workspace.yaml" => Some("pnpm"),
        "pyproject.toml" | "setup.py" | "requirements.txt" | "Pipfile" => Some("python"),
        "BUILD.bazel" | "MODULE.bazel" | "WORKSPACE" | "WORKSPACE.bazel" => Some("bazel"),
        "pom.xml" => Some("maven"),
        "build.gradle" | "build.gradle.kts" => Some("gradle"),
        "CMakeLists.txt" => Some("cmake"),
        "Makefile" => Some("make"),
        "Justfile" | "justfile" => Some("just"),
        "Gemfile" => Some("bundler"),
        "mix.exs" => Some("mix"),
        "flake.nix" => Some("nix"),
        "deno.json" | "deno.jsonc" => Some("deno"),
        _ => None,
    }
}

fn detect_ci_workflow(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_ascii_lowercase();
    let base = rel_path.rsplit('/').next().unwrap_or(rel_path);
    if lower.starts_with(".github/workflows/")
        && (lower.ends_with(".yml") || lower.ends_with(".yaml"))
    {
        return Some("github_actions");
    }
    if lower.starts_with(".buildkite/") && (lower.ends_with(".yml") || lower.ends_with(".yaml")) {
        return Some("buildkite");
    }
    if lower == ".gitlab-ci.yml" || lower == ".gitlab-ci.yaml" {
        return Some("gitlab_ci");
    }
    if base == "Jenkinsfile" || base.starts_with("Jenkinsfile.") {
        return Some("jenkins");
    }
    if lower == ".circleci/config.yml" || lower == ".circleci/config.yaml" {
        return Some("circleci");
    }
    if lower == "azure-pipelines.yml" || lower == "azure-pipelines.yaml" {
        return Some("azure_pipelines");
    }
    None
}

fn detect_iac_by_path(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_ascii_lowercase();
    let base = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let base_lower = base.to_ascii_lowercase();

    if lower.ends_with(".tf") || lower.ends_with(".tf.json") {
        return Some("terraform");
    }
    if lower.ends_with(".tofu") {
        return Some("opentofu");
    }
    if base == "Pulumi.yaml"
        || base == "Pulumi.yml"
        || (base.starts_with("Pulumi.") && (base.ends_with(".yaml") || base.ends_with(".yml")))
    {
        return Some("pulumi");
    }
    if base == "Chart.yaml" || base == "Chart.yml" {
        return Some("helm");
    }
    if base_lower == "kustomization.yaml" || base_lower == "kustomization.yml" {
        return Some("kustomize");
    }
    if base == "Dockerfile" || base.starts_with("Dockerfile.") || base.ends_with(".Dockerfile") {
        return Some("docker");
    }
    if matches!(
        base_lower.as_str(),
        "compose.yml" | "compose.yaml" | "docker-compose.yml" | "docker-compose.yaml"
    ) || ((base_lower.starts_with("docker-compose.") || base_lower.starts_with("compose."))
        && (base_lower.ends_with(".yml") || base_lower.ends_with(".yaml")))
    {
        return Some("docker_compose");
    }
    if base_lower == "wrangler.toml" || base_lower == "wrangler.jsonc" {
        return Some("cloudflare_workers");
    }
    if base_lower == "vercel.json" {
        return Some("vercel");
    }
    if base_lower == "fly.toml" {
        return Some("fly_io");
    }
    if base_lower == "serverless.yml"
        || base_lower == "serverless.yaml"
        || base_lower == "samconfig.toml"
    {
        return Some("serverless");
    }
    if lower.ends_with(".cfn.yaml")
        || lower.ends_with(".cfn.yml")
        || lower.ends_with(".cfn.json")
        || lower.contains("cloudformation/")
    {
        return Some("cloudformation");
    }
    None
}

fn detect_database_migration(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);

    if base == "schema.prisma" || (lower.contains("prisma/migrations/") && lower.ends_with(".sql"))
    {
        return Some("prisma");
    }
    if lower.contains("alembic/versions/") && lower.ends_with(".py") {
        return Some("alembic");
    }
    if base.starts_with("drizzle.config.") {
        return Some("drizzle");
    }
    if lower.contains("flyway/") && lower.ends_with(".sql") {
        return Some("flyway");
    }
    if lower.contains("liquibase/")
        && (lower.ends_with(".sql") || lower.ends_with(".xml") || lower.ends_with(".yaml"))
    {
        return Some("liquibase");
    }
    if (lower.starts_with("migrations/")
        || lower.contains("/migrations/")
        || lower.contains("supabase/migrations/")
        || lower.contains("db/migrate/"))
        && (lower.ends_with(".sql") || lower.ends_with(".rb") || lower.ends_with(".ts"))
    {
        return Some("sql_migration");
    }
    if base == "schema.sql" || lower.ends_with("/schema.sql") {
        return Some("schema_sql");
    }
    None
}

fn detect_api_spec_by_path(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if lower.ends_with(".proto") {
        return Some("protobuf");
    }
    if lower.ends_with(".graphql") || lower.ends_with(".gql") {
        return Some("graphql");
    }
    if (base.starts_with("openapi") || base.starts_with("swagger"))
        && (base.ends_with(".yaml") || base.ends_with(".yml") || base.ends_with(".json"))
    {
        return Some("openapi");
    }
    if base.starts_with("asyncapi")
        && (base.ends_with(".yaml") || base.ends_with(".yml") || base.ends_with(".json"))
    {
        return Some("asyncapi");
    }
    None
}

fn is_cbom_candidate_path(rel_path: &str) -> bool {
    if is_excluded_sensitive_path(rel_path) || is_env_example_template(rel_path) {
        return false;
    }
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".lock")
        || lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with(".svg")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".wasm")
        || lower.starts_with(".decapod/managed/")
    {
        return false;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    matches!(
        ext,
        "rs" | "go"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "py"
            | "java"
            | "kt"
            | "rb"
            | "c"
            | "h"
            | "cpp"
            | "cs"
            | "swift"
            | "tf"
            | "yaml"
            | "yml"
            | "toml"
            | "json"
            | "sh"
    )
}

fn needs_content_inspection(rel_path: &str) -> bool {
    if is_excluded_sensitive_path(rel_path) {
        return false;
    }
    if is_env_example_template(rel_path) || build_system_kind_for_manifest(rel_path).is_some() {
        return true;
    }
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") || lower.ends_with(".json") {
        // Inspect for CloudFormation / K8s / OpenAPI / CBOM
        return true;
    }
    is_cbom_candidate_path(rel_path)
}

/// Batch-read selected Git blobs in a single `git cat-file --batch` invocation.
fn read_blobs_batched(
    repo_root: &Path,
    blobs: &[&TreeBlobEntry],
    max_content_bytes: u64,
) -> (BTreeMap<String, String>, u64, bool) {
    let mut contents = BTreeMap::new();
    let mut bytes_read = 0u64;
    let mut truncated = false;
    if blobs.is_empty() {
        return (contents, 0, false);
    }

    let mut child = match Command::new("git")
        .current_dir(repo_root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["--no-optional-locks", "cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return (contents, 0, false),
    };

    if let Some(mut stdin) = child.stdin.take() {
        for entry in blobs {
            if writeln!(stdin, "{}", entry.oid).is_err() {
                break;
            }
        }
    }

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        for entry in blobs {
            let mut header = String::new();
            match reader.read_line(&mut header) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let parts: Vec<&str> = header.split_whitespace().collect();
            if parts.len() < 3 || parts[1] != "blob" {
                continue;
            }
            let Ok(size) = parts[2].parse::<usize>() else {
                continue;
            };
            let remaining = max_content_bytes.saturating_sub(bytes_read) as usize;
            let to_store = size.min(MAX_SINGLE_BLOB_BYTES).min(remaining);
            let mut buf = vec![0u8; to_store];
            if to_store > 0 && reader.read_exact(&mut buf).is_err() {
                break;
            }
            // Drain any remaining bytes of this object + trailing newline.
            let to_drain = size.saturating_sub(to_store) + 1;
            if std::io::copy(
                &mut reader.by_ref().take(to_drain as u64),
                &mut std::io::sink(),
            )
            .is_err()
            {
                break;
            }
            if remaining == 0 && size > 0 {
                truncated = true;
                continue;
            }
            bytes_read = bytes_read.saturating_add(to_store as u64);
            if !buf.contains(&0)
                && let Ok(text) = String::from_utf8(buf)
            {
                contents.insert(entry.path.clone(), text);
            }
        }
    }

    let _ = child.wait();
    (contents, bytes_read, truncated)
}

/// Extract ONLY declared environment variable key names from `.env.example`-style
/// template files. Values are immediately discarded and never returned.
pub fn parse_env_template_key_names(source_path: &str, text: &str) -> Vec<DeclaredSecretKey> {
    let mut keys = Vec::new();
    let mut seen = BTreeSet::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed
            .strip_prefix("export ")
            .map(str::trim)
            .unwrap_or(trimmed);
        let Some((lhs, _discarded_value)) = body.split_once('=') else {
            continue;
        };
        let key = lhs.trim();
        if is_valid_env_key_name(key) && seen.insert(key.to_string()) {
            keys.push(DeclaredSecretKey {
                key: key.to_string(),
                source_path: source_path.to_string(),
                line: idx + 1,
            });
        }
    }
    keys
}

fn is_valid_env_key_name(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_') && key.len() <= 128
}

fn inspect_manifest_details(kind: &str, text: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut workspace_members = Vec::new();
    let mut test_cmds = Vec::new();

    match kind {
        "cargo" => {
            test_cmds.push("cargo test".to_string());
            if let Some(content) = text
                && let Ok(val) = toml::from_str::<toml::Value>(content)
                && let Some(members) = val
                    .get("workspace")
                    .and_then(|w| w.get("members"))
                    .and_then(toml::Value::as_array)
            {
                for m in members {
                    if let Some(s) = m.as_str() {
                        workspace_members.push(s.to_string());
                    }
                }
            }
        }
        "go" => {
            test_cmds.push("go test ./...".to_string());
        }
        "node" => {
            if let Some(content) = text
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(content)
            {
                if val
                    .get("scripts")
                    .and_then(|s| s.get("test"))
                    .and_then(serde_json::Value::as_str)
                    .is_some()
                {
                    test_cmds.push("npm test".to_string());
                }
                if let Some(ws) = val.get("workspaces") {
                    if let Some(arr) = ws.as_array() {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                workspace_members.push(s.to_string());
                            }
                        }
                    } else if let Some(arr) =
                        ws.get("packages").and_then(serde_json::Value::as_array)
                    {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                workspace_members.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }
        "python" => {
            test_cmds.push("pytest".to_string());
        }
        "bazel" => {
            test_cmds.push("bazel test //...".to_string());
        }
        "maven" => {
            test_cmds.push("mvn test".to_string());
        }
        "gradle" => {
            test_cmds.push("./gradlew test".to_string());
        }
        "make" => {
            test_cmds.push("make test".to_string());
        }
        "deno" => {
            test_cmds.push("deno test".to_string());
        }
        "mix" => {
            test_cmds.push("mix test".to_string());
        }
        "bundler" => {
            test_cmds.push("bundle exec rspec".to_string());
        }
        _ => {}
    }

    workspace_members.sort();
    workspace_members.dedup();
    (workspace_members, test_cmds)
}

struct CbomPattern {
    algorithm: &'static str,
    family: &'static str,
    deprecated: bool,
    needles: &'static [&'static str],
}

const CBOM_PATTERNS: &[CbomPattern] = &[
    CbomPattern {
        algorithm: "SHA-256",
        family: "hash",
        deprecated: false,
        needles: &["sha-256", "sha256", "sha_256"],
    },
    CbomPattern {
        algorithm: "SHA-384",
        family: "hash",
        deprecated: false,
        needles: &["sha-384", "sha384", "sha_384"],
    },
    CbomPattern {
        algorithm: "SHA-512",
        family: "hash",
        deprecated: false,
        needles: &["sha-512", "sha512", "sha_512"],
    },
    CbomPattern {
        algorithm: "BLAKE3",
        family: "hash",
        deprecated: false,
        needles: &["blake3"],
    },
    CbomPattern {
        algorithm: "SHA-1",
        family: "hash",
        deprecated: true,
        needles: &[
            "sha-1",
            "sha1::",
            "crypto/sha1",
            "hashlib.sha1",
            "createhash('sha1')",
            "createhash(\"sha1\")",
        ],
    },
    CbomPattern {
        algorithm: "MD5",
        family: "hash",
        deprecated: true,
        needles: &[
            "crypto/md5",
            "hashlib.md5",
            "md5::",
            "createhash('md5')",
            "createhash(\"md5\")",
        ],
    },
    CbomPattern {
        algorithm: "Ed25519",
        family: "asymmetric_signature",
        deprecated: false,
        needles: &["ed25519"],
    },
    CbomPattern {
        algorithm: "X25519",
        family: "key_exchange",
        deprecated: false,
        needles: &["x25519"],
    },
    CbomPattern {
        algorithm: "ECDSA",
        family: "asymmetric_signature",
        deprecated: false,
        needles: &["ecdsa", "secp256r1", "secp256k1", "p-256", "es256"],
    },
    CbomPattern {
        algorithm: "RSA",
        family: "asymmetric",
        deprecated: false,
        needles: &["rsa-oaep", "rsassa", "rs256", "crypto/rsa", "rsa::"],
    },
    CbomPattern {
        algorithm: "AES-256-GCM",
        family: "symmetric_aead",
        deprecated: false,
        needles: &["aes-256-gcm", "aes256gcm", "aes_256_gcm"],
    },
    CbomPattern {
        algorithm: "ChaCha20-Poly1305",
        family: "symmetric_aead",
        deprecated: false,
        needles: &["chacha20-poly1305", "chacha20poly1305", "chacha20_poly1305"],
    },
    CbomPattern {
        algorithm: "HMAC",
        family: "mac",
        deprecated: false,
        needles: &["hmac-sha", "hmac::", "crypto/hmac", "createhmac"],
    },
    CbomPattern {
        algorithm: "HKDF",
        family: "kdf",
        deprecated: false,
        needles: &["hkdf"],
    },
    CbomPattern {
        algorithm: "Argon2",
        family: "kdf",
        deprecated: false,
        needles: &["argon2"],
    },
    CbomPattern {
        algorithm: "PBKDF2",
        family: "kdf",
        deprecated: false,
        needles: &["pbkdf2"],
    },
    CbomPattern {
        algorithm: "ML-KEM",
        family: "post_quantum",
        deprecated: false,
        needles: &["ml-kem", "ml_kem", "kyber"],
    },
    CbomPattern {
        algorithm: "ML-DSA",
        family: "post_quantum",
        deprecated: false,
        needles: &["ml-dsa", "ml_dsa", "dilithium"],
    },
];

fn scan_cbom(
    rel_path: &str,
    text: &str,
    hits: &mut BTreeMap<&'static str, (&'static str, bool, usize, BTreeSet<String>)>,
) {
    let lower = text.to_ascii_lowercase();
    for pat in CBOM_PATTERNS {
        let mut count = 0usize;
        for needle in pat.needles {
            count = count.saturating_add(lower.matches(needle).count());
        }
        if count > 0 {
            let entry = hits
                .entry(pat.algorithm)
                .or_insert_with(|| (pat.family, pat.deprecated, 0, BTreeSet::new()));
            entry.2 = entry.2.saturating_add(count);
            if entry.3.len() < 12 {
                entry.3.insert(rel_path.to_string());
            }
        }
    }
}

fn build_bootstrap_suggestion(
    repo_root: &Path,
    languages: &BTreeMap<String, usize>,
    build_systems: &[BuildSystemEntry],
    anchor: &DiscoverAnchor,
) -> BootstrapSuggestion {
    let product_name = repo_root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "repository".to_string());
    let base_branch = anchor.branch.as_deref().unwrap_or("main");

    let mut primary_langs: Vec<(&String, &usize)> = languages
        .iter()
        .filter(|(lang, _)| {
            !matches!(
                lang.as_str(),
                "Markdown" | "JSON" | "YAML" | "TOML" | "Dockerfile" | "Makefile"
            )
        })
        .collect();
    primary_langs.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let top_langs: Vec<String> = primary_langs
        .into_iter()
        .take(5)
        .map(|(l, _)| l.clone())
        .collect();

    let mut detected_surfaces: BTreeSet<String> = BTreeSet::new();
    let mut proof_commands: BTreeSet<String> = BTreeSet::new();
    let mut workspace_members: BTreeSet<String> = BTreeSet::new();

    for bs in build_systems {
        detected_surfaces.insert(bs.kind.clone());
        for cmd in &bs.suggested_test_commands {
            proof_commands.insert(cmd.clone());
        }
        for member in &bs.workspace_members {
            workspace_members.insert(member.clone());
        }
    }

    let langs_toml = top_langs
        .iter()
        .map(|l| format!("    \"{l}\","))
        .collect::<Vec<_>>()
        .join("\n");
    let surfaces_toml = detected_surfaces
        .iter()
        .map(|s| format!("    \"{s}\","))
        .collect::<Vec<_>>()
        .join("\n");
    let cmds_toml = proof_commands
        .iter()
        .map(|c| format!("    \"{c}\","))
        .collect::<Vec<_>>()
        .join("\n");

    let config_toml_suggested = format!(
        "# Suggested non-destructive bootstrap config (generated read-only by `decapod discover`)\n\
schema_version = \"1.0.0\"\n\n\
[repo]\n\
product_name = \"{product_name}\"\n\
base_branch = \"{base_branch}\"\n\
backend = \"local\"\n\
primary_languages = [\n\
{langs_toml}\n\
]\n\
detected_surfaces = [\n\
{surfaces_toml}\n\
]\n\n\
[proof]\n\
commands = [\n\
{cmds_toml}\n\
]\n"
    );

    let (group_toml_path, group_toml_suggested) = if !workspace_members.is_empty() {
        let members_toml = workspace_members
            .iter()
            .map(|m| format!("[[repos]]\npath = \"{m}\"\n"))
            .collect::<Vec<_>>()
            .join("\n");
        (
            Some("decapod-group.toml".to_string()),
            Some(format!(
                "# Suggested non-destructive workspace group manifest (generated read-only by `decapod discover`)\n\
schema_version = \"1.0.0\"\n\n\
{members_toml}"
            )),
        )
    } else {
        (None, None)
    };

    BootstrapSuggestion {
        written_to_disk: false,
        mutations_performed: 0,
        config_toml_path: ".decapod/config.toml".to_string(),
        config_toml_suggested,
        group_toml_path,
        group_toml_suggested,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_causal_graph_seed(
    anchor: &DiscoverAnchor,
    build_systems: &[BuildSystemEntry],
    ci_workflows: &[CiWorkflowEntry],
    iac_definitions: &[IacDefinitionEntry],
    database_migrations: &[DatabaseMigrationEntry],
    api_specs: &[ApiSpecEntry],
    declared_secret_keys: &[DeclaredSecretKey],
    cbom_algorithms: &[CbomAlgorithmEntry],
) -> CausalGraphSeed {
    let repo_node_id = format!("repo:{}@{}", anchor.repo_id, anchor.commit_sha);
    let mut nodes = vec![CausalGraphNode {
        id: repo_node_id.clone(),
        kind: "repository_commit".to_string(),
        label: format!(
            "{} ({}:{})",
            anchor.repo_id,
            anchor.hash_alg,
            &anchor.commit_sha[..anchor.commit_sha.len().min(12)]
        ),
        path: None,
    }];
    let mut edges = Vec::new();

    for bs in build_systems.iter().take(64) {
        let id = format!("build:{}:{}", bs.kind, bs.manifest_path);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "build_system".to_string(),
            label: bs.kind.clone(),
            path: Some(bs.manifest_path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "contains_build_manifest".to_string(),
        });
    }
    for ci in ci_workflows.iter().take(64) {
        let id = format!("ci:{}:{}", ci.provider, ci.path);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "ci_workflow".to_string(),
            label: ci.provider.clone(),
            path: Some(ci.path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "contains_ci_workflow".to_string(),
        });
    }
    for iac in iac_definitions.iter().take(64) {
        let id = format!("iac:{}:{}", iac.kind, iac.path);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "iac_definition".to_string(),
            label: iac.kind.clone(),
            path: Some(iac.path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "contains_iac_definition".to_string(),
        });
    }
    for mig in database_migrations.iter().take(64) {
        let id = format!("db:{}:{}", mig.kind, mig.path);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "database_migration".to_string(),
            label: mig.kind.clone(),
            path: Some(mig.path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "contains_database_migration".to_string(),
        });
    }
    for spec in api_specs.iter().take(64) {
        let id = format!("api:{}:{}", spec.kind, spec.path);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "api_spec".to_string(),
            label: spec.kind.clone(),
            path: Some(spec.path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "contains_api_spec".to_string(),
        });
    }
    for key in declared_secret_keys.iter().take(64) {
        let id = format!("secret_key:{}:{}", key.source_path, key.key);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "declared_secret_key".to_string(),
            label: key.key.clone(),
            path: Some(key.source_path.clone()),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "declares_secret_key".to_string(),
        });
    }
    for cbom in cbom_algorithms.iter().take(64) {
        let id = format!("cbom:{}", cbom.algorithm);
        nodes.push(CausalGraphNode {
            id: id.clone(),
            kind: "cbom_algorithm".to_string(),
            label: format!("{} ({})", cbom.algorithm, cbom.family),
            path: cbom.sample_paths.first().cloned(),
        });
        edges.push(CausalGraphEdge {
            from: repo_node_id.clone(),
            to: id,
            relation: "uses_crypto_primitive".to_string(),
        });
    }

    CausalGraphSeed {
        schema_version: CAUSAL_GRAPH_SCHEMA_VERSION.to_string(),
        anchor: anchor.clone(),
        nodes,
        edges,
    }
}

/// Run deterministic, read-only, zero-egress committed-tree discovery on `repo_root`.
pub fn discover_repository(
    repo_root: &Path,
    options: &DiscoverOptions,
) -> Result<DiscoverReport, DecapodError> {
    options.validate()?;
    let target = repo_root.canonicalize().map_err(|e| {
        DecapodError::ValidationError(format!(
            "DISCOVER_TARGET_INVALID: cannot inspect '{}': {e}",
            repo_root.display()
        ))
    })?;
    if !target.is_dir() {
        return Err(DecapodError::ValidationError(format!(
            "DISCOVER_TARGET_INVALID: '{}' is not a directory",
            target.display()
        )));
    }

    let anchor = resolve_anchor(&target, options.rev.trim())?;
    let (entries, skipped_symlinks, skipped_submodules, files_truncated) =
        enumerate_committed_tree(&target, &anchor.commit_sha, options.max_files)?;

    let mut languages: BTreeMap<String, usize> = BTreeMap::new();
    let mut package_manifests: Vec<String> = Vec::new();
    let mut ci_workflows: Vec<CiWorkflowEntry> = Vec::new();
    let mut iac_definitions: Vec<IacDefinitionEntry> = Vec::new();
    let mut database_migrations: Vec<DatabaseMigrationEntry> = Vec::new();
    let mut api_specs: Vec<ApiSpecEntry> = Vec::new();
    let mut excluded_sensitive_files = 0usize;

    // Prioritize high-signal files (templates & manifests) before general source blobs
    // so content budgets never starve secret-key templates or manifests.
    let mut priority_blobs: Vec<&TreeBlobEntry> = Vec::new();
    let mut secondary_blobs: Vec<&TreeBlobEntry> = Vec::new();

    for entry in &entries {
        if is_excluded_sensitive_path(&entry.path) {
            excluded_sensitive_files += 1;
            continue;
        }
        if let Some(lang) = language_for_path(&entry.path) {
            *languages.entry(lang.to_string()).or_insert(0) += 1;
        }
        if build_system_kind_for_manifest(&entry.path).is_some() {
            package_manifests.push(entry.path.clone());
        }
        if let Some(provider) = detect_ci_workflow(&entry.path) {
            ci_workflows.push(CiWorkflowEntry {
                provider: provider.to_string(),
                path: entry.path.clone(),
            });
        }
        if let Some(kind) = detect_iac_by_path(&entry.path) {
            iac_definitions.push(IacDefinitionEntry {
                kind: kind.to_string(),
                path: entry.path.clone(),
            });
        }
        if let Some(kind) = detect_database_migration(&entry.path) {
            database_migrations.push(DatabaseMigrationEntry {
                kind: kind.to_string(),
                path: entry.path.clone(),
            });
        }
        if let Some(kind) = detect_api_spec_by_path(&entry.path) {
            api_specs.push(ApiSpecEntry {
                kind: kind.to_string(),
                path: entry.path.clone(),
            });
        }

        if is_env_example_template(&entry.path)
            || build_system_kind_for_manifest(&entry.path).is_some()
        {
            priority_blobs.push(entry);
        } else if needs_content_inspection(&entry.path) {
            secondary_blobs.push(entry);
        }
    }

    let mut selected_blobs: Vec<&TreeBlobEntry> =
        Vec::with_capacity(options.max_content_files.min(entries.len()));
    let mut content_files_truncated = false;
    for blob in priority_blobs.into_iter().chain(secondary_blobs) {
        if selected_blobs.len() >= options.max_content_files {
            content_files_truncated = true;
            break;
        }
        selected_blobs.push(blob);
    }

    let (blob_contents, content_bytes_read, bytes_truncated) =
        read_blobs_batched(&target, &selected_blobs, options.max_content_bytes);

    let mut build_systems: Vec<BuildSystemEntry> = Vec::new();
    for manifest_path in &package_manifests {
        if let Some(kind) = build_system_kind_for_manifest(manifest_path) {
            let (workspace_members, suggested_test_commands) = inspect_manifest_details(
                kind,
                blob_contents.get(manifest_path).map(String::as_str),
            );
            build_systems.push(BuildSystemEntry {
                kind: kind.to_string(),
                manifest_path: manifest_path.clone(),
                workspace_members,
                suggested_test_commands,
            });
        }
    }

    let mut declared_secret_keys: Vec<DeclaredSecretKey> = Vec::new();
    let mut cbom_hits: BTreeMap<&'static str, (&'static str, bool, usize, BTreeSet<String>)> =
        BTreeMap::new();
    let mut seen_iac: BTreeSet<(String, String)> = iac_definitions
        .iter()
        .map(|i| (i.kind.clone(), i.path.clone()))
        .collect();
    let mut seen_api: BTreeSet<(String, String)> = api_specs
        .iter()
        .map(|a| (a.kind.clone(), a.path.clone()))
        .collect();

    for (path, text) in &blob_contents {
        if is_env_example_template(path) {
            declared_secret_keys.extend(parse_env_template_key_names(path, text));
            continue;
        }
        // Content-based CloudFormation / Kubernetes / OpenAPI detection for generic YAML/JSON files.
        let lower_path = path.to_ascii_lowercase();
        if lower_path.ends_with(".yaml")
            || lower_path.ends_with(".yml")
            || lower_path.ends_with(".json")
        {
            if text.contains("AWSTemplateFormatVersion")
                && seen_iac.insert(("cloudformation".to_string(), path.clone()))
            {
                iac_definitions.push(IacDefinitionEntry {
                    kind: "cloudformation".to_string(),
                    path: path.clone(),
                });
            }
            if text.contains("apiVersion:")
                && text.contains("kind:")
                && !lower_path.starts_with(".github/workflows/")
            {
                let k8s_kind = if text.contains("argoproj.io/") {
                    "argocd"
                } else {
                    "kubernetes"
                };
                if seen_iac.insert((k8s_kind.to_string(), path.clone())) {
                    iac_definitions.push(IacDefinitionEntry {
                        kind: k8s_kind.to_string(),
                        path: path.clone(),
                    });
                }
            }
            if (text.contains("\"openapi\"") || text.contains("openapi:"))
                && text.contains("paths")
                && seen_api.insert(("openapi".to_string(), path.clone()))
            {
                api_specs.push(ApiSpecEntry {
                    kind: "openapi".to_string(),
                    path: path.clone(),
                });
            }
        }
        if is_cbom_candidate_path(path) {
            scan_cbom(path, text, &mut cbom_hits);
        }
    }

    declared_secret_keys.sort();
    declared_secret_keys.dedup();
    package_manifests.sort();
    ci_workflows.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.provider.cmp(&b.provider))
    });
    iac_definitions.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.kind.cmp(&b.kind)));
    database_migrations.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.kind.cmp(&b.kind)));
    api_specs.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.kind.cmp(&b.kind)));

    let cbom_algorithms: Vec<CbomAlgorithmEntry> = cbom_hits
        .into_iter()
        .map(
            |(algorithm, (family, deprecated, occurrence_count, paths))| CbomAlgorithmEntry {
                algorithm: algorithm.to_string(),
                family: family.to_string(),
                deprecated,
                occurrence_count,
                sample_paths: paths.into_iter().collect(),
            },
        )
        .collect();

    let mut truncation_reasons = Vec::new();
    if files_truncated {
        truncation_reasons.push("max_files_reached".to_string());
    }
    if content_files_truncated {
        truncation_reasons.push("max_content_files_reached".to_string());
    }
    if bytes_truncated {
        truncation_reasons.push("max_content_bytes_reached".to_string());
    }
    let truncated = !truncation_reasons.is_empty();

    let bootstrap_suggestion =
        build_bootstrap_suggestion(&target, &languages, &build_systems, &anchor);
    let causal_graph_seed = build_causal_graph_seed(
        &anchor,
        &build_systems,
        &ci_workflows,
        &iac_definitions,
        &database_migrations,
        &api_specs,
        &declared_secret_keys,
        &cbom_algorithms,
    );

    let optional_capability_hints = build_discover_optional_capability_hints(
        &target,
        &ci_workflows,
        &iac_definitions,
        &api_specs,
    );

    let mut report = DiscoverReport {
        schema_version: DISCOVER_SCHEMA_VERSION.to_string(),
        operation_class: OperationClass::AnalyzeReadOnly.as_str().to_string(),
        read_only: true,
        zero_egress: true,
        mutations_performed: 0,
        anchor,
        bounds: DiscoverBounds {
            max_files: options.max_files,
            max_content_bytes: options.max_content_bytes,
            max_content_files: options.max_content_files,
            tree_entries_scanned: entries.len(),
            blobs_inspected: blob_contents.len(),
            content_bytes_read,
            skipped_symlinks,
            skipped_submodules,
            excluded_sensitive_files,
            truncated,
            truncation_reasons,
        },
        languages,
        build_systems,
        package_manifests,
        ci_workflows,
        iac_definitions,
        database_migrations,
        api_specs,
        declared_secret_keys,
        cbom_algorithms,
        bootstrap_suggestion,
        causal_graph_seed,
        optional_capability_hints,
        discovery_digest: String::new(),
    };
    let canonical_bytes = serde_json::to_vec(&report).unwrap_or_default();
    report.discovery_digest = format!("sha256:{:x}", Sha256::digest(&canonical_bytes));
    Ok(report)
}

fn build_discover_optional_capability_hints(
    repo_root: &Path,
    ci_workflows: &[CiWorkflowEntry],
    iac_definitions: &[IacDefinitionEntry],
    api_specs: &[ApiSpecEntry],
) -> Option<crate::core::optional_capabilities::OptionalCapabilityDiscoveryReport> {
    let project_cfg = crate::cli::DecapodProjectConfig::load(repo_root)
        .ok()
        .map(|c| c.capabilities);
    let store_root = crate::core::marketplace::resolve_marketplace_home(Some(repo_root), None).ok();
    let mut ctx = crate::core::optional_capabilities::OptionalDiscoveryContext::from_env_and_config(
        project_cfg.as_ref(),
        false,
        store_root.as_deref(),
    );
    // `decapod discover` is unconditionally zero-egress; keep hints strictly offline.
    ctx.offline_mode = true;
    if !ctx.opt_in_enabled || ctx.is_ci || ctx.is_noninteractive {
        return None;
    }

    let mut signals = BTreeSet::new();
    for iac in iac_definitions {
        signals.insert(iac.kind.to_ascii_lowercase());
    }
    for ci in ci_workflows {
        signals.insert(ci.provider.to_ascii_lowercase());
    }
    for api in api_specs {
        signals.insert(api.kind.to_ascii_lowercase());
    }

    let installed = store_root
        .and_then(|root| {
            crate::core::marketplace::MarketplaceClient::new(
                crate::core::marketplace::MarketplaceConfig {
                    store_root: root,
                    endpoint: None,
                    allow_loopback_http: false,
                    max_artifact_bytes: crate::core::marketplace::DEFAULT_MAX_ARTIFACT_BYTES,
                    host_api: "v1".to_string(),
                    pins: None,
                    clock: None,
                },
            )
            .ok()
        })
        .map(|c| c.load_installed_plugins())
        .unwrap_or_default();

    let candidates =
        crate::core::optional_capabilities::build_local_signal_candidates(&installed, &signals);
    Some(crate::core::optional_capabilities::evaluate_optional_capabilities(&ctx, &candidates))
}

/// Project committed-tree discovery inside the `decapod.observe.v1` envelope for
/// allowlisted read-only `observe.discover` RPC and loopback HTTP consumers (#2458).
pub fn project_discover(
    repo_root: &Path,
    query: &DiscoverQuery,
) -> Result<DiscoverProjection, DecapodError> {
    validate_requested_schema_version(query.expected_schema_version.as_deref())?;
    resolve_and_validate_backend_profile(repo_root, query.backend_profile.as_deref())?;

    let mut options = DiscoverOptions::default();
    if let Some(ref rev) = query.rev {
        options.rev = rev.clone();
    }
    if let Some(max_files) = query.max_files {
        options.max_files = max_files;
    }
    if let Some(max_bytes) = query.max_content_bytes {
        options.max_content_bytes = max_bytes;
    }

    let (snapshot, discovery) = capture_observation_with(repo_root, |root, _data_root| {
        discover_repository(root, &options)
    })?;

    let endpoint_semantics = build_endpoint_semantics(
        &snapshot,
        "observe.discover",
        "repository_discovery",
        &discovery.anchor.commit_sha,
        "decapod::core::discover",
        AuthorityEvidenceClass::RecordedObservation,
    );
    let total_entries = discovery.bounds.tree_entries_scanned;
    let coverage = build_bounded_coverage(
        &snapshot,
        format!("commit:{}", discovery.anchor.commit_sha),
        total_entries,
        if discovery.bounds.truncated {
            None
        } else {
            Some(total_entries)
        },
        if discovery.bounds.truncated {
            TotalsSemantics::Capped
        } else {
            TotalsSemantics::Exact
        },
        discovery.bounds.truncated,
    );

    Ok(DiscoverProjection {
        schema_version: OBSERVE_SCHEMA_VERSION.to_string(),
        discover_schema_version: DISCOVER_SCHEMA_VERSION.to_string(),
        read_only: true,
        authoritative: false,
        endpoint_semantics,
        coverage,
        snapshot,
        discovery,
    })
}

/// Concise human-readable text rendering for `decapod discover --format text`.
pub fn render_discover_text(report: &DiscoverReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Decapod Repository Discovery ({})\n",
        report.schema_version
    ));
    out.push_str(&format!(
        "  repo_id: {} | commit: {} ({}) | branch: {} | tag: {}\n",
        report.anchor.repo_id,
        report.anchor.commit_sha,
        report.anchor.hash_alg,
        report.anchor.branch.as_deref().unwrap_or("<detached>"),
        report.anchor.tag.as_deref().unwrap_or("<none>"),
    ));
    out.push_str(&format!(
        "  read_only: {} | zero_egress: {} | mutations: {} | scanned_entries: {} | excluded_sensitive: {}\n",
        report.read_only,
        report.zero_egress,
        report.mutations_performed,
        report.bounds.tree_entries_scanned,
        report.bounds.excluded_sensitive_files,
    ));
    out.push_str(&format!(
        "  languages: {} | build_systems: {} | ci_workflows: {} | iac_definitions: {} | db_migrations: {} | api_specs: {} | secret_keys: {} | cbom_algorithms: {}\n",
        report.languages.len(),
        report.build_systems.len(),
        report.ci_workflows.len(),
        report.iac_definitions.len(),
        report.database_migrations.len(),
        report.api_specs.len(),
        report.declared_secret_keys.len(),
        report.cbom_algorithms.len(),
    ));
    out.push_str(&format!("  digest: {}\n", report.discovery_digest));
    out
}

pub(crate) fn run_discover_cli(cli: DiscoverCli) -> Result<(), DecapodError> {
    let target = match cli.path {
        Some(path) => path,
        None => std::env::current_dir().map_err(DecapodError::IoError)?,
    };
    let options = DiscoverOptions {
        rev: cli.rev,
        max_files: cli.max_files,
        max_content_bytes: cli.max_bytes,
        max_content_files: DEFAULT_MAX_CONTENT_FILES,
    };
    let report = discover_repository(&target, &options)?;
    if cli.format == "json" {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|e| DecapodError::ValidationError(format!("JSON encode failed: {e}")))?
        );
    } else {
        print!("{}", render_discover_text(&report));
    }
    Ok(())
}
