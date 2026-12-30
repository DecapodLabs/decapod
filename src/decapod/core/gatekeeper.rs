//! Gatekeeper Safety Gates
//!
//! Provides validation gates for workspace safety:
//! - Path allowlist/blocklist enforcement
//! - Diff size ceiling
//! - Secret scanning
//! - Dangerous pattern detection

use crate::core::detector_qualification::{
    CandidateBinding, ControlRunResult, DetectorEvaluationInput, DetectorEvidenceRecord,
    DetectorExecutionOutcome, QualificationControlReceipt, QualificationKey, ScopeAccounting,
    qualify_or_reuse, sha256_prefixed,
};
use crate::core::error;
use fancy_regex::Regex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const GATEKEEPER_DETECTOR_ID: &str = "gatekeeper.safety";
pub const GATEKEEPER_DETECTOR_VERSION: &str = "1.1.1";

mod runtime_credentials;
mod rust_context;
mod shell_context;
mod source_dependencies;
mod sql_context;
mod text_context;
use rust_context::{PasswordContext, RustContext};

/// Gatekeeper configuration
#[derive(Debug, Clone)]
pub struct GatekeeperConfig {
    /// Maximum allowed diff size in bytes
    pub max_diff_bytes: u64,
    /// Paths that are allowed
    pub allow_paths: Vec<String>,
    /// Paths that are blocked
    pub block_paths: Vec<String>,
    /// Repository-relative paths that require a protected-path finding
    pub protected_paths: Vec<String>,
    /// Enable secret scanning
    pub scan_secrets: bool,
    /// Enable dangerous pattern detection
    pub scan_dangerous_patterns: bool,
}

impl Default for GatekeeperConfig {
    fn default() -> Self {
        Self {
            max_diff_bytes: 10 * 1024 * 1024,   // 10MB default
            allow_paths: vec!["*".to_string()], // Allow all by default
            block_paths: vec![
                ".env".to_string(),
                ".env.*".to_string(),
                "**/secrets/**".to_string(),
                "**/.credentials".to_string(),
            ],
            protected_paths: Vec::new(),
            scan_secrets: true,
            scan_dangerous_patterns: true,
        }
    }
}

/// Gatekeeper check result
#[derive(Debug)]
pub struct GateResult {
    pub passed: bool,
    pub violations: Vec<Violation>,
}

/// Gatekeeper check result paired with candidate-bound qualification and
/// explicit observed-coverage evidence (`#2147`).
#[derive(Debug)]
pub struct QualifiedGateResult {
    pub result: GateResult,
    pub evidence: DetectorEvidenceRecord,
}

/// Individual violation
#[derive(Debug)]
pub struct Violation {
    pub kind: ViolationKind,
    pub path: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationKind {
    PathBlocked,
    DiffTooLarge,
    SecretDetected,
    DangerousPattern,
    ProtectedPath,
}

impl std::fmt::Display for ViolationKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PathBlocked => write!(f, "Path blocked"),
            Self::DiffTooLarge => write!(f, "Diff too large"),
            Self::SecretDetected => write!(f, "Secret detected"),
            Self::DangerousPattern => write!(f, "Dangerous pattern"),
            Self::ProtectedPath => write!(f, "Protected path"),
        }
    }
}

/// Compute a deterministic ruleset digest for the active gatekeeper policy and
/// compiled detector regexes without disclosing sensitive values.
pub fn gatekeeper_ruleset_digest(config: &GatekeeperConfig) -> String {
    let mut payload = format!(
        "version={GATEKEEPER_DETECTOR_VERSION}\nmax_diff_bytes={}\nscan_secrets={}\nscan_dangerous={}\n",
        config.max_diff_bytes, config.scan_secrets, config.scan_dangerous_patterns
    );
    let mut allow = config.allow_paths.clone();
    allow.sort();
    for p in allow {
        payload.push_str("allow=");
        payload.push_str(&p);
        payload.push('\n');
    }
    let mut block = config.block_paths.clone();
    block.sort();
    for p in block {
        payload.push_str("block=");
        payload.push_str(&p);
        payload.push('\n');
    }
    let mut protected = config.protected_paths.clone();
    protected.sort();
    for p in protected {
        payload.push_str("protected=");
        payload.push_str(&p);
        payload.push('\n');
    }
    if config.scan_secrets {
        for pat in secret_patterns() {
            payload.push_str("secret_re=");
            payload.push_str(pat.as_str());
            payload.push('\n');
        }
        payload.push_str(TYPED_PASSWORD_PREFIX);
        payload.push('\n');
        for pat in typed_password_patterns() {
            payload.push_str("typed_pwd_re=");
            payload.push_str(pat.as_str());
            payload.push('\n');
        }
    }
    if config.scan_dangerous_patterns {
        for pat in dangerous_patterns() {
            payload.push_str("danger_re=");
            payload.push_str(pat.as_str());
            payload.push('\n');
        }
    }
    sha256_prefixed(payload.as_bytes())
}

