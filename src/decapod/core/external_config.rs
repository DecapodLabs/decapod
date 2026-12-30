//! Declared external TOML configuration resolution without governance authority (#2602).
//!
//! Repositories may declare instance-owned external TOML configuration files in
//! `.decapod/config.toml` under `[[external_configs]]`. Decapod resolves, validates,
//! and exposes provenance and namespaced application settings while guaranteeing:
//! - External files NEVER grant governance privileges, alter custody, weaken
//!   `protected_paths`, or redefine their own source.
//! - Traversal, symlink escapes, cycles/redirects, corrupt TOML, and collisions fail closed.
//! - Missing optional files are cleanly distinguished from corrupt files and missing required files.
//! - Provenance views never leak raw values in logs or proofs.

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

pub const EXTERNAL_CONFIG_SCHEMA_VERSION: &str = "decapod.external-config.v1";

const RESERVED_NAMESPACES: &[&str] = &[
    "decapod",
    "governance",
    "security",
    "custody",
    "proof",
    "rbac",
    "init",
    "repo",
    "upgrade",
    "external_configs",
    "tracker",
    "workspace",
    "laya",
    "supply_chain",
    "delivery",
    "maintenance",
    "agent_maintenance",
    "context",
];

const FORBIDDEN_AUTHORITY_KEYS: &[&str] = &[
    "decapod",
    "governance",
    "security",
    "custody",
    "proof",
    "rbac",
    "external_configs",
    "protected_paths",
    "upgrade",
    "approval_categories",
    "validation_bypass_roles",
    "main_merge",
    "standing_pr_merge",
    "require_human_pr_review",
    "skip_validation",
    "container_workspaces",
    "isolation",
];

const FORBIDDEN_REDIRECT_KEYS: &[&str] = &[
    "$include",
    "include",
    "includes",
    "extends",
    "source_config",
    "config_path",
    "external_configs",
];

