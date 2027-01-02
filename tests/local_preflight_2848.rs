//! End-to-end compiled-binary CLI negative controls for #2848:
//! Fast local pre-build structural & rustfmt preflight before remote source-CI push.
#![cfg(unix)]

use decapod::core::bounded_process::BoundedCommand;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;
use tempfile::TempDir;

const CLEAR_ENVS: &[&str] = &[
    "GITHUB_ACTIONS",
    "BUILDKITE",
    "GITHUB_EVENT_NAME",
    "GITHUB_WORKSPACE",
    "BUILDKITE_BUILD_CHECKOUT_PATH",
    "CHANGE_EVENT",
    "CHANGE_BASE",
    "CHANGE_HEAD",
    "DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT",
    "DECAPOD_VALIDATE_SKIP_GIT_GATES",
    "DECAPOD_VALIDATE_SKIP_TOOLING_GATES",
    "DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES",
    "DECAPOD_SESSION_PASSWORD",
    "DECAPOD_USER_ID",
    "DECAPOD_ROLE",
    "DECAPOD_AGENT_ID",
    "DECAPOD_TASK_ID",
    "DECAPOD_VALIDATE_TIMEOUT_SECS",
    "DECAPOD_VALIDATE_TIMEOUT_SECONDS",
    "RUSTC_WRAPPER",
];

