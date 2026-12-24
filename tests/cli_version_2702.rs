//! Integration tests for DecapodLabs/decapod#2702:
//! Top-level `decapod --version`, `decapod -V`, and `decapod version` must print
//! the exact installed binary version, exit 0, never suggest `v`/`validate`, and
//! perform zero filesystem, session, or `.decapod/` mutations inside or outside
//! any Git/Decapod repository.

#[path = "support/cli_bin.rs"]
mod cli_bin;

use cli_bin::resolve_decapod_bin;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(base: &Path, current: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        let mut entries: Vec<_> = fs::read_dir(current)
            .expect("read_dir")
            .map(|entry| entry.expect("dir entry"))
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(base).expect("strip prefix").to_path_buf();
            let meta = fs::symlink_metadata(&path).expect("symlink_metadata");
            if meta.is_dir() {
                out.insert(rel, None);
                walk(base, &path, out);
            } else {
                out.insert(rel, Some(fs::read(&path).expect("read file")));
            }
        }
    }

    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn run_isolated(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(resolve_decapod_bin())
        .current_dir(cwd)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("xdg_config"))
        .env("XDG_DATA_HOME", home.join("xdg_data"))
        .env("XDG_STATE_HOME", home.join("xdg_state"))
        .env("XDG_CACHE_HOME", home.join("xdg_cache"))
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("DECAPOD_AGENT_ID")
        .args(args)
        .output()
        .expect("execute decapod")
}

#[test]
fn version_flags_and_subcommand_succeed_outside_any_repo_with_zero_side_effects() {
    let work_dir = TempDir::new().expect("work tempdir");
    let home_dir = TempDir::new().expect("home tempdir");

    let expected_flag_stdout = format!("decapod {}\n", env!("CARGO_PKG_VERSION"));
    let expected_version_line = format!("Decapod version: {}", env!("CARGO_PKG_VERSION"));

    for flag in ["--version", "-V"] {
        let out = run_isolated(work_dir.path(), home_dir.path(), &[flag]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(0),
            "`decapod {flag}` outside repo must exit 0; stdout={stdout:?} stderr={stderr:?}"
        );
        assert_eq!(
            stdout, expected_flag_stdout,
            "`decapod {flag}` must print exact installed version"
        );
        assert!(
            stderr.is_empty(),
            "`decapod {flag}` must emit empty stderr, got: {stderr:?}"
        );
        assert!(
            snapshot_tree(work_dir.path()).is_empty(),
            "`decapod {flag}` must not create files in CWD"
        );
        assert!(
            snapshot_tree(home_dir.path()).is_empty(),
            "`decapod {flag}` must not create files in HOME/XDG"
        );
    }

    let top_version = run_isolated(work_dir.path(), home_dir.path(), &["version"]);
    let sys_version = run_isolated(work_dir.path(), home_dir.path(), &["system", "version"]);

    let top_stdout = String::from_utf8_lossy(&top_version.stdout);
    let top_stderr = String::from_utf8_lossy(&top_version.stderr);
    let sys_stdout = String::from_utf8_lossy(&sys_version.stdout);
    let sys_stderr = String::from_utf8_lossy(&sys_version.stderr);

    assert_eq!(
        top_version.status.code(),
        Some(0),
        "`decapod version` outside repo must exit 0; stdout={top_stdout:?} stderr={top_stderr:?}"
    );
    assert_eq!(
        sys_version.status.code(),
        Some(0),
        "`decapod system version` outside repo must exit 0; stdout={sys_stdout:?} stderr={sys_stderr:?}"
    );
    assert_eq!(
        top_stdout, sys_stdout,
        "`decapod version` must match `decapod system version` output"
    );
    assert!(
        top_stdout
            .lines()
            .any(|line| line.trim() == expected_version_line),
        "`decapod version` must include {expected_version_line:?}, got: {top_stdout:?}"
    );
    assert!(
        top_stderr.is_empty(),
        "`decapod version` must emit empty stderr and never suggest `v`/`validate`, got: {top_stderr:?}"
    );
    assert!(
        sys_stderr.is_empty(),
        "`decapod system version` must emit empty stderr, got: {sys_stderr:?}"
    );
    assert!(
        !top_stderr.contains("similar subcommands") && !top_stderr.contains("validate"),
        "`decapod version` must never suggest `v` / `validate`"
    );
    assert!(
        snapshot_tree(work_dir.path()).is_empty(),
        "`decapod version` must not create files in CWD"
    );
    assert!(
        snapshot_tree(home_dir.path()).is_empty(),
        "`decapod version` must not create files in HOME/XDG"
    );
}

#[test]
fn version_flags_and_subcommand_never_mutate_git_or_uninitialized_decapod_repo() {
    let repo_dir = TempDir::new().expect("repo tempdir");
    let home_dir = TempDir::new().expect("home tempdir");

    let git_init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(repo_dir.path())
        .output()
        .expect("git init");
    assert!(git_init.status.success(), "git init failed");

    let before_git_only = snapshot_tree(repo_dir.path());
    for args in [
        &["--version"][..],
        &["-V"][..],
        &["version"][..],
        &["--headless", "--version"][..],
        &["--headless", "-V"][..],
        &["--headless", "version"][..],
    ] {
        let out = run_isolated(repo_dir.path(), home_dir.path(), args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "`decapod {}` in non-Decapod git repo must exit 0, stderr: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")),
            "`decapod {}` must print package version",
            args.join(" ")
        );
        assert!(
            out.stderr.is_empty(),
            "`decapod {}` must emit empty stderr",
            args.join(" ")
        );
    }
    assert!(
        !repo_dir.path().join(".decapod").exists(),
        "version commands must never create .decapod/ in a non-Decapod git repo"
    );
    assert_eq!(
        snapshot_tree(repo_dir.path()),
        before_git_only,
        "version commands must leave git repo byte-for-byte unchanged"
    );
    assert!(
        snapshot_tree(home_dir.path()).is_empty(),
        "version commands must not write to HOME/XDG"
    );

    // Now create a minimal `.decapod/` directory without `.decapod/data/`,
    // sessions, or docs ingest, and verify zero mutations or initialization.
    fs::create_dir_all(repo_dir.path().join(".decapod")).expect("mkdir .decapod");
    fs::write(
        repo_dir.path().join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"version-smoke\"\n",
    )
    .expect("write config.toml");
    let before_decapod = snapshot_tree(repo_dir.path());

    for args in [&["--version"][..], &["-V"][..], &["version"][..]] {
        let out = run_isolated(repo_dir.path(), home_dir.path(), args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "`decapod {}` in uninitialized .decapod repo must exit 0, stderr: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")),
            "`decapod {}` must print package version",
            args.join(" ")
        );
        assert!(
            out.stderr.is_empty(),
            "`decapod {}` must emit empty stderr",
            args.join(" ")
        );
    }
    assert!(
        !repo_dir.path().join(".decapod/data").exists(),
        "version commands must never initialize .decapod/data/"
    );
    assert_eq!(
        snapshot_tree(repo_dir.path()),
        before_decapod,
        "version commands must leave .decapod/ byte-for-byte unchanged"
    );
    assert!(
        snapshot_tree(home_dir.path()).is_empty(),
        "version commands must not write to HOME/XDG"
    );
}
