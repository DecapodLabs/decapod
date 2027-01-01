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
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub(crate) const LOCAL_PREFLIGHT_GOVERNANCE_FAILED: &str = "LOCAL_PREFLIGHT_GOVERNANCE_FAILED";
pub(crate) const LOCAL_PREFLIGHT_FMT_FAILED: &str = "LOCAL_PREFLIGHT_FMT_FAILED";
pub(crate) const LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD: &str =
    "LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD";
pub(crate) const LOCAL_PREFLIGHT_FMT_TIMEOUT_ENV: &str = "DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS";

pub(crate) const MIN_LOCAL_FMT_TIMEOUT_SECS: u64 = 5;
pub(crate) const DEFAULT_LOCAL_FMT_TIMEOUT_SECS: u64 = 120;
pub(crate) const LOAD_LOCAL_FMT_TIMEOUT_SECS: u64 = 240;
pub(crate) const MAX_LOCAL_FMT_TIMEOUT_SECS: u64 = 300;
const MAX_FMT_PREVIEW_LINES: usize = 8;
const MAX_FMT_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Process-local clean-commit deduplication table so `decapod validate` does not
/// execute `cargo fmt --all -- --check` twice on the exact same unchanged clean
/// commit across fast structural preflight and `SnapshotHost::stage()` (#2901).
static VERIFIED_CLEAN_FMT_COMMITS: OnceLock<Mutex<BTreeSet<(PathBuf, String, String)>>> =
    OnceLock::new();

fn verified_clean_fmt_cache() -> &'static Mutex<BTreeSet<(PathBuf, String, String)>> {
    VERIFIED_CLEAN_FMT_COMMITS.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// Detect whether the local host is currently experiencing elevated CPU/validation
/// load (either another live `decapod validate` slot holder or Unix 1-minute load
/// average at/above logical CPU count).
pub(crate) fn host_under_ambient_load() -> bool {
    if crate::core::validate_slot::active_other_slot_count(
        &crate::core::validate_slot::default_slot_dir(),
    ) > 0
    {
        return true;
    }
    #[cfg(unix)]
    {
        let mut loadavg = [0.0_f64; 3];
        // SAFETY: `getloadavg` writes up to `nelem` (3) f64 values into the provided buffer.
        let count = unsafe { libc::getloadavg(loadavg.as_mut_ptr(), 3) };
        if count >= 1 {
            let cpus = std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(4) as f64;
            if loadavg[0] >= cpus {
                return true;
            }
        }
    }
    false
}

/// Parse and clamp the bounded local `cargo fmt` preflight timeout (`INV-BOUNDED-VALIDATE`).
/// Zero, invalid, or unbounded values NEVER disable or exceed `MAX_LOCAL_FMT_TIMEOUT_SECS`.
pub(crate) fn resolve_local_fmt_timeout_from_raw(raw: Option<&str>, under_load: bool) -> Duration {
    let default_secs = if under_load {
        LOAD_LOCAL_FMT_TIMEOUT_SECS
    } else {
        DEFAULT_LOCAL_FMT_TIMEOUT_SECS
    };
    let secs = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&value| value > 0)
        .map(|value| value.clamp(MIN_LOCAL_FMT_TIMEOUT_SECS, MAX_LOCAL_FMT_TIMEOUT_SECS))
        .unwrap_or(default_secs);
    Duration::from_secs(secs)
}

/// Resolve the active bounded local `cargo fmt` preflight timeout from
/// `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` and ambient host load.
pub(crate) fn resolve_local_fmt_timeout() -> Duration {
    let raw = std::env::var(LOCAL_PREFLIGHT_FMT_TIMEOUT_ENV).ok();
    resolve_local_fmt_timeout_from_raw(raw.as_deref(), host_under_ambient_load())
}

fn acquire_preflight_slot_if_configured(
    repo_root: &Path,
    timeout: Duration,
) -> Result<Option<crate::core::validate_slot::ValidateSlotGuard>, DecapodError> {
    if crate::core::validate_slot::current_process_holds_slot() {
        return Ok(None);
    }
    let Some(max_local_slots) = crate::core::validate_slot::parse_max_local_slots_env()? else {
        return Ok(None);
    };
    let branch = crate::core::workspace::get_current_branch(repo_root)
        .unwrap_or_else(|_| "<detached>".to_string());
    let slot_config = crate::core::validate_slot::ValidateSlotConfig::for_run(
        repo_root,
        branch,
        true,
        max_local_slots,
        timeout,
    );
    crate::core::validate_slot::enter_validation_slot(&slot_config)
}