/// Compute a deterministic coverage-mode digest describing which gatekeeper
/// sub-detectors are active.
pub fn gatekeeper_coverage_mode_digest(config: &GatekeeperConfig) -> String {
    let mode = format!(
        "secrets={};dangerous={};block_paths={};protected_paths={}",
        config.scan_secrets,
        config.scan_dangerous_patterns,
        !config.block_paths.is_empty(),
        !config.protected_paths.is_empty(),
    );
    sha256_prefixed(mode.as_bytes())
}

/// Qualify the real gatekeeper traversal and matching path against disposable
/// synthetic known-bad positive controls and a legitimate clean control.
/// Reuses cached qualification when `(detector_id, version, ruleset, coverage_mode,
/// binary_version)` remain identical.
pub fn qualify_gatekeeper_controls(
    config: &GatekeeperConfig,
    cache_path: Option<&Path>,
) -> Result<QualificationControlReceipt, error::DecapodError> {
    let key = QualificationKey::new(
        GATEKEEPER_DETECTOR_ID,
        GATEKEEPER_DETECTOR_VERSION,
        gatekeeper_ruleset_digest(config),
        gatekeeper_coverage_mode_digest(config),
    );
    qualify_or_reuse(cache_path, &key, || run_gatekeeper_control_fixtures(config))
        .map_err(error::DecapodError::ValidationError)
}

fn run_gatekeeper_control_fixtures(config: &GatekeeperConfig) -> Result<ControlRunResult, String> {
    let tmp = tempfile::tempdir().map_err(|e| format!("tempdir failed: {e}"))?;
    let mut pos_paths = Vec::new();
    let mut expected_secret = false;
    let mut expected_dangerous = false;

    if config.scan_secrets {
        expected_secret = true;
        // Assemble synthetic credential shape at runtime so source tree contains
        // no credential-shaped literal.
        let synthetic_line = format!(
            "pub const CONTROL_TOKEN: &str = \"{}{}\";\n",
            "AKIA",
            "0".repeat(16)
        );
        let rel = PathBuf::from("positive_secret_control.rs");
        std::fs::write(tmp.path().join(&rel), synthetic_line)
            .map_err(|e| format!("write secret positive control failed: {e}"))?;
        pos_paths.push(rel);
    }

    if config.scan_dangerous_patterns {
        expected_dangerous = true;
        let synthetic_script = "#!/bin/sh\neval $SYNTH_CONTROL_CMD\n";
        let rel = PathBuf::from("positive_dangerous_control.sh");
        std::fs::write(tmp.path().join(&rel), synthetic_script)
            .map_err(|e| format!("write dangerous positive control failed: {e}"))?;
        pos_paths.push(rel);
    }

    if pos_paths.is_empty() {
        let rel = PathBuf::from(".env");
        std::fs::write(tmp.path().join(&rel), "BENIGN=1\n")
            .map_err(|e| format!("write path positive control failed: {e}"))?;
        pos_paths.push(rel);
    }

    let (pos_violations, pos_scope) = execute_gatekeeper_scan(tmp.path(), &pos_paths, 0, config)
        .map_err(|e| format!("positive control execution failed: {e}"))?;

    let secret_ok = !expected_secret
        || pos_violations
            .iter()
            .any(|v| v.kind == ViolationKind::SecretDetected);
    let dangerous_ok = !expected_dangerous
        || pos_violations
            .iter()
            .any(|v| v.kind == ViolationKind::DangerousPattern);
    let path_ok = (expected_secret || expected_dangerous) || !pos_violations.is_empty();
    let positive_control_detected =
        secret_ok && dangerous_ok && path_ok && !pos_scope.has_incomplete_or_unknown();

    let clean_rel = PathBuf::from("clean_control.rs");
    std::fs::write(
        tmp.path().join(&clean_rel),
        "pub fn clean_control_add(a: u64, b: u64) -> u64 {\n    a.saturating_add(b)\n}\n",
    )
    .map_err(|e| format!("write clean control failed: {e}"))?;
    let (clean_violations, clean_scope) =
        execute_gatekeeper_scan(tmp.path(), &[clean_rel], 0, config)
            .map_err(|e| format!("clean control execution failed: {e}"))?;
    let clean_control_clean =
        clean_violations.is_empty() && !clean_scope.has_incomplete_or_unknown();

    Ok(ControlRunResult {
        positive_control_detected,
        clean_control_clean,
        positive_control_observed_units: pos_scope.observed_unit_count,
        clean_control_observed_units: clean_scope.observed_unit_count,
        control_summary: format!(
            "positive_detected={positive_control_detected} (units={}), clean_passed={clean_control_clean} (units={})",
            pos_scope.observed_unit_count, clean_scope.observed_unit_count
        ),
    })
}

