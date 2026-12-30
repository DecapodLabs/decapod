//! Bounded fail-fast local preflight before remote source-CI push (#2848).
//!
//! Runs deterministic local structural governance checks (matching
//! `assets/tools/source_ci/pre-build-validate.sh`) and `cargo fmt --all -- --check`
//! (when Rust sources changed and `cargo` + `rustfmt` are available locally) before
//! candidate commits are pushed to trigger remote CI workflows.
//!
//! **Security invariant:** This module is strictly fail-fast. Passing local
//! preflight NEVER produces readiness evidence, NEVER sets `ready = true` or
//! `publication_ready = true`, and NEVER substitutes for remote source-CI proof.

use super::super::bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination};
use super::super::error::DecapodError;
use super::{Blocker, CurrentProject, GOVERNANCE, Options, RuntimeBudget, git};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub(crate) const LOCAL_PREFLIGHT_GOVERNANCE_FAILED: &str = "LOCAL_PREFLIGHT_GOVERNANCE_FAILED";
pub(crate) const LOCAL_PREFLIGHT_FMT_FAILED: &str = "LOCAL_PREFLIGHT_FMT_FAILED";

const LOCAL_FMT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_FMT_PREVIEW_LINES: usize = 8;
const MAX_FMT_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Verify `.decapod/governance.json` structural sections required by remote
/// `assets/tools/source_ci/pre-build-validate.sh`:
/// - valid JSON object
/// - top-level `"claims"` object
/// - `"sections.plan"` object
/// - `"sections.trajectory"` object
pub(crate) fn verify_governance_document_bytes(bytes: &[u8]) -> Option<Blocker> {
    let parsed: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => {
            return Some(Blocker::new(
                LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
                format!(
                    "{GOVERNANCE} is not valid JSON ({error}). Repair governance state via Decapod CLI (`decapod govern artifacts claim ...`, `decapod govern plan approve`), checkpoint, commit, and rerun `decapod validate`."
                ),
            ));
        }
    };
    let Some(root) = parsed.as_object() else {
        return Some(Blocker::new(
            LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
            format!(
                "{GOVERNANCE} root must be a JSON object. Repair governance state via Decapod CLI, checkpoint, commit, and rerun `decapod validate`."
            ),
        ));
    };

    let mut missing = Vec::new();
    let mut recovery = Vec::new();

    if !root.get("claims").is_some_and(serde_json::Value::is_object) {
        missing.push("claims");
        recovery.push(
            "`decapod govern artifacts claim --id <claim-id> --statement \"...\" --falsifier \"...\" --status open --proof-ref <path>`",
        );
    }
    let sections = root.get("sections").and_then(serde_json::Value::as_object);
    if !sections.is_some_and(|s| s.get("plan").is_some_and(serde_json::Value::is_object)) {
        missing.push("sections.plan");
        recovery.push("`decapod govern plan approve`");
    }
    if !sections.is_some_and(|s| {
        s.get("trajectory")
            .is_some_and(serde_json::Value::is_object)
    }) {
        missing.push("sections.trajectory");
        recovery.push("`decapod govern trajectory init ...`");
    }

    if !missing.is_empty() {
        return Some(Blocker::new(
            LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
            format!(
                "{GOVERNANCE} is missing required structural section(s): {}. Run {}, checkpoint (`decapod govern artifacts checkpoint`), commit, and rerun `decapod validate`.",
                missing.join(", "),
                recovery.join(" / "),
            ),
        ));
    }
    None
}

/// Verify `.decapod/governance.json` on disk for fast CLI structural preflight.
pub(crate) fn verify_governance_document_file(repo_root: &Path) -> Result<(), DecapodError> {
    let path = repo_root.join(GOVERNANCE);
    let bytes = fs::read(&path).map_err(|_| {
        DecapodError::ValidationError(format!(
            "{LOCAL_PREFLIGHT_GOVERNANCE_FAILED}: {GOVERNANCE} is missing. Run `decapod govern plan approve` and `decapod govern artifacts claim --id <claim-id> --statement \"...\" --falsifier \"...\" --status open --proof-ref <path>`, checkpoint, commit, and rerun `decapod validate`."
        ))
    })?;
    if let Some(blocker) = verify_governance_document_bytes(&bytes) {
        return Err(DecapodError::ValidationError(format!(
            "{}: {}",
            blocker.code, blocker.detail
        )));
    }
    Ok(())
}