fn default_external_config_precedence() -> u32 {
    100
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConfigPresence {
    #[default]
    Optional,
    Required,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConfigFieldType {
    String,
    Integer,
    Boolean,
    StringList,
    Table,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExternalConfigFieldSpec {
    #[serde(rename = "type")]
    pub field_type: ExternalConfigFieldType,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_values: Vec<String>,
    #[serde(default)]
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExternalConfigDeclaration {
    pub namespace: String,
    pub path: String,
    #[serde(default)]
    pub presence: ExternalConfigPresence,
    #[serde(default = "default_external_config_precedence")]
    pub precedence: u32,
    #[serde(default = "default_true")]
    pub protect_on_upgrade: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, ExternalConfigFieldSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConfigStatus {
    Present,
    MissingOptional,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalConfigEntryReport {
    pub namespace: String,
    pub path: String,
    pub presence: ExternalConfigPresence,
    pub precedence: u32,
    pub protect_on_upgrade: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub authority: String,
    pub governed_by: String,
    pub status: ExternalConfigStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub key_count: usize,
    pub keys: Vec<String>,
    pub redacted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalConfigReport {
    pub schema_version: String,
    pub source_rev: String,
    pub authority_boundary: String,
    pub include_values: bool,
    pub entries: Vec<ExternalConfigEntryReport>,
}

#[derive(Debug, Clone, Default)]
pub struct ExternalConfigQuery {
    pub namespace: Option<String>,
    pub include_values: bool,
    pub redact_sensitive: bool,
    pub rev: Option<String>,
}

/// Canonicalize and validate an instance-owned repository-relative path.
/// Rejects empty paths, NUL bytes, absolute paths, traversal (`..`), `.git`, and `.decapod`.
pub fn canonical_instance_owned_path(raw: &str) -> Result<String, DecapodError> {
    if raw.contains('\0') {
        return Err(DecapodError::ValidationError(
            "EXTERNAL_CONFIG_UNSAFE_PATH: path must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(DecapodError::ValidationError(
            "EXTERNAL_CONFIG_UNSAFE_PATH: path must not be empty".to_string(),
        ));
    }
    if trimmed.contains('\\') {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_UNSAFE_PATH: path must use forward slashes: {raw}"
        )));
    }
    let canonical = crate::cli::canonical_repo_relative_path(trimmed)
        .map_err(|e| DecapodError::ValidationError(format!("EXTERNAL_CONFIG_UNSAFE_PATH: {e}")))?;
    let first = canonical.split('/').next().unwrap_or("");
    if first == ".git" || first == ".decapod" {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_UNSAFE_PATH: instance-owned path cannot target '{first}': {canonical}"
        )));
    }
    Ok(canonical)
}

/// Validate a namespace identifier for an external configuration declaration.
pub fn validate_namespace(ns: &str) -> Result<String, DecapodError> {
    let trimmed = ns.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_INVALID_NAMESPACE: namespace must be 1..=64 chars: '{ns}'"
        )));
    }
    let bytes = trimmed.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_INVALID_NAMESPACE: namespace must start with [a-z0-9]: '{trimmed}'"
        )));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_INVALID_NAMESPACE: namespace may only contain [a-z0-9_-]: '{trimmed}'"
        )));
    }
    if RESERVED_NAMESPACES.contains(&trimmed) {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_RESERVED_NAMESPACE: namespace '{trimmed}' is reserved for Decapod kernel governance"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validate all `[[external_configs]]` declarations in `.decapod/config.toml`.
pub fn validate_declarations(
    declarations: &[ExternalConfigDeclaration],
) -> Result<Vec<ExternalConfigDeclaration>, DecapodError> {
    let mut seen_namespaces = BTreeSet::new();
    let mut seen_paths = BTreeSet::new();
    let mut normalized = Vec::with_capacity(declarations.len());

    for decl in declarations {
        let ns = validate_namespace(&decl.namespace)?;
        let path = canonical_instance_owned_path(&decl.path)?;
        if !seen_namespaces.insert(ns.clone()) {
            return Err(DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_COLLISION: duplicate external config namespace '{ns}'"
            )));
        }
        if !seen_paths.insert(path.clone()) {
            return Err(DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_COLLISION: duplicate external config path '{path}'"
            )));
        }
        for (field_key, spec) in &decl.fields {
            if field_key.trim().is_empty() || field_key.contains('\0') {
                return Err(DecapodError::ValidationError(format!(
                    "EXTERNAL_CONFIG_INVALID_FIELD_SPEC: empty or invalid field key in namespace '{ns}'"
                )));
            }
            if let (Some(min), Some(max)) = (spec.min, spec.max)
                && min > max
            {
                return Err(DecapodError::ValidationError(format!(
                    "EXTERNAL_CONFIG_INVALID_FIELD_SPEC: field '{field_key}' has min ({min}) > max ({max})"
                )));
            }
        }
        let mut copy = decl.clone();
        copy.namespace = ns;
        copy.path = path;
        normalized.push(copy);
    }

    normalized.sort_by(|a, b| {
        a.precedence
            .cmp(&b.precedence)
            .then_with(|| a.namespace.cmp(&b.namespace))
    });
    Ok(normalized)
}

fn load_config_at_rev(
    repo_root: &Path,
    rev: &str,
) -> Result<crate::cli::DecapodProjectConfig, DecapodError> {
    let spec = format!("{rev}:.decapod/config.toml");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["show", &spec])
        .output()
        .map_err(DecapodError::IoError)?;
    if !out.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_SOURCE_UNAVAILABLE: could not read .decapod/config.toml at revision '{rev}'"
        )));
    }
    let content = String::from_utf8(out.stdout).map_err(|e| {
        DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_SOURCE_INVALID: non-UTF8 .decapod/config.toml at '{rev}': {e}"
        ))
    })?;
    crate::cli::DecapodProjectConfig::parse(&content)
}