/// Run gatekeeper checks with positive/clean control qualification and explicit
/// checked/unchecked/excluded/unknown scope accounting (`#2147`).
pub fn run_gatekeeper_qualified(
    repo_root: &Path,
    paths: &[PathBuf],
    diff_bytes: u64,
    config: &GatekeeperConfig,
    candidate_binding: CandidateBinding,
    cache_path: Option<&Path>,
    interrupted: bool,
) -> Result<QualifiedGateResult, error::DecapodError> {
    let ruleset_digest = gatekeeper_ruleset_digest(config);
    let coverage_mode_digest = gatekeeper_coverage_mode_digest(config);

    if interrupted {
        let mut scope =
            ScopeAccounting::new(format!("gatekeeper_paths:{}", paths.len()), paths.len());
        scope.push_unchecked(
            ".",
            "interrupted_execution",
            "gatekeeper scan was interrupted before completing its declared scope",
        );
        let evidence = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: GATEKEEPER_DETECTOR_ID.to_string(),
            detector_version: GATEKEEPER_DETECTOR_VERSION.to_string(),
            ruleset_digest,
            coverage_mode_digest,
            required: true,
            safety_critical: true,
            candidate_binding,
            qualification: None,
            scope,
            raw_outcome: DetectorExecutionOutcome::Interrupted {
                reason: "gatekeeper scan interrupted before completing declared scope".to_string(),
            },
        });
        return Ok(QualifiedGateResult {
            result: GateResult {
                passed: false,
                violations: Vec::new(),
            },
            evidence,
        });
    }

    let qualification = match qualify_gatekeeper_controls(config, cache_path) {
        Ok(receipt) => Some(receipt),
        Err(err) => {
            let mut scope =
                ScopeAccounting::new(format!("gatekeeper_paths:{}", paths.len()), paths.len());
            scope.push_unknown(
                ".",
                "qualification_error",
                format!("control qualification failed to execute: {err}"),
            );
            let evidence = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: GATEKEEPER_DETECTOR_ID.to_string(),
                detector_version: GATEKEEPER_DETECTOR_VERSION.to_string(),
                ruleset_digest,
                coverage_mode_digest,
                required: true,
                safety_critical: true,
                candidate_binding,
                qualification: None,
                scope,
                raw_outcome: DetectorExecutionOutcome::QualificationFailed {
                    reason: format!("gatekeeper control qualification failed: {err}"),
                },
            });
            return Ok(QualifiedGateResult {
                result: GateResult {
                    passed: false,
                    violations: Vec::new(),
                },
                evidence,
            });
        }
    };

    if !repo_root.exists() || !repo_root.is_dir() {
        let mut scope =
            ScopeAccounting::new(format!("gatekeeper_paths:{}", paths.len()), paths.len());
        scope.push_unchecked(
            ".",
            "misconfigured_root",
            "declared repository root does not exist or is not a directory",
        );
        let evidence = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: GATEKEEPER_DETECTOR_ID.to_string(),
            detector_version: GATEKEEPER_DETECTOR_VERSION.to_string(),
            ruleset_digest,
            coverage_mode_digest,
            required: true,
            safety_critical: true,
            candidate_binding,
            qualification,
            scope,
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        return Ok(QualifiedGateResult {
            result: GateResult {
                passed: false,
                violations: Vec::new(),
            },
            evidence,
        });
    }

    if paths.is_empty() && diff_bytes <= config.max_diff_bytes {
        let mut scope = ScopeAccounting::new("gatekeeper_paths:0", 0);
        scope.genuinely_empty_subject = true;
        scope.empty_subject_reason =
            Some("no staged or declared paths in gatekeeper scan scope".to_string());
        let evidence = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: GATEKEEPER_DETECTOR_ID.to_string(),
            detector_version: GATEKEEPER_DETECTOR_VERSION.to_string(),
            ruleset_digest,
            coverage_mode_digest,
            required: true,
            safety_critical: true,
            candidate_binding,
            qualification,
            scope,
            raw_outcome: DetectorExecutionOutcome::Clean,
        });
        let passed = evidence.permits_clean_readiness;
        return Ok(QualifiedGateResult {
            result: GateResult {
                passed,
                violations: Vec::new(),
            },
            evidence,
        });
    }

    let (violations, scope) = execute_gatekeeper_scan(repo_root, paths, diff_bytes, config)?;
    let raw_outcome = if violations.is_empty() {
        DetectorExecutionOutcome::Clean
    } else {
        let summary = summarize_violations_redacted(&violations);
        DetectorExecutionOutcome::ViolationDetected {
            finding_count: violations.len(),
            summary,
        }
    };

    let evidence = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
        detector_id: GATEKEEPER_DETECTOR_ID.to_string(),
        detector_version: GATEKEEPER_DETECTOR_VERSION.to_string(),
        ruleset_digest,
        coverage_mode_digest,
        required: true,
        safety_critical: true,
        candidate_binding,
        qualification,
        scope,
        raw_outcome,
    });
    let passed = violations.is_empty() && evidence.permits_clean_readiness;
    Ok(QualifiedGateResult {
        result: GateResult { passed, violations },
        evidence,
    })
}