fn has_changed_rust_sources(changed_paths: &BTreeSet<String>) -> bool {
    changed_paths.iter().any(|path| path.ends_with(".rs"))
}

fn is_rustfmt_unavailable(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("no such command: `fmt`")
        || lower.contains("no such subcommand: `fmt`")
        || lower.contains("component 'rustfmt'")
        || lower.contains("rustfmt' is not installed")
        || lower.contains("not installed for the toolchain")
}

fn summarize_fmt_diff(stdout: &str, stderr: &str) -> String {
    let mut diffs: Vec<String> = stdout
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("Diff in ")?;
            let path = rest.split(':').next().unwrap_or(rest).trim();
            (!path.is_empty()).then(|| path.to_string())
        })
        .collect();
    diffs.sort();
    diffs.dedup();
    if !diffs.is_empty() {
        let total = diffs.len();
        let preview = diffs
            .into_iter()
            .take(MAX_FMT_PREVIEW_LINES)
            .collect::<Vec<_>>()
            .join(", ");
        return if total > MAX_FMT_PREVIEW_LINES {
            format!("{preview} (+{} more)", total - MAX_FMT_PREVIEW_LINES)
        } else {
            preview
        };
    }
    let fallback = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("formatting drift detected");
    fallback.chars().take(240).collect()
}

fn resolve_cargo_executable() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(if cfg!(windows) { "cargo.exe" } else { "cargo" });
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Run bounded `cargo fmt --all -- --check` when Rust sources changed in
/// `accepted_base..HEAD`, `Cargo.toml` exists at `repo_root`, and `cargo` +
/// `rustfmt` are available locally.
pub(crate) fn verify_rustfmt_for_changed_paths(
    repo_root: &Path,
    changed_paths: &BTreeSet<String>,
    timeout: Duration,
    cancel: &Cancellation,
) -> io::Result<Option<Blocker>> {
    if !has_changed_rust_sources(changed_paths) || !repo_root.join("Cargo.toml").is_file() {
        return Ok(None);
    }
    let Some(cargo) = resolve_cargo_executable() else {
        return Ok(None);
    };
    verify_rustfmt_with_cargo(&cargo, repo_root, timeout, cancel)
}

fn verify_rustfmt_with_cargo(
    cargo: &Path,
    repo_root: &Path,
    timeout: Duration,
    cancel: &Cancellation,
) -> io::Result<Option<Blocker>> {
    let mut cmd = Command::new(cargo);
    cmd.current_dir(repo_root)
        .args(["fmt", "--all", "--", "--check"]);
    let capture = match cmd.bounded_capture(
        ProcessLimits {
            timeout: timeout.min(LOCAL_FMT_TIMEOUT),
            max_output_bytes: MAX_FMT_OUTPUT_BYTES,
        },
        cancel,
    ) {
        Ok(capture) => capture,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match capture.termination {
        Termination::Exited if capture.output.status.success() => Ok(None),
        Termination::Exited => {
            let stdout = String::from_utf8_lossy(&capture.output.stdout);
            let stderr = String::from_utf8_lossy(&capture.output.stderr);
            if is_rustfmt_unavailable(&stderr) {
                return Ok(None);
            }
            let summary = summarize_fmt_diff(&stdout, &stderr);
            Ok(Some(Blocker::new(
                LOCAL_PREFLIGHT_FMT_FAILED,
                format!(
                    "`cargo fmt --all -- --check` failed for changed Rust sources ({summary}). Run `cargo fmt --all`, checkpoint (`decapod govern artifacts checkpoint`), commit, and rerun `decapod validate`."
                ),
            )))
        }
        Termination::TimedOut => Ok(Some(Blocker::new(
            LOCAL_PREFLIGHT_FMT_FAILED,
            "`cargo fmt --all -- --check` timed out during local preflight. Run `cargo fmt --all`, checkpoint, commit, and rerun `decapod validate`.",
        ))),
        Termination::Cancelled => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "local rustfmt preflight cancelled",
        )),
        Termination::OutputLimit => Ok(Some(Blocker::new(
            LOCAL_PREFLIGHT_FMT_FAILED,
            "`cargo fmt --all -- --check` reported extensive formatting diffs. Run `cargo fmt --all`, checkpoint, commit, and rerun `decapod validate`.",
        ))),
    }
}

