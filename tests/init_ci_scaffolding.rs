use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

fn resolve_decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(path) = Path::new(cargo_bin).canonicalize() {
        return path;
    }
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.exists() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.exists() {
            return path;
        }
    }
    PathBuf::from(cargo_bin)
}

fn run_decapod(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(resolve_decapod_bin())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run decapod")
}

#[test]
fn init_scaffolds_github_action_workflow() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(tmp.path(), &["init", "--proof"]);
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let workflow_path = tmp.path().join(".github/workflows/decapod-validate.yml");
    assert!(
        workflow_path.exists(),
        "expected .github/workflows/decapod-validate.yml to exist"
    );

    let content = fs::read_to_string(workflow_path).expect("read workflow file");
    assert!(content.contains("name: Decapod Validate"));
    assert!(content.contains("decapod validate"));
    assert!(content.contains("fetch-depth: 0"));
    assert!(content.contains("persist-credentials: false"));
    for binding in [
        "CHANGE_EVENT: ${{ github.event_name }}",
        "CHANGE_BASE: ${{ github.event.pull_request.base.sha || github.event.before }}",
        "CHANGE_HEAD: ${{ github.event.pull_request.head.sha || github.sha }}",
        "DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT: 1",
    ] {
        assert!(
            content.contains(binding),
            "missing immutable CI binding: {binding}"
        );
    }
    // A merge checkout is allowed, but its SHA/last parent cannot replace the
    // provider's PR source head or the complete pre-push comparison range.
    for unsafe_binding in [
        "CHANGE_BASE: ${{ github.base_ref }}",
        "CHANGE_HEAD: ${{ github.head_ref }}",
        "CHANGE_HEAD: ${{ github.sha }}",
        "CHANGE_BASE: HEAD^",
    ] {
        assert!(
            !content.contains(unsafe_binding),
            "unsafe binding: {unsafe_binding}"
        );
    }

    // Bootstrap only when .decapod is missing; --force rewrites living specs and
    // invents drift against the PR drift gate.
    assert!(content.contains("decapod init --proof"));
    assert!(
        !content.contains("decapod init --proof --force"),
        "scaffold must not force-init in CI (rewrites living specs)"
    );
    // Exact-version, SHA-256 integrity-verified release installation (#2675):
    // never install a floating unpinned binary or poison a cache keyed only by
    // AGENTS.md content hash.
    assert!(content.contains("<!-- decapod-release:"));
    assert!(content.contains("sha256sum --check --status"));
    assert!(
        content.contains(
            "https://github.com/DecapodLabs/decapod/releases/download/v${DECAPOD_VERSION}"
        )
    );
    assert!(content.contains("decapod-release-v2-${{ steps.decapod_version.outputs.version }}"));
    assert!(content.contains("INCOMPATIBLE_CONTROLLER_CONTRACT"));
    assert!(content.contains("system version"));
    assert!(
        !content.contains("cargo binstall --no-confirm decapod"),
        "CI must install exact integrity-verified release archives instead of floating cargo-binstall"
    );
    assert!(
        !content.contains("cargo install --path ."),
        "project validation must install the published Decapod binary instead of compiling the checked-out project"
    );
    assert!(content.contains("steps.cache_decapod_tools.outputs.cache-hit"));
    assert!(content.contains("DECAPOD_VALIDATE_SKIP_GIT_GATES: 1"));
    assert!(
        content.contains("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES"),
        "scaffolded workflow must skip fingerprint hard-fails on post-merge push"
    );
    assert!(
        content.contains("if: github.event_name == 'pull_request'"),
        "scaffolded drift gate must be PR-only"
    );
    assert!(content.contains("on:"));
    assert!(content.contains("push:"));
    assert!(content.contains("pull_request:"));
}

#[test]
fn init_force_preserves_existing_authored_workflow() {
    let tmp = tempdir().expect("tempdir");
    let workflow_dir = tmp.path().join(".github/workflows");
    fs::create_dir_all(&workflow_dir).expect("create workflow dir");
    let workflow_path = workflow_dir.join("decapod-validate.yml");
    fs::write(&workflow_path, "old content").expect("write old content");

    let out = run_decapod(tmp.path(), &["init", "--proof", "--force"]);
    assert!(
        out.status.success(),
        "decapod init --force failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let content = fs::read_to_string(workflow_path).expect("read workflow file");
    assert_eq!(
        content, "old content",
        "force-init must preserve authored CI"
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("MISSING_REQUIRED_PROFILE"));
}

#[test]
fn init_force_preserves_existing_living_specs() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(tmp.path(), &["init", "--proof"]);
    assert!(out.status.success(), "initial init should succeed");

    let specs_path = tmp.path().join(".decapod/managed/specs/README.md");
    let mut authored = fs::read_to_string(&specs_path).expect("read generated README");
    authored.push_str("\nProject-authored contract.\n");
    fs::write(&specs_path, &authored).expect("write authored README");

    let out = run_decapod(tmp.path(), &["init", "--proof", "--force"]);
    assert!(
        out.status.success(),
        "force init should preserve living specs: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read_to_string(specs_path).expect("read preserved README"),
        authored
    );
}

#[test]
fn init_no_ci_skips_workflow() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(tmp.path(), &["init", "--proof", "--no-ci"]);
    assert!(
        out.status.success(),
        "decapod init --no-ci failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let workflow_path = tmp.path().join(".github/workflows/decapod-validate.yml");
    assert!(
        !workflow_path.exists(),
        "expected .github/workflows/decapod-validate.yml NOT to exist with --no-ci"
    );
}