fn decapod_bin() -> PathBuf {
    let raw = env!("CARGO_BIN_EXE_decapod");
    Path::new(raw)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(raw))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Local Preflight Fixture")
        .env("GIT_COMMITTER_NAME", "Local Preflight Fixture")
        .env("GIT_AUTHOR_EMAIL", "preflight-2848@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "preflight-2848@example.invalid")
        .bounded_output(Duration::from_secs(20))
        .expect("git command");
    assert!(
        out.status.success(),
        "git {args:?} failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

struct Creds {
    agent_id: String,
    password: String,
}

struct PreflightFixture {
    _temp: TempDir,
    home: PathBuf,
    xdg: PathBuf,
    root: PathBuf,
}

impl PreflightFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let xdg = temp.path().join("xdg");
        let root = temp.path().join("repo");
        let upstream = temp.path().join("upstream.git");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(&upstream).unwrap();

        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"preflight_cli_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            root.join("src/lib.rs"),
            "pub fn base() -> i32 {\n    1\n}\n",
        )
        .unwrap();
        fs::write(root.join("README.md"), "# Preflight 2848 Fixture\n").unwrap();
        fs::write(
            root.join(".gitignore"),
            ".decapod/data/\n.decapod/managed/governance-document.lock\n.decapod/backups/\n",
        )
        .unwrap();

        git(&root, &["init", "-b", "master"]);
        git(&upstream, &["init", "--bare"]);
        git(
            &root,
            &["remote", "add", "origin", upstream.to_str().unwrap()],
        );

        let fixture = Self {
            _temp: temp,
            home,
            xdg,
            root: root.canonicalize().unwrap(),
        };

        let init = fixture.run(
            &fixture.root,
            &[
                "init",
                "--backend",
                "local",
                "--product-name",
                "preflight-2848-fixture",
                "--product-summary",
                "Fixture for #2848 local pre-push preflight CLI verification.",
                "--product-type",
                "cli",
                "--architecture-direction",
                "cli",
                "--done-criteria",
                "decapod validate passes",
            ],
            None,
        );
        assert!(
            init.status.success(),
            "decapod init failed: {}\n{}",
            String::from_utf8_lossy(&init.stdout),
            String::from_utf8_lossy(&init.stderr)
        );

        // Enable remote GitHub Actions preflights in accepted base config so
        // `decapod validate` exercises the #2848 remote pre-push fast-fail path.
        let cfg_path = fixture.root.join(".decapod/config.toml");
        let mut parsed: toml::Table =
            toml::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
        let proof = parsed
            .entry("proof".to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .unwrap();
        proof.insert(
            "validation_github_actions_preflights".to_string(),
            toml::Value::Boolean(true),
        );
        let workspace = parsed
            .entry("workspace".to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .unwrap();
        workspace.insert("min_free_bytes".to_string(), toml::Value::Integer(0));
        fs::write(&cfg_path, toml::to_string_pretty(&parsed).unwrap()).unwrap();

        git(&fixture.root, &["add", "-A"]);
        git(&fixture.root, &["commit", "-m", "chore: bootstrap fixture"]);
        git(&fixture.root, &["push", "-u", "origin", "master"]);
        git(&upstream, &["symbolic-ref", "HEAD", "refs/heads/master"]);
        git(&fixture.root, &["remote", "set-head", "origin", "master"]);
        fixture
    }

    fn run(&self, cwd: &Path, args: &[&str], creds: Option<&Creds>) -> Output {
        let mut cmd = Command::new(decapod_bin());
        cmd.current_dir(cwd)
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("DECAPOD_SKIP_VERSION_CHECK", "1");
        for key in CLEAR_ENVS {
            cmd.env_remove(key);
        }
        if let Some(c) = creds {
            cmd.env("DECAPOD_AGENT_ID", &c.agent_id);
            if !c.password.is_empty() {
                cmd.env("DECAPOD_SESSION_PASSWORD", &c.password);
            }
        }
        cmd.bounded_output(Duration::from_secs(60))
            .expect("decapod CLI execution")
    }

    fn run_ok(&self, cwd: &Path, args: &[&str], creds: Option<&Creds>) -> Output {
        let out = self.run(cwd, args, creds);
        assert!(
            out.status.success(),
            "decapod {args:?} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn acquire_session(&self, agent_id: &str) -> Creds {
        let seed = Creds {
            agent_id: agent_id.to_string(),
            password: String::new(),
        };
        let out = self.run_ok(&self.root, &["session", "acquire"], Some(&seed));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let password = stdout
            .lines()
            .find_map(|line| {
                line.strip_prefix("Password: ")
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_else(|| panic!("missing Password in session acquire output:\n{stdout}"));
        Creds {
            agent_id: agent_id.to_string(),
            password,
        }
    }

    fn claim_and_ensure_worktree(&self, creds: &Creds, topic: &str) -> PathBuf {
        self.run_ok(&self.root, &["docs", "ingest"], Some(creds));
        let add = self.run_ok(
            &self.root,
            &["todo", "add", "Preflight 2848 task", "--format", "json"],
            Some(creds),
        );
        let add_json: Value = serde_json::from_slice(&add.stdout).unwrap();
        let task_id = add_json["id"].as_str().unwrap().to_string();
        self.run_ok(
            &self.root,
            &["todo", "claim", "--id", &task_id, "--format", "json"],
            Some(creds),
        );
        let branch = format!("agent/{}/{}-{}", creds.agent_id, task_id, topic);
        self.run_ok(
            &self.root,
            &["workspace", "ensure", "--branch", &branch],
            Some(creds),
        );
        let ws_root = self.root.join(".decapod/workspaces");
        fs::read_dir(&ws_root)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_dir() && p.to_string_lossy().contains(topic))
            .expect("isolated worktree created")
    }

    fn review_all_canonical_specs(&self, worktree: &Path, creds: &Creds) {
        self.run_ok(worktree, &["rpc", "--op", "specs.refresh"], Some(creds));
        for spec in [
            ".decapod/managed/specs/INTERFACES.md",
            ".decapod/managed/specs/ARCHITECTURE.md",
            ".decapod/managed/specs/SECURITY.md",
            ".decapod/managed/specs/OPERATIONS.md",
        ] {
            self.run_ok(
                worktree,
                &[
                    "govern",
                    "plan",
                    "review-spec",
                    "--path",
                    spec,
                    "--disposition",
                    "unchanged-with-reason",
                    "--reason",
                    "Fixture code-only delta does not alter external contracts",
                ],
                Some(creds),
            );
        }
    }

    fn checkpoint_and_commit(&self, worktree: &Path, creds: &Creds, id: &str, msg: &str) {
        git(worktree, &["add", "-A"]);
        git(worktree, &["reset", "--", ".decapod/governance.json"]);
        self.run_ok(
            worktree,
            &[
                "govern",
                "artifacts",
                "checkpoint",
                "--id",
                id,
                "--summary",
                msg,
            ],
            Some(creds),
        );
        git(worktree, &["add", ".decapod/governance.json"]);
        git(
            worktree,
            &[
                "commit",
                "-m",
                &format!("{msg}\n\nDecapod-Checkpoint: {id}"),
            ],
        );
    }
}

#[test]
fn validate_cli_fails_fast_on_missing_claims_and_unformatted_rust_before_remote_ci() {
    let fixture = PreflightFixture::new();
    let creds = fixture.acquire_session("agent-2848");
    let worktree = fixture.claim_and_ensure_worktree(&creds, "preflight-2848");

    // 1. Negative control: committed Rust change with valid spec reviews & checkpoint
    //    but WITHOUT top-level `claims` in `.decapod/governance.json` must fail fast
    //    with `LOCAL_PREFLIGHT_GOVERNANCE_FAILED` and `publication_ready: false`.
    fs::write(
        worktree.join("src/lib.rs"),
        "pub fn base() -> i32 {\n    2\n}\n",
    )
    .unwrap();
    fixture.review_all_canonical_specs(&worktree, &creds);
    fixture.checkpoint_and_commit(
        &worktree,
        &creds,
        "ckpt-2848-1",
        "feat: formatted edit without claims",
    );

    let out = fixture.run(&worktree, &["validate", "--format", "json"], Some(&creds));
    assert!(
        !out.status.success(),
        "validate must fail fast when top-level claims are missing:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("valid JSON failure report");
    assert_eq!(report["publication_ready"], false, "report: {report}");
    assert_eq!(
        report["fast_fail_structural_gate"], true,
        "report: {report}"
    );
    assert_eq!(
        report["readiness"]["blockers"][0]["code"], "LOCAL_PREFLIGHT_GOVERNANCE_FAILED",
        "unexpected fast-fail JSON: {report}"
    );
    assert!(
        report["error"]
            .as_str()
            .unwrap_or("")
            .contains("decapod govern artifacts claim"),
        "missing actionable recovery hint: {report}"
    );

    // 2. Register a valid claim, introduce unformatted Rust, review specs & checkpoint.
    //    Negative control: must fail fast locally with `LOCAL_PREFLIGHT_FMT_FAILED`
    //    and `publication_ready: false` BEFORE remote CI push.
    fixture.run_ok(
        &worktree,
        &[
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim:fixture-2848",
            "--statement",
            "Fixture change is checked locally",
            "--falsifier",
            "Unformatted Rust bypasses local preflight",
            "--status",
            "open",
            "--proof-ref",
            "src/lib.rs",
        ],
        Some(&creds),
    );
    fs::write(worktree.join("src/lib.rs"), "pub fn   base()->i32{3}\n").unwrap();
    fixture.review_all_canonical_specs(&worktree, &creds);
    fixture.checkpoint_and_commit(&worktree, &creds, "ckpt-2848-2", "feat: unformatted rust");

    let out_fmt = fixture.run(&worktree, &["validate", "--format", "json"], Some(&creds));
    assert!(
        !out_fmt.status.success(),
        "validate must fail fast when changed Rust fails rustfmt:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out_fmt.stdout),
        String::from_utf8_lossy(&out_fmt.stderr)
    );
    let fmt_report: Value =
        serde_json::from_slice(&out_fmt.stdout).expect("valid JSON fmt failure report");
    assert_eq!(fmt_report["publication_ready"], false);
    assert_eq!(fmt_report["fast_fail_structural_gate"], true);
    assert_eq!(
        fmt_report["readiness"]["blockers"][0]["code"], "LOCAL_PREFLIGHT_FMT_FAILED",
        "unexpected fmt fast-fail JSON: {fmt_report}"
    );
    assert!(
        fmt_report["error"]
            .as_str()
            .unwrap_or("")
            .contains("cargo fmt --all"),
        "missing `cargo fmt --all` recovery hint: {fmt_report}"
    );

    // 3. Format Rust cleanly and re-validate: local preflight passes (no
    //    `fast_fail_structural_gate`), yet `publication_ready` MUST remain `false`
    //    because remote source-CI remains the sole publication authority.
    fs::write(
        worktree.join("src/lib.rs"),
        "pub fn base() -> i32 {\n    3\n}\n",
    )
    .unwrap();
    fixture.review_all_canonical_specs(&worktree, &creds);
    fixture.checkpoint_and_commit(&worktree, &creds, "ckpt-2848-3", "style: formatted rust");

    let out_clean = fixture.run(&worktree, &["validate", "--format", "json"], Some(&creds));
    assert!(
        !out_clean.status.success(),
        "passing local preflight must NEVER grant publication readiness without remote CI proof"
    );
    let clean_report: Value =
        serde_json::from_slice(&out_clean.stdout).expect("valid JSON clean report");
    assert_eq!(clean_report["publication_ready"], false, "{clean_report}");
    assert!(
        clean_report.get("fast_fail_structural_gate").is_none(),
        "clean candidate should pass local preflight and proceed to remote readiness gate: {clean_report}"
    );
}

#[test]
fn local_preflight_wait_for_slot_serializes_before_cargo_fmt_2901() {
    use decapod::core::validate_slot::{ValidateSlotConfig, acquire_slot_blocking};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    let fixture = PreflightFixture::new();
    let creds = fixture.acquire_session("agent-preflight-2901");
    let worktree = fixture.claim_and_ensure_worktree(&creds, "slot-serialized-fmt");

    fixture.run_ok(&worktree, &["govern", "plan", "approve"], Some(&creds));
    fixture.run_ok(
        &worktree,
        &[
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim:fixture-2901",
            "--statement",
            "Slot acquisition serializes local cargo fmt preflight",
            "--falsifier",
            "cargo fmt runs while validation slot 0 is exclusively held",
            "--status",
            "open",
            "--proof-ref",
            "src/lib.rs",
        ],
        Some(&creds),
    );
    // Commit unformatted Rust so local preflight deterministically invokes `cargo fmt`.
    fs::write(
        worktree.join("src/lib.rs"),
        "pub fn   slot_test()->i32{7}\n",
    )
    .unwrap();
    fixture.review_all_canonical_specs(&worktree, &creds);
    fixture.checkpoint_and_commit(&worktree, &creds, "ckpt-2901-1", "feat: unformatted rust");

    let slot_dir = tempfile::tempdir().unwrap();
    let wrapper_dir = tempfile::tempdir().unwrap();
    let stamp_file = wrapper_dir.path().join("cargo-start-ms.txt");
    let real_cargo = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("cargo"))
                .find(|c| c.is_file())
        })
        .expect("real cargo in PATH");

    // Recording wrapper logs monotonic epoch-ms BEFORE exec'ing real cargo.
    let cargo_wrapper = wrapper_dir.path().join("cargo");
    fs::write(
        &cargo_wrapper,
        format!(
            "#!/bin/sh\npython3 -c 'import time; print(int(time.time()*1000))' >> '{}'\nexec '{}' \"$@\"\n",
            stamp_file.display(),
            real_cargo.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cargo_wrapper, fs::Permissions::from_mode(0o755)).unwrap();

    // Acquire exclusive slot 0 before launching `decapod validate --wait-for-slot`.
    let holder_cfg = ValidateSlotConfig {
        slot_dir: slot_dir.path().to_path_buf(),
        max_local_slots: 1,
        wait_for_slot: true,
        timeout: Duration::from_secs(10),
        poll_interval: Duration::from_millis(20),
        status_interval: Duration::from_secs(5),
        repo_root: worktree.display().to_string(),
        branch: "holder/slot-0".to_string(),
    };
    let guard = acquire_slot_blocking(&holder_cfg).unwrap();

    let slot_release_ms = std::sync::Arc::new(std::sync::Mutex::new(0u128));
    let slot_release_ms_bg = std::sync::Arc::clone(&slot_release_ms);
    let release_handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        *slot_release_ms_bg.lock().unwrap() = now_ms;
        drop(guard);
    });

    let orig_path = std::env::var("PATH").unwrap_or_default();
    let wrapped_path = format!("{}:{orig_path}", wrapper_dir.path().display());

    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(&worktree)
        .args([
            "validate",
            "--wait-for-slot",
            "--max-local-slots",
            "1",
            "--format",
            "json",
        ])
        .env("HOME", &fixture.home)
        .env("XDG_CONFIG_HOME", &fixture.xdg)
        .env("DECAPOD_SKIP_VERSION_CHECK", "1")
        .env("DECAPOD_AGENT_ID", &creds.agent_id)
        .env("DECAPOD_SESSION_PASSWORD", &creds.password)
        .env("DECAPOD_VALIDATE_SLOT_DIR", slot_dir.path())
        .env("PATH", &wrapped_path);
    for key in CLEAR_ENVS {
        if *key != "DECAPOD_AGENT_ID" && *key != "DECAPOD_SESSION_PASSWORD" {
            cmd.env_remove(key);
        }
    }
    let out = cmd.bounded_output(Duration::from_secs(60)).unwrap();
    release_handle.join().unwrap();

    assert!(
        !out.status.success(),
        "unformatted Rust must still fail closed after slot wait:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("valid JSON failure report");
    assert_eq!(
        report["readiness"]["blockers"][0]["code"], "LOCAL_PREFLIGHT_FMT_FAILED",
        "expected LOCAL_PREFLIGHT_FMT_FAILED, got: {report}"
    );
    let released_at = *slot_release_ms.lock().unwrap();
    let stamps: Vec<u128> = fs::read_to_string(&stamp_file)
        .expect("wrapper cargo must have executed once after slot release")
        .lines()
        .filter_map(|line| line.trim().parse::<u128>().ok())
        .collect();
    assert_eq!(
        stamps.len(),
        1,
        "cargo fmt must run once, not redundantly: {stamps:?}"
    );
    assert!(
        stamps[0] + 25 >= released_at,
        "cargo fmt started ({}) before validation slot 0 was released ({released_at})",
        stamps[0]
    );
}

#[test]
fn format_blockers_text_deduplicates_repeated_unauthenticated_proofs_2582() {
    use decapod::core::readiness_evidence::{CheckKey, Provider};
    use decapod::core::validation_runtime::{Blocker, format_blockers_text};
    use std::collections::BTreeMap;

    let mut blockers = vec![Blocker::new(
        "SNAPSHOT_UPLOAD_INCOMPLETE",
        "REMOTE_TAGS_UNFETCHED: run 'git fetch origin --tags'",
    )];
    for idx in 1..=39 {
        blockers.push(Blocker {
            code: "REQUIRED_PROOF_NOT_AUTHENTICATED".into(),
            detail: "required current execution has not yet supplied complete authenticated measurements".into(),
            check: Some(CheckKey {
                provider: Provider::GithubActions,
                workflow: "ci".into(),
                job: format!("shard-{idx}"),
                matrix: BTreeMap::new(),
                profile: "default".into(),
            }),
            failure_gate: None,
        });
    }

    let lines = format_blockers_text(&blockers);
    assert_eq!(
        lines.len(),
        2,
        "expected 2 concise lines instead of 40 repeated lines: {lines:?}"
    );
    assert_eq!(
        lines[0],
        "SNAPSHOT_UPLOAD_INCOMPLETE: REMOTE_TAGS_UNFETCHED: run 'git fetch origin --tags'"
    );
    assert!(
        lines[1].starts_with(
            "REQUIRED_PROOF_NOT_AUTHENTICATED (x39 checks; e.g. ci/shard-1, ci/shard-2, ci/shard-3, +36 more): "
        ),
        "unexpected deduplicated summary line: {}",
        lines[1]
    );
}

#[test]
fn remote_validate_releases_local_slot_before_remote_provider_wait_2948() {
    use decapod::core::validate_slot::{
        ValidateSlotConfig, acquire_slot_blocking, list_active_slots,
    };

    let fixture = PreflightFixture::new();
    let creds = fixture.acquire_session("agent-slot-release-2948");
    let worktree = fixture.claim_and_ensure_worktree(&creds, "slot-release-remote-2948");

    fixture.run_ok(&worktree, &["govern", "plan", "approve"], Some(&creds));
    fixture.run_ok(
        &worktree,
        &[
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim:slot-release-2948",
            "--statement",
            "Remote validate drops host-local slot guard before remote readiness polling",
            "--falsifier",
            "Slot 0 remains locked during or after remote validation",
            "--status",
            "open",
            "--proof-ref",
            "src/lib.rs",
        ],
        Some(&creds),
    );
    fs::write(
        worktree.join("src/lib.rs"),
        "pub fn clean() -> i32 {\n    42\n}\n",
    )
    .unwrap();
    fixture.review_all_canonical_specs(&worktree, &creds);
    fixture.checkpoint_and_commit(&worktree, &creds, "ckpt-2948-1", "feat: clean candidate");

    let slot_dir = tempfile::tempdir().unwrap();
    // Run `decapod validate --wait-for-slot --max-local-slots 1 --format json` on this
    // remote-CI configured fixture; it passes local preflight, releases the slot before
    // remote readiness, and exits cleanly when remote origin is unavailable.
    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(&worktree)
        .args([
            "validate",
            "--wait-for-slot",
            "--max-local-slots",
            "1",
            "--format",
            "json",
        ])
        .env("HOME", &fixture.home)
        .env("XDG_CONFIG_HOME", &fixture.xdg)
        .env("DECAPOD_SKIP_VERSION_CHECK", "1")
        .env("DECAPOD_AGENT_ID", &creds.agent_id)
        .env("DECAPOD_SESSION_PASSWORD", &creds.password)
        .env("DECAPOD_VALIDATE_SLOT_DIR", slot_dir.path());
    for key in CLEAR_ENVS {
        if *key != "DECAPOD_AGENT_ID" && *key != "DECAPOD_SESSION_PASSWORD" {
            cmd.env_remove(key);
        }
    }
    let out = cmd.bounded_output(Duration::from_secs(60)).unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "expected JSON output ({e}):\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert_ne!(
        report["fast_fail_structural_gate"], true,
        "clean candidate must pass local preflight and proceed past slot release: {report}"
    );
    assert!(
        list_active_slots(slot_dir.path()).is_empty(),
        "no active local slot should remain held after remote validation phase"
    );

    // Confirm a second validator can immediately acquire slot 0 with max_local_slots=1.
    let second_cfg = ValidateSlotConfig {
        slot_dir: slot_dir.path().to_path_buf(),
        max_local_slots: 1,
        wait_for_slot: true,
        timeout: Duration::from_secs(2),
        poll_interval: Duration::from_millis(20),
        status_interval: Duration::from_secs(5),
        repo_root: worktree.display().to_string(),
        branch: "second/local".to_string(),
    };
    let guard = acquire_slot_blocking(&second_cfg)
        .expect("second local validation must immediately acquire slot 0");
    assert_eq!(guard.metadata.slot_index, 0);
    drop(guard);
}