fn read_working_tree_file_safely(
    repo_root: &Path,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, DecapodError> {
    let mut cur = repo_root.to_path_buf();
    let components: Vec<&str> = rel_path.split('/').collect();
    for (idx, comp) in components.iter().enumerate() {
        cur.push(comp);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_SYMLINK_ESCAPE: symlink forbidden at '{}'",
                        rel_path
                    )));
                }
                let is_last = idx + 1 == components.len();
                if is_last {
                    if !meta.file_type().is_file() {
                        return Err(DecapodError::ValidationError(format!(
                            "EXTERNAL_CONFIG_NOT_A_FILE: declared path '{}' is not a regular file",
                            rel_path
                        )));
                    }
                } else if !meta.file_type().is_dir() {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_NOT_A_FILE: parent component '{}' in '{}' is not a directory",
                        comp, rel_path
                    )));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(e) => return Err(DecapodError::IoError(e)),
        }
    }
    let bytes = std::fs::read(&cur).map_err(DecapodError::IoError)?;
    Ok(Some(bytes))
}

fn read_git_rev_file_safely(
    repo_root: &Path,
    rev: &str,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, DecapodError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["ls-tree", "-z", rev, "--", rel_path])
        .output()
        .map_err(DecapodError::IoError)?;
    if !out.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_GIT_ERROR: failed to inspect '{rel_path}' at revision '{rev}'"
        )));
    }
    if out.stdout.is_empty() {
        return Ok(None);
    }
    let entry = out.stdout.split(|b| *b == 0).next().unwrap_or(&[]);
    let header_end = entry
        .iter()
        .position(|b| *b == b'\t')
        .unwrap_or(entry.len());
    let header = std::str::from_utf8(&entry[..header_end]).map_err(|_| {
        DecapodError::ValidationError("EXTERNAL_CONFIG_GIT_ERROR: non-UTF8 ls-tree output".into())
    })?;
    let mut parts = header.split_whitespace();
    let mode = parts.next().unwrap_or("");
    let obj_type = parts.next().unwrap_or("");
    let oid = parts.next().unwrap_or("");
    if mode == "120000" {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_SYMLINK_ESCAPE: symlink forbidden at '{rev}:{rel_path}'"
        )));
    }
    if obj_type != "blob" || (mode != "100644" && mode != "100755") {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_NOT_A_FILE: '{rev}:{rel_path}' has mode '{mode}' and type '{obj_type}', expected regular file blob"
        )));
    }
    let blob = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["cat-file", "blob", oid])
        .output()
        .map_err(DecapodError::IoError)?;
    if !blob.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_GIT_ERROR: failed to read blob '{oid}' for '{rev}:{rel_path}'"
        )));
    }
    Ok(Some(blob.stdout))
}

fn check_no_forbidden_keys(
    table: &toml::map::Map<String, toml::Value>,
    depth: usize,
    rel_path: &str,
) -> Result<(), DecapodError> {
    if depth > 16 {
        return Err(DecapodError::ValidationError(format!(
            "EXTERNAL_CONFIG_CYCLE_OR_REDIRECT_DENIED: nesting depth exceeded in '{rel_path}'"
        )));
    }
    for (k, v) in table {
        let lower = k.to_ascii_lowercase();
        if depth == 0 && FORBIDDEN_AUTHORITY_KEYS.contains(&lower.as_str()) {
            return Err(DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_AUTHORITY_DENIED: external config '{rel_path}' cannot declare governance/kernel key '{k}'"
            )));
        }
        if FORBIDDEN_REDIRECT_KEYS.contains(&lower.as_str()) {
            return Err(DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_CYCLE_OR_REDIRECT_DENIED: external config '{rel_path}' cannot use redirect/include key '{k}'"
            )));
        }
        if let toml::Value::Table(sub) = v {
            check_no_forbidden_keys(sub, depth + 1, rel_path)?;
        }
    }
    Ok(())
}

fn lookup_dotted<'a>(
    table: &'a toml::map::Map<String, toml::Value>,
    dotted: &str,
) -> Option<&'a toml::Value> {
    let mut parts = dotted.split('.');
    let first = parts.next()?;
    let mut cur = table.get(first)?;
    for part in parts {
        cur = cur.as_table()?.get(part)?;
    }
    Some(cur)
}