fn clean_commit_fmt_key(repo_root: &Path) -> Option<(PathBuf, String, String)> {
    let canonical = repo_root.canonicalize().ok()?;
    let cancel = Cancellation::default();
    let rev_out = Command::new("git")
        .current_dir(&canonical)
        .args(["rev-parse", "HEAD^{commit}", "HEAD^{tree}"])
        .bounded_capture(
            ProcessLimits {
                timeout: Duration::from_secs(10),
                max_output_bytes: 64 * 1024,
            },
            &cancel,
        )
        .ok()?;
    if rev_out.termination != Termination::Exited || !rev_out.output.status.success() {
        return None;
    }
    let rev_stdout = String::from_utf8(rev_out.output.stdout).ok()?;
    let mut lines = rev_stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let head_oid = lines.next()?.to_string();
    let tree_oid = lines.next()?.to_string();
    if lines.next().is_some()
        || !matches!(head_oid.len(), 40 | 64)
        || !head_oid.bytes().all(|b| b.is_ascii_hexdigit())
        || !matches!(tree_oid.len(), 40 | 64)
        || !tree_oid.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let status_out = Command::new("git")
        .current_dir(&canonical)
        .args([
            "status",
            "--porcelain=1",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ])
        .bounded_capture(
            ProcessLimits {
                timeout: Duration::from_secs(10),
                max_output_bytes: 256 * 1024,
            },
            &cancel,
        )
        .ok()?;
    if status_out.termination != Termination::Exited
        || !status_out.output.status.success()
        || !status_out.output.stdout.is_empty()
    {
        return None;
    }
    Some((canonical, head_oid, tree_oid))
}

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
    verify_rustfmt_with_cargo_dedup(&cargo, repo_root, timeout, cancel)
}

fn verify_rustfmt_with_cargo_dedup(
    cargo: &Path,
    repo_root: &Path,
    timeout: Duration,
    cancel: &Cancellation,
) -> io::Result<Option<Blocker>> {
    let clean_key = clean_commit_fmt_key(repo_root);
    if let Some(key) = &clean_key
        && verified_clean_fmt_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(key)
    {
        return Ok(None);
    }
    let result = verify_rustfmt_with_cargo(cargo, repo_root, timeout, cancel)?;
    if result.is_none()
        && let Some(key) = clean_key
    {
        verified_clean_fmt_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key);
    }
    Ok(result)
}