fn summarize_violations_redacted(violations: &[Violation]) -> String {
    let mut secret_count = 0usize;
    let mut dangerous_count = 0usize;
    let mut blocked_count = 0usize;
    let mut protected_count = 0usize;
    let mut diff_count = 0usize;
    for v in violations {
        match v.kind {
            ViolationKind::SecretDetected => secret_count += 1,
            ViolationKind::DangerousPattern => dangerous_count += 1,
            ViolationKind::PathBlocked => blocked_count += 1,
            ViolationKind::ProtectedPath => protected_count += 1,
            ViolationKind::DiffTooLarge => diff_count += 1,
        }
    }
    format!(
        "secrets={secret_count}, dangerous={dangerous_count}, blocked_paths={blocked_count}, protected_paths={protected_count}, diff_limit={diff_count}"
    )
}

fn git_staged_deleted_paths(repo_root: &Path) -> BTreeSet<PathBuf> {
    let Ok(output) = std::process::Command::new("git")
        .args(["diff", "--cached", "--name-only", "--diff-filter=D", "-z"])
        .current_dir(repo_root)
        .output()
    else {
        return BTreeSet::new();
    };
    if !output.status.success() {
        return BTreeSet::new();
    }
    output
        .stdout
        .split(|b| *b == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| PathBuf::from(String::from_utf8_lossy(entry).into_owned()))
        .collect()
}