fn validate_typed_fields(
    table: &toml::map::Map<String, toml::Value>,
    decl: &ExternalConfigDeclaration,
) -> Result<(), DecapodError> {
    for (field_key, spec) in &decl.fields {
        let Some(val) = lookup_dotted(table, field_key) else {
            if spec.required {
                return Err(DecapodError::ValidationError(format!(
                    "EXTERNAL_CONFIG_FIELD_MISSING: required field '{field_key}' missing in '{}'",
                    decl.path
                )));
            }
            continue;
        };
        match spec.field_type {
            ExternalConfigFieldType::String => {
                let s = val.as_str().ok_or_else(|| {
                    DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must be a string",
                        decl.path
                    ))
                })?;
                if !spec.allowed_values.is_empty() && !spec.allowed_values.iter().any(|a| a == s) {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_VALUE: field '{field_key}' in '{}' must be one of {:?}",
                        decl.path, spec.allowed_values
                    )));
                }
            }
            ExternalConfigFieldType::Integer => {
                let n = val.as_integer().ok_or_else(|| {
                    DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must be an integer",
                        decl.path
                    ))
                })?;
                if let Some(min) = spec.min
                    && n < min
                {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_RANGE: field '{field_key}' in '{}' must be >= {min}",
                        decl.path
                    )));
                }
                if let Some(max) = spec.max
                    && n > max
                {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_RANGE: field '{field_key}' in '{}' must be <= {max}",
                        decl.path
                    )));
                }
            }
            ExternalConfigFieldType::Boolean => {
                if !val.is_bool() {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must be a boolean",
                        decl.path
                    )));
                }
            }
            ExternalConfigFieldType::StringList => {
                let arr = val.as_array().ok_or_else(|| {
                    DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must be a list of strings",
                        decl.path
                    ))
                })?;
                if !arr.iter().all(|item| item.is_str()) {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must contain only strings",
                        decl.path
                    )));
                }
            }
            ExternalConfigFieldType::Table => {
                if !val.is_table() {
                    return Err(DecapodError::ValidationError(format!(
                        "EXTERNAL_CONFIG_FIELD_TYPE: field '{field_key}' in '{}' must be a table",
                        decl.path
                    )));
                }
            }
        }
    }
    Ok(())
}

fn redact_sensitive_json(
    value: &mut serde_json::Value,
    fields: &BTreeMap<String, ExternalConfigFieldSpec>,
) {
    for (field_key, spec) in fields {
        if !spec.sensitive {
            continue;
        }
        let parts: Vec<&str> = field_key.split('.').collect();
        let mut cur = &mut *value;
        let mut found = true;
        for (i, part) in parts.iter().enumerate() {
            if i + 1 == parts.len() {
                if let Some(obj) = cur.as_object_mut()
                    && obj.contains_key(*part)
                {
                    obj.insert((*part).to_string(), serde_json::json!("[REDACTED]"));
                }
            } else if let Some(next) = cur.as_object_mut().and_then(|o| o.get_mut(*part)) {
                cur = next;
            } else {
                found = false;
                break;
            }
        }
        let _ = found;
    }
}