/// Fast local preflight invoked from `workspace::verify_fast_structural_readiness_prerequisites`
/// when remote source-CI preflight is enabled in `.decapod/config.toml`.
pub(crate) fn verify_remote_cli_fast_preflight(
    repo_root: &Path,
    base_ref: &str,
) -> Result<(), DecapodError> {
    verify_governance_document_file(repo_root)?;

    let diff_out = Command::new("git")
        .current_dir(repo_root)
        .args(["diff", "--name-only", &format!("{base_ref}...HEAD")])
        .bounded_capture(
            ProcessLimits {
                timeout: Duration::from_secs(15),
                max_output_bytes: 1024 * 1024,
            },
            &Cancellation::default(),
        )
        .map_err(DecapodError::IoError)?;
    if diff_out.termination == Termination::Exited && diff_out.output.status.success() {
        let changed: BTreeSet<String> = String::from_utf8_lossy(&diff_out.output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let cancel = Cancellation::default();
        if let Some(blocker) =
            verify_rustfmt_for_changed_paths(repo_root, &changed, LOCAL_FMT_TIMEOUT, &cancel)
                .map_err(DecapodError::IoError)?
        {
            return Err(DecapodError::ValidationError(format!(
                "{}: {}",
                blocker.code, blocker.detail
            )));
        }
    }
    Ok(())
}

/// Bounded fail-fast local preflight executed inside `SnapshotHost::stage()`
/// immediately BEFORE contacting the remote Git transport or pushing candidate
/// commits to trigger remote CI workflows (#2848).
///
/// Never grants `ready = true` or `publication_ready = true`. Returning
/// `Ok(None)` merely admits proceeding to remote source-CI submission and proof.
pub(crate) fn check_remote_pre_push(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    project: &CurrentProject,
    head: &str,
    base: &str,
) -> io::Result<Option<Blocker>> {
    if !project.configuration.uses_remote_preflight() {
        return Ok(None);
    }

    // 1. Committed `.decapod/governance.json` structural section gate
    //    (matching `assets/tools/source_ci/pre-build-validate.sh`).
    let gov_bytes = match git(options, budget, &["show", &format!("{head}:{GOVERNANCE}")]) {
        Ok(bytes) => bytes,
        Err(_) => {
            return Ok(Some(Blocker::new(
                LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
                format!(
                    "{GOVERNANCE} is missing from committed candidate {head}. Run `decapod govern plan approve` and `decapod govern artifacts claim ...`, checkpoint, commit, and rerun `decapod validate`."
                ),
            )));
        }
    };
    if let Some(blocker) = verify_governance_document_bytes(&gov_bytes) {
        return Ok(Some(blocker));
    }

    // 2. When a populated governed plan and living specs exist, also enforce
    //    spec review freshness and checkpoint continuation before pushing.
    let populated_plan = serde_json::from_slice::<serde_json::Value>(&gov_bytes)
        .ok()
        .and_then(|doc| {
            doc.pointer("/sections/plan")
                .and_then(serde_json::Value::as_object)
                .map(|plan| plan.contains_key("title") || plan.contains_key("intent"))
        })
        .unwrap_or(false);
    if populated_plan && options.root.join(".decapod/managed/specs").is_dir() && head != base {
        if let Err(error) =
            crate::core::workspace::verify_spec_reviews(&options.root, &options.base_branch)
        {
            return Ok(Some(Blocker::new(
                LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
                format!(
                    "Specification review gate failed before remote push: {error}. Run `decapod govern plan review-spec ...`, checkpoint, commit, and rerun `decapod validate`."
                ),
            )));
        }
        if let Err(error) = crate::core::governance_document::verify_pr_continuation_for_target(
            &options.root,
            base,
            head,
            &options.base_branch,
        ) {
            return Ok(Some(Blocker::new(
                LOCAL_PREFLIGHT_GOVERNANCE_FAILED,
                format!(
                    "Governance checkpoint gate failed before remote push: {error}. Run `decapod govern artifacts checkpoint --id <id> --summary \"...\"`, commit, and rerun `decapod validate`."
                ),
            )));
        }
    }

    // 3. Bounded `cargo fmt --all -- --check` when Rust sources changed in
    //    `accepted_base..HEAD` and `cargo` + `rustfmt` are available locally.
    let remaining = budget.remaining()?.min(LOCAL_FMT_TIMEOUT);
    if let Some(blocker) = verify_rustfmt_for_changed_paths(
        &options.root,
        &project.facts.changed_paths,
        remaining,
        budget.cancel,
    )? {
        return Ok(Some(blocker));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn governance_structure_rejects_missing_claims_plan_and_trajectory() {
        let missing_claims =
            br#"{"schema_version":"1.0.0","sections":{"plan":{},"trajectory":{}}}"#;
        let err = verify_governance_document_bytes(missing_claims).expect("missing claims blocker");
        assert_eq!(err.code, LOCAL_PREFLIGHT_GOVERNANCE_FAILED);
        assert!(err.detail.contains("claims"), "detail: {}", err.detail);
        assert!(
            err.detail.contains("decapod govern artifacts claim"),
            "detail: {}",
            err.detail
        );

        let empty_obj = b"{}";
        let err = verify_governance_document_bytes(empty_obj).expect("empty object blocker");
        assert_eq!(err.code, LOCAL_PREFLIGHT_GOVERNANCE_FAILED);
        assert!(err.detail.contains("claims"));
        assert!(err.detail.contains("sections.plan"));
        assert!(err.detail.contains("sections.trajectory"));

        let invalid_json = b"{not-json";
        let err = verify_governance_document_bytes(invalid_json).expect("invalid json blocker");
        assert_eq!(err.code, LOCAL_PREFLIGHT_GOVERNANCE_FAILED);
        assert!(err.detail.contains("not valid JSON"));

        let valid =
            br#"{"schema_version":"1.0.0","claims":{},"sections":{"plan":{},"trajectory":{}}}"#;
        assert!(verify_governance_document_bytes(valid).is_none());
    }

    #[test]
    fn rustfmt_preflight_catches_unformatted_rs_and_passes_formatted_rs() {
        let Some(cargo) = resolve_cargo_executable() else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fmt_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        // Deliberately unformatted Rust file
        fs::write(
            root.join("src/lib.rs"),
            "pub fn   add(a:i32,b:i32)->i32{a+b}\n",
        )
        .unwrap();

        let cancel = Cancellation::default();
        // Non-Rust changed paths skip rustfmt cleanly.
        let docs_only = BTreeSet::from(["README.md".to_string()]);
        assert!(
            verify_rustfmt_for_changed_paths(root, &docs_only, LOCAL_FMT_TIMEOUT, &cancel)
                .unwrap()
                .is_none()
        );

        // Changed .rs file triggers `cargo fmt --all -- --check` and fails closed.
        let rust_changed = BTreeSet::from(["src/lib.rs".to_string()]);
        let blocker =
            verify_rustfmt_for_changed_paths(root, &rust_changed, LOCAL_FMT_TIMEOUT, &cancel)
                .unwrap()
                .expect("unformatted Rust must trigger LOCAL_PREFLIGHT_FMT_FAILED");
        assert_eq!(blocker.code, LOCAL_PREFLIGHT_FMT_FAILED);
        assert!(
            blocker.detail.contains("cargo fmt --all"),
            "detail: {}",
            blocker.detail
        );
        assert!(
            blocker.detail.contains("lib.rs"),
            "detail should cite offending file: {}",
            blocker.detail
        );

        // After formatting cleanly, local preflight passes (returns None — never grants readiness).
        fs::write(
            root.join("src/lib.rs"),
            "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
        )
        .unwrap();
        assert!(
            verify_rustfmt_with_cargo(&cargo, root, LOCAL_FMT_TIMEOUT, &cancel)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn rustfmt_unavailable_stderr_does_not_false_fail_non_rustfmt_hosts() {
        assert!(is_rustfmt_unavailable(
            "error: 'cargo-fmt' is not installed for the toolchain '1.96.1'"
        ));
        assert!(is_rustfmt_unavailable("error: no such command: `fmt`"));
        assert!(!is_rustfmt_unavailable("Diff in src/lib.rs:1:"));
    }
}