fn execute_gatekeeper_scan(
    repo_root: &Path,
    paths: &[PathBuf],
    diff_bytes: u64,
    config: &GatekeeperConfig,
) -> Result<(Vec<Violation>, ScopeAccounting), error::DecapodError> {
    // Embedded native source is part of an explicit Rust scan. A missing or
    // dynamically constructed include must never turn that scan into a pass.
    let expanded_paths = source_dependencies::expand(repo_root, paths)?;
    let expanded = expanded_paths.paths.as_slice();
    let mut scope = ScopeAccounting::new(
        format!("gatekeeper_paths:{}", expanded.len()),
        expanded.len(),
    );
    let staged_deleted = git_staged_deleted_paths(repo_root);
    let mut violations = Vec::new();

    // Check diff size
    if diff_bytes > config.max_diff_bytes {
        violations.push(Violation {
            kind: ViolationKind::DiffTooLarge,
            path: PathBuf::from("."),
            line: None,
            message: format!(
                "Diff size {} bytes exceeds limit of {} bytes",
                diff_bytes, config.max_diff_bytes
            ),
        });
    }

    let mut readable_paths = Vec::new();

    // Check paths and classify coverage explicitly (checked vs excluded vs unchecked)
    for path in expanded {
        let path_str = path.to_string_lossy();

        for pattern in &config.protected_paths {
            if glob_match(pattern, &path_str) {
                violations.push(Violation {
                    kind: ViolationKind::ProtectedPath,
                    path: path.clone(),
                    line: None,
                    message: format!("Path is protected by guided init policy: {pattern}"),
                });
            }
        }

        // Check blocklist first
        for pattern in &config.block_paths {
            if glob_match(pattern, &path_str) {
                violations.push(Violation {
                    kind: ViolationKind::PathBlocked,
                    path: path.clone(),
                    line: None,
                    message: format!("Path matches blocked pattern: {pattern}"),
                });
            }
        }

        let full_path = repo_root.join(path);
        if !full_path.exists() {
            if staged_deleted.contains(path) {
                scope.push_excluded(
                    path_str.as_ref(),
                    "deleted_staged_file",
                    "staged deletion verified against path policy; no file bytes remain to scan",
                );
            } else {
                scope.push_unchecked(
                    path_str.as_ref(),
                    "missing_file",
                    "declared path does not exist under repository root",
                );
            }
            continue;
        }
        if !full_path.is_file() {
            scope.push_unchecked(
                path_str.as_ref(),
                "non_file_path",
                "declared path is not a regular file",
            );
            continue;
        }
        match std::fs::read_to_string(&full_path) {
            Ok(content) => {
                scope.observed_unit_count += 1;
                scope.observed_bytes += content.len() as u64;
                readable_paths.push(path.clone());
            }
            Err(_) => {
                scope.push_unchecked(
                    path_str.as_ref(),
                    "unreadable_or_non_utf8",
                    "declared file could not be read as UTF-8 text",
                );
            }
        }
    }

    // If all declared paths were explicitly authorized staged deletions, the
    // content-scan subject is genuinely empty (path policy still ran above).
    if !expanded.is_empty()
        && scope.observed_unit_count == 0
        && !scope.has_incomplete_or_unknown()
        && scope.excluded_units.len() == expanded.len()
    {
        scope.genuinely_empty_subject = true;
        scope.empty_subject_reason = Some(
            "all declared paths are staged deletions verified against path policy".to_string(),
        );
    }

    // Secret scanning
    if config.scan_secrets {
        violations.extend(scan_for_secrets(repo_root, &readable_paths)?);
    }

    // Dangerous pattern detection
    if config.scan_dangerous_patterns {
        let code_extensions = ["rs", "py", "js", "ts", "sh", "bash", "zsh"];
        for path in &readable_paths {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let dockerfile = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "Dockerfile" || name.starts_with("Dockerfile."));
            let full_path = repo_root.join(path);
            let starts_shebang = std::fs::read(&full_path)
                .map(|b| b.starts_with(b"#!"))
                .unwrap_or(false);
            if !code_extensions.contains(&ext)
                && !dockerfile
                && !expanded_paths.included.contains(path)
                && !starts_shebang
            {
                scope.push_excluded(
                    path.to_string_lossy().as_ref(),
                    "non_code_not_executable",
                    "dangerous-pattern scan excluded non-code non-executable file; secret and path checks still applied",
                );
            }
        }
        violations.extend(scan_for_dangerous_patterns(
            repo_root,
            &readable_paths,
            &expanded_paths.included,
        )?);
    }

    Ok((violations, scope))
}

/// Run all gatekeeper checks
pub fn run_gatekeeper(
    repo_root: &Path,
    paths: &[PathBuf],
    diff_bytes: u64,
    config: &GatekeeperConfig,
) -> Result<GateResult, error::DecapodError> {
    let (violations, _scope) = execute_gatekeeper_scan(repo_root, paths, diff_bytes, config)?;
    let passed = violations.is_empty();
    Ok(GateResult { passed, violations })
}