fn verify_rustfmt_with_cargo(
    cargo: &Path,
    repo_root: &Path,
    timeout: Duration,
    cancel: &Cancellation,
) -> io::Result<Option<Blocker>> {
    let effective_timeout = timeout.min(Duration::from_secs(MAX_LOCAL_FMT_TIMEOUT_SECS));
    let mut cmd = Command::new(cargo);
    cmd.current_dir(repo_root)
        .args(["fmt", "--all", "--", "--check"]);
    let capture = match cmd.bounded_capture(
        ProcessLimits {
            timeout: effective_timeout,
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
            LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD,
            format!(
                "TIMEOUT_UNDER_LOAD: `cargo fmt --all -- --check` timed out after {}s during local preflight (host/CPU contention, not confirmed formatting drift). Formatting check remains fail-closed; retry with `--wait-for-slot` (or set `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1`) or raise `{LOCAL_PREFLIGHT_FMT_TIMEOUT_ENV}` (up to {MAX_LOCAL_FMT_TIMEOUT_SECS}s), then rerun `decapod validate`.",
                effective_timeout.as_secs()
            ),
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

    let fmt_timeout = resolve_local_fmt_timeout();
    let _slot_guard = acquire_preflight_slot_if_configured(repo_root, fmt_timeout)?;
    let diff_out = Command::new("git")
        .current_dir(repo_root)
        .args(["diff", "--name-only", &format!("{base_ref}...HEAD")])
        .bounded_capture(
            ProcessLimits {
                timeout: fmt_timeout.min(Duration::from_secs(60)),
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
            verify_rustfmt_for_changed_paths(repo_root, &changed, fmt_timeout, &cancel)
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
    let fmt_timeout = resolve_local_fmt_timeout();
    let remaining = budget.remaining()?.min(fmt_timeout);
    let _slot_guard =
        acquire_preflight_slot_if_configured(&options.root, remaining).map_err(io::Error::other)?;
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
        let fmt_timeout = Duration::from_secs(DEFAULT_LOCAL_FMT_TIMEOUT_SECS);
        // Non-Rust changed paths skip rustfmt cleanly.
        let docs_only = BTreeSet::from(["README.md".to_string()]);
        assert!(
            verify_rustfmt_for_changed_paths(root, &docs_only, fmt_timeout, &cancel)
                .unwrap()
                .is_none()
        );

        // Changed .rs file triggers `cargo fmt --all -- --check` and fails closed.
        let rust_changed = BTreeSet::from(["src/lib.rs".to_string()]);
        let blocker = verify_rustfmt_for_changed_paths(root, &rust_changed, fmt_timeout, &cancel)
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
            verify_rustfmt_with_cargo(&cargo, root, fmt_timeout, &cancel)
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

    #[cfg(unix)]
    #[test]
    fn rustfmt_timeout_under_load_emits_distinct_fail_closed_code_and_not_drift() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fmt_timeout_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn ok() -> i32 {\n    1\n}\n").unwrap();

        let slow_cargo = root.join("slow-cargo.sh");
        fs::write(&slow_cargo, "#!/bin/sh\nsleep 2\nexit 0\n").unwrap();
        fs::set_permissions(&slow_cargo, fs::Permissions::from_mode(0o755)).unwrap();

        let cancel = Cancellation::default();
        let blocker =
            verify_rustfmt_with_cargo(&slow_cargo, root, Duration::from_millis(120), &cancel)
                .unwrap()
                .expect("timed-out cargo fmt must remain fail-closed");
        assert_eq!(
            blocker.code, LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD,
            "timeout under load must emit distinct fail-closed code, got: {} ({})",
            blocker.code, blocker.detail
        );
        assert!(
            blocker.detail.contains("TIMEOUT_UNDER_LOAD"),
            "detail must identify TIMEOUT_UNDER_LOAD: {}",
            blocker.detail
        );
        assert!(
            blocker.detail.contains(LOCAL_PREFLIGHT_FMT_TIMEOUT_ENV),
            "detail should cite configurable env var: {}",
            blocker.detail
        );
    }

    #[test]
    fn bounded_fmt_timeout_parsing_and_clamping_preserves_inv_bounded_validate() {
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(None, false),
            Duration::from_secs(DEFAULT_LOCAL_FMT_TIMEOUT_SECS)
        );
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(None, true),
            Duration::from_secs(LOAD_LOCAL_FMT_TIMEOUT_SECS)
        );
        // Zero or invalid values MUST NOT disable or remove the bounded timeout.
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("0"), false),
            Duration::from_secs(DEFAULT_LOCAL_FMT_TIMEOUT_SECS)
        );
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("0"), true),
            Duration::from_secs(LOAD_LOCAL_FMT_TIMEOUT_SECS)
        );
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("unlimited"), false),
            Duration::from_secs(DEFAULT_LOCAL_FMT_TIMEOUT_SECS)
        );
        // Values exceeding ceiling clamp strictly to MAX_LOCAL_FMT_TIMEOUT_SECS.
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("999999"), false),
            Duration::from_secs(MAX_LOCAL_FMT_TIMEOUT_SECS)
        );
        // Very small positive values clamp up to MIN_LOCAL_FMT_TIMEOUT_SECS.
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("1"), false),
            Duration::from_secs(MIN_LOCAL_FMT_TIMEOUT_SECS)
        );
        // In-range explicit value is honored verbatim.
        assert_eq!(
            resolve_local_fmt_timeout_from_raw(Some("90"), true),
            Duration::from_secs(90)
        );
    }

    #[cfg(unix)]
    #[test]
    fn rustfmt_preflight_deduplicates_identical_clean_commit_and_reruns_on_change() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fmt_dedup_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn a() -> i32 {\n    1\n}\n").unwrap();

        let run_git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(root)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "Fmt Dedup Test")
                .env("GIT_COMMITTER_NAME", "Fmt Dedup Test")
                .env("GIT_AUTHOR_EMAIL", "fmt-dedup@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "fmt-dedup@example.invalid")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&["init", "-q", "-b", "master"]);
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "initial clean commit"]);

        let counter_dir = tempfile::tempdir().unwrap();
        let counter_file = counter_dir.path().join("invocations.log");
        let fake_cargo = counter_dir.path().join("counting-cargo.sh");
        fs::write(
            &fake_cargo,
            format!(
                "#!/bin/sh\necho x >> '{}'\nexit 0\n",
                counter_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&fake_cargo, fs::Permissions::from_mode(0o755)).unwrap();

        let cancel = Cancellation::default();
        let timeout = Duration::from_secs(30);
        // 1. First invocation on clean commit executes cargo fmt once.
        assert!(
            verify_rustfmt_with_cargo_dedup(&fake_cargo, root, timeout, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            1
        );

        // 2. Second invocation on exact same clean commit skips redundant run.
        assert!(
            verify_rustfmt_with_cargo_dedup(&fake_cargo, root, timeout, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            1
        );

        // 3. Dirty working tree forces fresh cargo fmt execution.
        fs::write(root.join("src/lib.rs"), "pub fn a() -> i32 {\n    2\n}\n").unwrap();
        assert!(
            verify_rustfmt_with_cargo_dedup(&fake_cargo, root, timeout, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            2
        );

        // 4. New clean commit (different HEAD/tree OID) runs cargo fmt once and caches new commit.
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "second clean commit"]);
        assert!(
            verify_rustfmt_with_cargo_dedup(&fake_cargo, root, timeout, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            3
        );
        assert!(
            verify_rustfmt_with_cargo_dedup(&fake_cargo, root, timeout, &cancel)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(&counter_file).unwrap().lines().count(),
            3
        );
    }
}