/// Resolve declared external TOML configurations from `.decapod/config.toml`.
///
/// When `query.rev` is `None`, reads accepted local policy (falling back to working-tree
/// `.decapod/config.toml` if no accepted base exists) and reads external files from the working tree.
/// When `query.rev` is `Some(rev)`, reads both `.decapod/config.toml` and external files from `rev`.
pub fn resolve_external_configs(
    repo_root: &Path,
    query: &ExternalConfigQuery,
) -> Result<ExternalConfigReport, DecapodError> {
    let (cfg, source_rev) = if let Some(rev) = query.rev.as_deref() {
        (load_config_at_rev(repo_root, rev)?, rev.to_string())
    } else {
        match crate::core::db_maintenance::resolve_accepted_project_config(repo_root) {
            Ok((_main_root, accepted_cfg, _unmerged)) => {
                (accepted_cfg, "accepted_base".to_string())
            }
            Err(_) => {
                let wt_cfg = crate::cli::DecapodProjectConfig::load(repo_root)?;
                (wt_cfg, "working_tree".to_string())
            }
        }
    };

    let declarations = validate_declarations(&cfg.external_configs)?;
    if let Some(target_ns) = query.namespace.as_deref() {
        let valid_ns = validate_namespace(target_ns)?;
        if !declarations.iter().any(|d| d.namespace == valid_ns) {
            return Err(DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_UNKNOWN_NAMESPACE: namespace '{valid_ns}' is not declared in .decapod/config.toml"
            )));
        }
    }

    let mut entries = Vec::new();
    for decl in declarations {
        if let Some(target_ns) = query.namespace.as_deref()
            && decl.namespace != target_ns.trim()
        {
            continue;
        }

        let maybe_bytes = if let Some(rev) = query.rev.as_deref() {
            read_git_rev_file_safely(repo_root, rev, &decl.path)?
        } else {
            read_working_tree_file_safely(repo_root, &decl.path)?
        };

        let Some(bytes) = maybe_bytes else {
            if decl.presence == ExternalConfigPresence::Required {
                return Err(DecapodError::ValidationError(format!(
                    "EXTERNAL_CONFIG_MISSING_REQUIRED: required external config '{}' (namespace '{}') is missing",
                    decl.path, decl.namespace
                )));
            }
            entries.push(ExternalConfigEntryReport {
                namespace: decl.namespace,
                path: decl.path,
                presence: decl.presence,
                precedence: decl.precedence,
                protect_on_upgrade: decl.protect_on_upgrade,
                description: decl.description,
                authority: "application_only".to_string(),
                governed_by: ".decapod/config.toml".to_string(),
                status: ExternalConfigStatus::MissingOptional,
                sha256: None,
                key_count: 0,
                keys: Vec::new(),
                redacted: !query.include_values || query.redact_sensitive,
                values: None,
            });
            continue;
        };

        let raw = String::from_utf8(bytes.clone()).map_err(|e| {
            DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_INVALID_TOML: '{}' is not valid UTF-8: {e}",
                decl.path
            ))
        })?;
        let parsed: toml::Table = toml::from_str(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "EXTERNAL_CONFIG_INVALID_TOML: failed to parse '{}': {e}",
                decl.path
            ))
        })?;
        check_no_forbidden_keys(&parsed, 0, &decl.path)?;
        validate_typed_fields(&parsed, &decl)?;

        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha256 = format!("sha256:{:x}", hasher.finalize());

        let mut keys: Vec<String> = parsed.keys().cloned().collect();
        keys.sort();
        let key_count = keys.len();

        let values = if query.include_values {
            let mut json_val = serde_json::to_value(&parsed).map_err(|e| {
                DecapodError::ValidationError(format!(
                    "EXTERNAL_CONFIG_SERIALIZE_ERROR: failed to convert '{}' to JSON: {e}",
                    decl.path
                ))
            })?;
            if query.redact_sensitive {
                redact_sensitive_json(&mut json_val, &decl.fields);
            }
            Some(json_val)
        } else {
            None
        };

        entries.push(ExternalConfigEntryReport {
            namespace: decl.namespace,
            path: decl.path,
            presence: decl.presence,
            precedence: decl.precedence,
            protect_on_upgrade: decl.protect_on_upgrade,
            description: decl.description,
            authority: "application_only".to_string(),
            governed_by: ".decapod/config.toml".to_string(),
            status: ExternalConfigStatus::Present,
            sha256: Some(sha256),
            key_count,
            keys,
            redacted: !query.include_values || query.redact_sensitive,
            values,
        });
    }

    Ok(ExternalConfigReport {
        schema_version: EXTERNAL_CONFIG_SCHEMA_VERSION.to_string(),
        source_rev,
        authority_boundary: "application_only_no_governance_authority".to_string(),
        include_values: query.include_values,
        entries,
    })
}

pub fn render_external_config_human(report: &ExternalConfigReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "External Configs ({}, source={})\n",
        report.schema_version, report.source_rev
    ));
    out.push_str(&format!(
        "Authority boundary: {}\n",
        report.authority_boundary
    ));
    if report.entries.is_empty() {
        out.push_str("  (none declared)\n");
        return out;
    }
    for entry in &report.entries {
        out.push_str(&format!(
            "- [{}] {} (status={:?}, presence={:?}, protect_on_upgrade={}, keys={})\n",
            entry.namespace,
            entry.path,
            entry.status,
            entry.presence,
            entry.protect_on_upgrade,
            entry.key_count
        ));
    }
    out
}