impl GatekeeperConfig {
    pub fn from_repo_config(repo_root: &Path) -> Self {
        let mut config = Self::default();
        let mut paths = Vec::new();
        if let Ok((_main_root, accepted, _unmerged)) =
            crate::core::db_maintenance::resolve_accepted_project_config(repo_root)
        {
            for path in accepted.governance.protected_paths {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        if let Ok(project) = crate::cli::DecapodProjectConfig::load(repo_root) {
            for path in project.governance.protected_paths {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        config.protected_paths = paths;
        config
    }
}

/// Scan files for secrets
fn scan_for_secrets(
    repo_root: &Path,
    paths: &[PathBuf],
) -> Result<Vec<Violation>, error::DecapodError> {
    let patterns = secret_patterns();
    let typed_prefix = Regex::new(TYPED_PASSWORD_PREFIX).unwrap();
    let typed_password_patterns = typed_password_patterns();
    let mut violations = Vec::new();

    for path in paths {
        let full_path = repo_root.join(path);
        if !full_path.exists() || !full_path.is_file() {
            continue;
        }

        let content = match std::fs::read_to_string(&full_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        // Parse at most once, and only if a password-value candidate needs
        // context. Other secret families retain their independent matching.
        let mut context = None;
        let mut offset = 0;
        for (line_num, source_line) in content.split_inclusive('\n').enumerate() {
            let line = source_line.trim_end_matches(['\r', '\n']);
            for pattern in &patterns {
                // Evaluate every occurrence independently: a runtime field
                // cannot suppress a literal credential on the same line.
                let mut unresolved_format = false;
                let mut incomplete_match = false;
                let finding = pattern.captures_iter(line).any(|captures| {
                    let Ok(captures) = captures else {
                        incomplete_match = true;
                        return true;
                    };
                    let Some(value) = captures.name("password_value") else {
                        return true;
                    };
                    let context = context.get_or_insert_with(|| {
                        if path.extension().is_some_and(|ext| ext == "rs") {
                            RustContext::parse_file(repo_root, path, &content)
                        } else {
                            RustContext::default()
                        }
                    });
                    match context.password_value(offset + value.start()..offset + value.end()) {
                        PasswordContext::RuntimeEnvironment => false,
                        PasswordContext::UnresolvedFormat => {
                            unresolved_format = true;
                            true
                        }
                        PasswordContext::LiteralOrUnknown => true,
                    }
                });
                if finding {
                    violations.push(Violation {
                        kind: ViolationKind::SecretDetected,
                        path: path.clone(),
                        line: Some(line_num + 1),
                        message: if incomplete_match {
                            "Secret scan incomplete: pattern evaluation failed; explicit review is required".to_string()
                        } else if unresolved_format {
                            format!("Potential secret detected: {pattern}; format interpolation has unresolved credential provenance")
                        } else {
                            format!("Potential secret detected: {pattern}")
                        },
                    });
                }
            }
            offset += source_line.len();
        }

        // A Rust type annotation separates the binding name from its value,
        // and may span lines. Match these declarations over the complete
        // source without making successful Rust parsing a detection precondition.
        // Provenance can discharge only the exact initializer candidate, just
        // as for the ordinary assignment patterns above.
        // Find declaration prefixes in linear time. Only anchored initializer
        // checks need backtracking, so unrelated text cannot exhaust their budget.
        for binding in typed_prefix.find_iter(&content) {
            let Ok(binding) = binding else {
                violations.push(Violation {
                    kind: ViolationKind::SecretDetected,
                    path: path.clone(),
                    line: None,
                    message: "Secret scan incomplete: typed password prefix evaluation failed; explicit review is required".to_string(),
                });
                break;
            };
            let start = binding.end();
            for pattern in &typed_password_patterns {
                let captures = match pattern.captures(&content[start..]) {
                    Ok(Some(captures)) => captures,
                    Ok(None) => continue,
                    Err(_) => {
                        violations.push(Violation {
                            kind: ViolationKind::SecretDetected,
                            path: path.clone(),
                            line: None,
                            message: "Secret scan incomplete: typed password pattern evaluation failed; explicit review is required".to_string(),
                        });
                        break;
                    }
                };
                let Some(value) = captures.name("password_value") else {
                    continue;
                };
                let context = context.get_or_insert_with(|| {
                    if path.extension().is_some_and(|ext| ext == "rs") {
                        RustContext::parse_file(repo_root, path, &content)
                    } else {
                        RustContext::default()
                    }
                });
                if context.password_value(start + value.start()..start + value.end())
                    == PasswordContext::RuntimeEnvironment
                {
                    continue;
                }
                violations.push(Violation {
                    kind: ViolationKind::SecretDetected,
                    path: path.clone(),
                    line: Some(
                        content[..start + value.start()]
                            .bytes()
                            .filter(|byte| *byte == b'\n')
                            .count()
                            + 1,
                    ),
                    message: format!(
                        "Potential secret detected in typed Rust password binding: {pattern}"
                    ),
                });
            }
        }
    }

    Ok(violations)
}

/// Scan files for dangerous patterns
fn scan_for_dangerous_patterns(
    repo_root: &Path,
    paths: &[PathBuf],
    included: &std::collections::BTreeSet<PathBuf>,
) -> Result<Vec<Violation>, error::DecapodError> {
    let patterns = dangerous_patterns();
    let mut violations = Vec::new();

    // Only scan code files
    let code_extensions = ["rs", "py", "js", "ts", "sh", "bash", "zsh"];

    for path in paths {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let dockerfile = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "Dockerfile" || name.starts_with("Dockerfile."));
        let full_path = repo_root.join(path);
        if !full_path.exists() || !full_path.is_file() {
            continue;
        }

        let content = match std::fs::read_to_string(&full_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        // A dependency is source regardless of its suffix. Extensionless
        // shebang files are executable inputs too. Only a recognized native
        // grammar may discharge a match; other included text is scanned raw.
        if !code_extensions.contains(&ext)
            && !dockerfile
            && !included.contains(path)
            && !content.starts_with("#!")
        {
            continue;
        }

        let sql = if ext == "rs" {
            sql_context::SqlContext::parse_file(repo_root, path, &content)
        } else {
            sql_context::SqlContext::default()
        };
        let shell = shell_context::ShellContext::parse(path, &content);
        let inert_text = if ext == "rs" {
            text_context::ranges(repo_root, path, &content)
        } else {
            Vec::new()
        };
        let rust_execution = if ext == "rs" {
            rust_context::shell_execution_boundaries(&content)
        } else {
            Vec::new()
        };
        for boundary in shell.execution_boundaries().iter().chain(&rust_execution) {
            violations.push(Violation {
                kind: ViolationKind::DangerousPattern,
                path: path.clone(),
                line: content
                    .get(..boundary.start)
                    .map(|prefix| prefix.bytes().filter(|byte| *byte == b'\n').count() + 1),
                message: "Shell or unresolved interpreter boundary requires explicit review"
                    .to_string(),
            });
        }
        let mut offset = 0;
        for (line_num, source_line) in content.split_inclusive('\n').enumerate() {
            let line = source_line.trim_end_matches(['\r', '\n']);
            for pattern in &patterns {
                let finding = pattern.find_iter(line).any(|matched| {
                    let Ok(matched) = matched else { return true };
                    let source = offset + matched.start()..offset + matched.end();
                    !sql.is_safe(source.clone())
                        && !shell.is_safe(source.clone())
                        && !inert_text.iter().any(|literal| {
                            literal.start <= source.start && source.end <= literal.end
                        })
                });
                if finding {
                    violations.push(Violation {
                        kind: ViolationKind::DangerousPattern,
                        path: path.clone(),
                        line: Some(line_num + 1),
                        message: format!("Dangerous pattern detected: {pattern}"),
                    });
                }
            }
            offset += source_line.len();
        }
    }

    Ok(violations)
}

/// Secret detection patterns
pub(crate) fn contains_secret_material(text: &str) -> bool {
    secret_patterns()
        .iter()
        .any(|pattern| pattern.is_match(text).unwrap_or(true))
}

fn secret_patterns() -> Vec<Regex> {
    vec![
        // AWS Access Key ID
        Regex::new(r#"(?i)(A3T[A-Z0-9]|AKIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA|ASIA)[0-9A-Z]{16}"#).unwrap(),
        // AWS Secret Access Key
        Regex::new(r#"(?i)aws(.{0,20})?['"][0-9a-zA-Z/+=]{40}['"]"#).unwrap(),
        // Generic API key patterns
        Regex::new(r#"(?i)(api[_-]?key|apikey|api_secret|secret[_-]?key)['"]?\s*[:=]\s*['"]?[a-zA-Z0-9_\-]{20,}['"]?"#).unwrap(),
        // Bearer values start an authentication scheme, rather than appearing
        // as an arbitrary word inside prose. Preserve header/assignment,
        // quoted value, and standalone/comment forms, including short values.
        // Do not infer safety from a token's spelling, entropy, or file path.
        Regex::new(r#"(?i)(?:[:=]\s*["'`]?\s*|["'`]\s*|(?://[/!]?|/\*+)\s*|^\s*(?:[#*]\s*)?)bearer[ \t]+[a-zA-Z0-9_~+./-]+=*"#).unwrap(),
        // GitHub tokens
        Regex::new(r#"(ghp|gho|ghu|ghs|ghr)_[a-zA-Z0-9_]{36,255}"#).unwrap(),
        // A balanced quoted password is explicit credential syntax even if
        // its value is one character. Escapes cannot terminate the value and
        // hide a second same-line credential; genuinely empty values do not
        // establish a credential. Keep the broader legacy unquoted detector.
        Regex::new(r#"(?i)(?:password|passwd|pwd)(?:\\?['"])?\s*[:=]\s*(?P<password_quote>\\?['"])(?P<password_value>(?:(?!\k<password_quote>)(?:\\[^\r\n]|[^\\\r\n]))+)\k<password_quote>"#).unwrap(),
        // Unquoted equal-sign assignments are explicit value syntax too.
        // Keep comparisons/arrows and empty/quoted values out of this branch;
        // Rust type annotations use a colon and are not shortened by this rule.
        Regex::new(r#"(?i)(?:password|passwd|pwd)\s*=(?!=|>)\s*(?!\\?['"])(?P<password_value>[^\s'";,]+)"#).unwrap(),
        // Generic secrets
        Regex::new(r#"(?i)(password|passwd|pwd)['"]?\s*[:=]\s*['"]?(?P<password_value>[^\s'"]{8,})['"]?"#).unwrap(),
        // Private keys
        Regex::new(r#"-----BEGIN (RSA |DSA |EC |OPENSSH )?PRIVATE KEY-----"#).unwrap(),
        // Connection strings
        Regex::new(r#"(?i)(postgres|mysql|mongodb|redis)://[^\s'"]+:[^\s'"]+@[^\s'"]+"#).unwrap(),
    ]
}

/// Additive detection of explicit Rust bindings, including newline-separated
/// type annotations. Do not consume another statement or a braced type body;
/// the Rust parser independently establishes runtime value provenance.
// A Unicode word boundary forces fancy-regex to backtrack across the
// entire file. Consume the preceding delimiter instead, leaving the
// colon for the anchored check so adjacent candidates remain visible.
const TYPED_PASSWORD_PREFIX: &str = r"(?i)(?:^|\W)(?:let\s+(?:ref\s+)?(?:mut\s+)?|const\s+|static\s+(?:mut\s+)?)(?:r#)?(?:password|passwd|pwd)";

fn typed_password_patterns() -> Vec<Regex> {
    // An array's length separator is not a statement separator. Recognize
    // simple arrays/slices as a balanced unit, with a literal or named length,
    // rather than allowing arbitrary semicolons in the annotation.
    let annotation = r"(?:[^\[\]=;{}]|\[[^\[\]=;{}]+(?:;\s*[A-Za-z0-9_:]+\s*)?\])+?";
    let binding = format!(r"(?i)\s*:\s*{annotation}\s*=(?!=|>)\s*");
    // Even with an anchor, a failed search in fancy-regex 0.13 retries
    // at every byte. A greedy optional match stops at offset zero on a
    // miss, leaving password_value unset. Evaluation errors still fail.
    vec![
        Regex::new(&format!(
            r#"\A(?:{binding}(?P<password_quote>\\?['"])(?P<password_value>(?:(?!\k<password_quote>)(?:\\[\s\S]|[^\\]))+)\k<password_quote>)?"#
        )).unwrap(),
        Regex::new(&format!(
            r#"\A(?:{binding}(?!\\?['"])(?P<password_value>[^\s'";,]+))?"#
        )).unwrap(),
    ]
}

/// Dangerous code patterns
fn dangerous_patterns() -> Vec<Regex> {
    vec![
        // eval in shell
        Regex::new(r#"\beval\s+\$"#).unwrap(),
        // exec in Python
        Regex::new(r#"\bexec\s*\("#).unwrap(),
        // subprocess shell=True
        Regex::new(r#"subprocess\.[a-z]+\([^)]*shell\s*=\s*True"#).unwrap(),
        // Command injection patterns
        Regex::new(r#"\$\{[^}]+\}|\$\([^)]+\)"#).unwrap(),
        // Unquoted variables in shell commands (best effort)
        Regex::new(r#"\$\w+[^\s"']"#).unwrap(),
    ]
}

/// Simple glob match implementation
fn glob_match(pattern: &str, text: &str) -> bool {
    // Handle ** wildcard
    if pattern.contains("**") {
        let parts: Vec<&str> = pattern.split("**").collect();
        if parts.len() == 2 {
            let prefix = parts[0];
            let suffix = parts[1];
            return (suffix.is_empty() || text.ends_with(suffix))
                && (prefix.is_empty() || text.starts_with(prefix));
        }
    }

    // Handle * wildcard (single level)
    if pattern.contains('*') && !pattern.contains("**") {
        let parts: Vec<&str> = pattern.split('*').collect();
        if parts.len() == 2 {
            let prefix = parts[0];
            let suffix = parts[1];
            return text.starts_with(prefix) && text.ends_with(suffix);
        }
    }

    // Exact match
    pattern == text
}
#[cfg(test)]
#[path = "../../../tests/unit/core/gatekeeper_tests.rs"]
mod tests;
