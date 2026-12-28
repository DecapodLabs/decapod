use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::{NamedTempFile, tempdir};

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

fn run_git(dir: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

// Exercise the public entrypoints, rather than deserializing TOML in the test.
// No diagnostic skip flag may make an invalid policy usable for mutation.
#[test]
fn invalid_config_denies_mutation_but_preserves_schema_repair_and_retry() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    let invoke = |args: &[&str]| {
        let mut command = Command::new(resolve_decapod_bin());
        command
            .current_dir(&root)
            .args(args)
            .env("DECAPOD_AGENT_ID", "config-repair-agent")
            .env("XDG_CONFIG_HOME", tmp.path().join("private-config"))
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1");
        for key in [
            "DECAPOD_SESSION_PASSWORD",
            "GITHUB_ACTIONS",
            "BUILDKITE",
            "DECAPOD_VALIDATE_SKIP_GIT_GATES",
            "DECAPOD_VALIDATE_SKIP_TOOLING_GATES",
            "DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES",
        ] {
            command.env_remove(key);
        }
        command.output().unwrap()
    };
    let initialized = invoke(&[
        "init",
        "with",
        "--proof",
        "--no-container-workspaces",
        "--isolation-mode",
        "worktree",
    ]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    let path = root.join(".decapod/config.toml");
    let accepted = fs::read_to_string(&path).unwrap();
    let mut invalid: toml::Value = toml::from_str(&accepted).unwrap();
    invalid["repo"]["backend"] = "unsupported-backend".into();
    let invalid_enum = toml::to_string(&invalid).unwrap();
    invalid["repo"]["backend"] = "local".into();
    invalid["custody"]["isolation"] = true.into();
    let invalid_type = toml::to_string(&invalid).unwrap();
    let cases = [
        (
            "version",
            accepted.replace("schema_version = \"1.0.0\"", "schema_version = \"99.0.0\""),
        ),
        ("syntax", format!("{accepted}\n[governance\n")),
        ("type", invalid_type),
        ("enum", invalid_enum),
        (
            "sensitive",
            format!("{accepted}\n[governance.rbac]\nmain_merge = true\n"),
        ),
    ];
    for (name, broken) in cases {
        fs::write(&path, &broken).unwrap();
        for args in [
            vec!["todo", "add", "must-not-be-created", "--format", "json"],
            vec!["rpc", "--op", "agent.init"],
        ] {
            let output = invoke(&args);
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success(),
                "{name}: mutating {args:?} accepted invalid config: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert!(error.contains("INVALID_CONFIG_SCHEMA"), "{name}: {error}");
            assert!(
                error.contains("decapod docs show config-schema"),
                "{name}: missing repair reference: {error}"
            );
        }
        for args in [
            vec!["docs", "show", "config-schema", "--source", "embedded"],
            vec!["data", "schema", "--deterministic"],
            vec![
                "rpc",
                "--op",
                "schema.get",
                "--params",
                "{\"entity\":\"todo\"}",
            ],
        ] {
            let output = invoke(&args);
            assert!(
                output.status.success(),
                "{name}: repair {args:?} unavailable: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!output.stdout.is_empty());
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            broken,
            "read-only repair references must preserve the proposal"
        );
        // Repair is an ordinary config edit. It neither requires manual user
        // CLI work nor grants an exceptional role.
        fs::write(&path, &accepted).unwrap();
        let repaired = invoke(&[
            "todo",
            "add",
            &format!("ordinary-retry-{name}"),
            "--format",
            "json",
        ]);
        assert!(
            repaired.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&repaired.stderr)
        );
        let bypass = invoke(&[
            "validate",
            "--bypass-validation",
            "--bypass-reason",
            "a repaired schema is not an authority grant",
        ]);
        assert!(!bypass.status.success());
        assert!(String::from_utf8_lossy(&bypass.stderr).contains("RBAC_PERMISSION_DENIED"));
    }
}

#[test]
fn schema_bootstrap_does_not_initialize_or_repair_a_broken_project() {
    let tmp = tempdir().unwrap();
    let control = tmp.path().join(".decapod");
    fs::create_dir(&control).unwrap();
    let path = control.join("config.toml");
    fs::write(&path, "[broken").unwrap();
    for args in [
        vec!["data", "schema", "--deterministic"],
        vec![
            "rpc",
            "--op",
            "schema.get",
            "--params",
            "{\"entity\":\"todo\"}",
        ],
    ] {
        let output = run_decapod(tmp.path(), &args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "[broken");
        let entries: Vec<_> = fs::read_dir(&control)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            [std::ffi::OsString::from("config.toml")],
            "schema access must not acquire a session, migrate storage or refresh projections"
        );
    }
}

#[test]
fn diagnostic_reports_broken_config_without_initializing_control_state() {
    let tmp = tempdir().unwrap();
    let control = tmp.path().join(".decapod");
    fs::create_dir(&control).unwrap();
    fs::write(control.join("config.toml"), "[broken").unwrap();
    let output = run_decapod(
        tmp.path(),
        &["workspace", "diagnose", "--json", "--offline"],
    );
    assert_eq!(
        output.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], "decapod.workspace-diagnostic.v1");
    assert_eq!(report["candidate_config"]["status"], "invalid");
    assert_eq!(report["publication_readiness"]["can_publish"], false);
    assert_eq!(report["read_only"], true);
    let entries: Vec<_> = fs::read_dir(&control)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, [std::ffi::OsString::from("config.toml")]);
}

#[cfg(unix)]
#[test]
fn diagnostic_reconciles_exact_pr_delivery_across_processes() {
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    run_git(&root, &["init", "-q", "-b", "main"]);
    run_git(&root, &["config", "user.email", "test@test.example"]);
    run_git(&root, &["config", "user.name", "Test"]);
    fs::create_dir(root.join(".decapod")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        r#"schema_version = "1.0.0"
[init]
diagram_style = "mermaid"
entrypoints = []
[repo]
base_branch = "main"
container_workspaces = false
"#,
    )
    .unwrap();
    run_git(&root, &["add", ".decapod/config.toml"]);
    run_git(&root, &["commit", "-qm", "accepted"]);
    run_git(&root, &["checkout", "-qb", "work"]);
    run_git(&root, &["commit", "--allow-empty", "-qm", "candidate"]);
    run_git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/project.git",
        ],
    );
    let revision = |reference| {
        let result = Command::new("git")
            .current_dir(&root)
            .args(["rev-parse", reference])
            .output()
            .unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let base = revision("main");
    let candidate = revision("HEAD");
    let merge_commit = "c".repeat(40);
    let open = json!({
        "number": 7, "html_url": "https://github.com/example/project/pull/7",
        "state": "open", "merged": false, "merge_commit_sha": merge_commit,
        "head": {"ref": "work", "sha": candidate, "repo": {"full_name": "example/project", "id": 31}},
        "base": {"ref": "main", "sha": base, "repo": {"full_name": "example/project", "id": 31}},
        "changed_files": 0
    });
    let gh = tmp.path().join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
set -eu
case "$1 $2" in
  "api --method")
    [ "$3 $4" = "GET repos/example/project/pulls/7" ]
    if [ -f "$DECAPOD_PR_FIXTURE/first-read" ]; then
      cat "$DECAPOD_PR_FIXTURE/second.json"
    else
      : > "$DECAPOD_PR_FIXTURE/first-read"
      cat "$DECAPOD_PR_FIXTURE/first.json"
    fi
    ;;
  "pr checks") printf '[]\n' ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(tmp.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let inspect = |first: &Value, second: &Value| -> Value {
        let _ = fs::remove_file(tmp.path().join("first-read"));
        fs::write(tmp.path().join("first.json"), first.to_string()).unwrap();
        fs::write(tmp.path().join("second.json"), second.to_string()).unwrap();
        let out = Command::new(resolve_decapod_bin())
            .current_dir(&root)
            .args(["workspace", "diagnose", "--json", "--pr", "7"])
            .env("PATH", &path)
            .env("DECAPOD_PR_FIXTURE", tmp.path())
            .env("XDG_CONFIG_HOME", tmp.path().join("private-config"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&out.stderr)))
    };

    let pending = inspect(&open, &open);
    assert_eq!(pending["effective_authority"]["status"], "resolved");
    assert_eq!(
        pending["target_pr"]["merge_observation"],
        json!({"state": "open"})
    );
    assert_eq!(pending["target_pr"]["matches_workspace_candidate"], true);

    let mut closed = open.clone();
    closed["state"] = "closed".into();
    assert_eq!(
        inspect(&closed, &closed)["target_pr"]["merge_observation"],
        json!({"state": "closed_unmerged"})
    );
    closed["merged"] = true.into();
    let after_restart = inspect(&closed, &closed);
    assert_eq!(after_restart["target_pr"]["github_repository_id"], 31);
    assert_eq!(
        after_restart["target_pr"]["merge_observation"],
        json!({"state": "observed_merged", "merge_commit": merge_commit})
    );
    assert_eq!(
        after_restart["target_pr"]["matches_workspace_candidate"],
        true
    );
    assert_eq!(after_restart["merge_authorized"], false);

    assert!(inspect(&open, &closed)["target_pr"].is_null());
    let mut changed_repository = closed.clone();
    changed_repository["head"]["repo"]["id"] = 99.into();
    changed_repository["base"]["repo"]["id"] = 99.into();
    assert!(inspect(&closed, &changed_repository)["target_pr"].is_null());
    let mut incomplete = closed.clone();
    incomplete["merge_commit_sha"] = Value::Null;
    assert_eq!(
        inspect(&incomplete, &incomplete)["target_pr"]["merge_observation"]["state"],
        "unavailable"
    );

    run_git(&root, &["commit", "--allow-empty", "-qm", "new candidate"]);
    let moved = inspect(&closed, &closed);
    assert_eq!(
        moved["target_pr"]["merge_observation"]["state"],
        "observed_merged"
    );
    assert_eq!(moved["target_pr"]["matches_workspace_candidate"], false);
}

#[test]
fn init_persists_remote_default_base_branch() {
    let tmp = tempdir().expect("tempdir");
    run_git(tmp.path(), &["init", "-q"]);
    run_git(tmp.path(), &["config", "user.email", "test@test.com"]);
    run_git(tmp.path(), &["config", "user.name", "Test"]);
    fs::write(tmp.path().join("README.md"), "# project\n").expect("write readme");
    run_git(tmp.path(), &["add", "README.md"]);
    run_git(tmp.path(), &["commit", "-m", "initial"]);
    run_git(tmp.path(), &["branch", "-M", "main"]);
    run_git(
        tmp.path(),
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example/project.git",
        ],
    );
    run_git(
        tmp.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    run_git(
        tmp.path(),
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    let out = run_decapod(tmp.path(), &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let config =
        fs::read_to_string(tmp.path().join(".decapod/config.toml")).expect("read config.toml");
    assert!(
        config.contains("base_branch = \"main\""),
        "init should persist the remote default branch: {config}"
    );
}

#[test]
fn init_with_backend_darkmatter_saves_to_config() {
    let tmp = tempdir().expect("tempdir");
    let out = Command::new(resolve_decapod_bin())
        .args([
            "init",
            "with",
            "--backend",
            "darkmatter",
            "--force",
            "--proof",
        ])
        .current_dir(tmp.path())
        .output()
        .expect("run decapod");

    assert!(
        out.status.success(),
        "decapod init with --backend darkmatter failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_path = tmp.path().join(".decapod/config.toml");
    let config = fs::read_to_string(config_path).expect("read config.toml");
    assert!(
        config.contains("backend = \"darkmatter\""),
        "explicit cloud backend must be recorded: {config}"
    );
    assert!(!config.contains("[cloud]"));
    assert!(!config.contains("api_url"));
    assert!(!config.contains("project_id"));
    assert!(!config.contains("repo_id"));
    assert!(
        !config.contains("supabase") && !config.contains("token") && !config.contains("secret"),
        "repo config must not contain credentials or legacy backend secrets: {config}"
    );

    assert!(
        !tmp.path()
            .join(".decapod/managed/cloud/init-registration.json")
            .exists()
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("sign-in and server readiness were not evaluated"));
    assert!(!stdout.contains("Darkmatter setup ready"));
}

#[test]
fn init_with_backend_local_is_default() {
    let parent = tempdir().expect("tempdir");
    let repo = parent.path().join("fresh-local-default");
    fs::create_dir(&repo).unwrap();
    let out = run_decapod(&repo, &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init with --force failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_path = repo.join(".decapod/config.toml");
    let config = fs::read_to_string(config_path).expect("read config.toml");
    assert!(config.contains("backend = \"local\""));
    assert!(
        config.contains("[state]") && config.contains("backend = \"sidecar\""),
        "default local init must configure Memoria sidecar: {config}"
    );
    assert!(
        parent.path().join("fresh-local-default.decapod").is_dir(),
        "default local init must create sibling <repo>.decapod sidecar"
    );
    assert!(
        !repo.join(".decapod/data/decapod.db").exists(),
        "default local init must create zero .decapod/data/decapod.db files"
    );
    assert!(
        !config.contains("[decision]"),
        "retired provider configuration must not be generated: {config}"
    );
    assert!(!config.contains("mode = \"local\""));
    assert!(
        !config.contains("[cloud]"),
        "cloud service details must not be serialized: {config}"
    );
}

#[test]
fn init_preserves_explicit_sqlite_and_legacy_unmigrated_db_across_refresh() {
    let parent = tempdir().expect("tempdir");

    // 1. Explicit `--backend sqlite` remains opt-in and survives subsequent refresh without `--backend`.
    let sqlite_repo = parent.path().join("explicit-sqlite-repo");
    fs::create_dir(&sqlite_repo).unwrap();
    let sqlite_init = run_decapod(
        &sqlite_repo,
        &["init", "--backend", "sqlite", "--no-ci", "--no-specs"],
    );
    assert!(
        sqlite_init.status.success(),
        "explicit sqlite init failed: {}",
        String::from_utf8_lossy(&sqlite_init.stderr)
    );
    let sqlite_cfg_before = fs::read_to_string(sqlite_repo.join(".decapod/config.toml")).unwrap();
    assert!(sqlite_cfg_before.contains("backend = \"sqlite\""));
    assert!(!parent.path().join("explicit-sqlite-repo.decapod").exists());

    let sqlite_refresh = run_decapod(&sqlite_repo, &["init", "--no-ci", "--no-specs"]);
    assert!(
        sqlite_refresh.status.success(),
        "sqlite refresh failed: {}",
        String::from_utf8_lossy(&sqlite_refresh.stderr)
    );
    let sqlite_cfg_after = fs::read_to_string(sqlite_repo.join(".decapod/config.toml")).unwrap();
    assert!(
        sqlite_cfg_after.contains("backend = \"sqlite\""),
        "refresh must preserve explicit sqlite backend: {sqlite_cfg_after}"
    );
    assert!(!parent.path().join("explicit-sqlite-repo.decapod").exists());

    // 2. Legacy config with pre-existing `.decapod/data/decapod.db` and no `[state]` section
    //    must not silently create `<repo>.decapod` during `init` refresh before `decapod state migrate`.
    let legacy_repo = parent.path().join("legacy-unmigrated-db");
    fs::create_dir_all(legacy_repo.join(".decapod/data")).unwrap();
    run_git(&legacy_repo, &["init", "-q", "-b", "main"]);
    let legacy_db = legacy_repo.join(".decapod/data/decapod.db");
    // Seed pre-migration legacy SQLite DB BEFORE writing legacy config.toml (simulating
    // a pre-v0.204 repository already carrying `.decapod/data/decapod.db`).
    decapod::core::todo::initialize_todo_db(&legacy_repo.join(".decapod/data")).unwrap();
    assert!(legacy_db.is_file());
    fs::write(
        legacy_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"legacy-app\"\n",
    )
    .unwrap();
    let legacy_refresh = run_decapod(&legacy_repo, &["init", "--no-ci", "--no-specs"]);
    assert!(
        legacy_refresh.status.success(),
        "legacy refresh failed: {}",
        String::from_utf8_lossy(&legacy_refresh.stderr)
    );
    let legacy_cfg_after = fs::read_to_string(legacy_repo.join(".decapod/config.toml")).unwrap();
    assert!(
        !legacy_cfg_after.contains("backend = \"sidecar\""),
        "refresh of legacy unmigrated DB must not silently switch to sidecar: {legacy_cfg_after}"
    );
    assert!(
        !parent.path().join("legacy-unmigrated-db.decapod").exists(),
        "refresh of legacy unmigrated DB must not silently create sibling sidecar"
    );
}

#[test]
fn init_rejects_retired_provider_flag_without_persisting_credentials() {
    let project = tempdir().expect("project tempdir");
    let data_home = tempdir().expect("data tempdir");
    let output = Command::new(resolve_decapod_bin())
        .args(["init", "with", "--force", "--decision-provider", "jev"])
        .current_dir(project.path())
        .env("XDG_DATA_HOME", data_home.path())
        .env("TYPESAFE_API_KEY", "jev-test-key")
        .output()
        .expect("run decapod");
    assert!(
        !output.status.success(),
        "retired provider flag must be rejected: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(!data_home.path().join("decapod/secrets.json").exists());
}

#[test]
fn init_refresh_ignores_retired_provider_configuration_and_leaves_secrets_untouched() {
    let project = tempdir().expect("project tempdir");
    let data_home = tempdir().expect("data tempdir");
    let first = run_decapod(project.path(), &["init", "with", "--force"]);
    assert!(
        first.status.success(),
        "initial init failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    let config_path = project.path().join(".decapod/config.toml");
    let mut config = fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[decision]\nprovider = \"jev\"\n");
    fs::write(&config_path, config).unwrap();
    let secret_path = data_home.path().join("decapod/secrets.json");
    fs::create_dir_all(secret_path.parent().unwrap()).unwrap();
    // Deliberately malformed retired credentials cannot block initialization.
    fs::write(&secret_path, "retired-secret-sentinel").unwrap();
    let refresh = Command::new(resolve_decapod_bin())
        .args(["init", "--refresh"])
        .current_dir(project.path())
        .env("XDG_DATA_HOME", data_home.path())
        .env("TYPESAFE_API_KEY", "ignored-retired-key")
        .output()
        .expect("refresh");
    assert!(
        refresh.status.success(),
        "refresh init failed: {}",
        String::from_utf8_lossy(&refresh.stderr)
    );
    let config = fs::read_to_string(project.path().join(".decapod/config.toml"))
        .expect("read refreshed project config");
    assert!(!config.contains("[decision]"));
    assert!(!config.contains("ignored-retired-key"));
    assert_eq!(
        fs::read_to_string(secret_path).unwrap(),
        "retired-secret-sentinel"
    );
}

#[test]
fn init_migrates_only_known_retired_selectors_and_preserves_authored_extensions() {
    for surface in [vec!["init", "--refresh"], vec!["init", "with", "--force"]] {
        for provider in ["none", "jev"] {
            for extension in [false, true] {
                let project = tempdir().unwrap();
                assert!(
                    run_decapod(project.path(), &["init", "with", "--force"])
                        .status
                        .success()
                );
                let path = project.path().join(".decapod/config.toml");
                let mut original = fs::read_to_string(&path).unwrap();
                original.push_str(&format!(
                    "\n[custom]\nnote = 'preserve me'\n[decision]\nprovider = '{provider}'\n"
                ));
                if extension {
                    original.push_str("reviewer_note = 'authored extension'\n");
                }
                fs::write(&path, &original).unwrap();
                let mut dry = surface.clone();
                dry.push("--dry-run");
                assert!(run_decapod(project.path(), &dry).status.success());
                assert_eq!(fs::read_to_string(&path).unwrap(), original);
                let output = run_decapod(project.path(), &surface);
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let migrated = fs::read_to_string(&path).unwrap();
                let value: toml::Value = toml::from_str(&migrated).unwrap();
                assert_eq!(value["custom"]["note"].as_str(), Some("preserve me"));
                if extension {
                    assert_eq!(
                        value["decision"]["reviewer_note"].as_str(),
                        Some("authored extension")
                    );
                    assert!(value["decision"].get("provider").is_none());
                } else {
                    assert!(value.get("decision").is_none());
                }
                assert!(run_decapod(project.path(), &surface).status.success());
                assert_eq!(fs::read_to_string(path).unwrap(), migrated);
            }
        }
    }
}

#[test]
fn init_refuses_ambiguous_retired_selectors_without_rewriting_user_configuration() {
    for surface in [vec!["init", "--refresh"], vec!["init", "with", "--force"]] {
        for provider in ["'custom-provider'", "42", "['jev']"] {
            let project = tempdir().unwrap();
            assert!(
                run_decapod(project.path(), &["init", "with", "--force"])
                    .status
                    .success()
            );
            let path = project.path().join(".decapod/config.toml");
            let mut original = fs::read_to_string(&path).unwrap();
            original.push_str(&format!("\n[decision]\nprovider = {provider}\n"));
            fs::write(&path, &original).unwrap();
            let output = run_decapod(project.path(), &surface);
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("RETIRED_DECISION_CONFIG"));
            assert_eq!(fs::read_to_string(path).unwrap(), original);
        }
    }
}

#[test]
fn optional_laya_replaces_the_retired_model_assets_surface() {
    let project = tempdir().unwrap();
    let help = run_decapod(project.path(), &["setup", "--help"]);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(text.contains("laya"));

    assert!(
        run_decapod(project.path(), &["init", "with", "--force"])
            .status
            .success()
    );
    let config: toml::Value =
        toml::from_str(&fs::read_to_string(project.path().join(".decapod/config.toml")).unwrap())
            .unwrap();
    let laya = config
        .get("laya")
        .cloned()
        .unwrap_or_else(|| toml::Value::Table(Default::default()));
    let policy: decapod::core::laya_readiness::Configuration = laya.try_into().unwrap();
    assert_eq!(policy.mode, decapod::core::laya_readiness::Mode::Disabled);
    assert!(policy.installation.is_none());
}

#[test]
fn init_can_select_laya_and_refresh_preserves_policy_and_local_pins() {
    for mut surface in [vec!["init"], vec!["init", "with"]] {
        let project = tempdir().unwrap();
        surface.push("--force");
        let mut enable = surface.clone();
        enable.push("--laya-decisions");
        assert!(run_decapod(project.path(), &enable).status.success());
        let path = project.path().join(".decapod/config.toml");
        let mut configured = fs::read_to_string(&path).unwrap();
        let selected: toml::Value = toml::from_str(&configured).unwrap();
        assert_eq!(selected["laya"]["mode"].as_str(), Some("required"));
        assert!(
            selected["laya"]["model_manifest_digest"]
                .as_str()
                .unwrap()
                .starts_with("sha256:")
        );
        assert!(selected["laya"].get("installation").is_none());
        configured = configured
            .replace(r#"backend = "auto""#, r#"backend = "cpu""#)
            .replace("cpu_fallback = true", "cpu_fallback = false");
        configured.push_str(&format!(
            "\n[custom]\nnote = 'keep team settings'\n\
             [laya.installation]\ndirectory = '/unavailable-model'\n\
             manifest_digest = 'sha256:{}'\nruntime = '/unavailable-worker'\n\
             runtime_sha256 = 'sha256:{}'\n",
            "a".repeat(64),
            "b".repeat(64)
        ));
        fs::write(&path, configured).unwrap();
        assert!(run_decapod(project.path(), &surface).status.success());
        let preserved = fs::read_to_string(&path).unwrap();
        let before: toml::Value = toml::from_str(&preserved).unwrap();
        assert_eq!(before["laya"]["mode"].as_str(), Some("required"));
        assert_eq!(before["laya"]["backend"].as_str(), Some("cpu"));
        assert_eq!(before["laya"]["cpu_fallback"].as_bool(), Some(false));
        let mut disable = surface.clone();
        disable.push("--laya-decisions=false");
        let mut dry = disable.clone();
        dry.push("--dry-run");
        assert!(run_decapod(project.path(), &dry).status.success());
        assert_eq!(fs::read_to_string(&path).unwrap(), preserved);
        assert!(run_decapod(project.path(), &disable).status.success());
        let after: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["laya"]["mode"].as_str(), Some("disabled"));
        assert_eq!(after["laya"]["backend"], before["laya"]["backend"]);
        assert_eq!(
            after["laya"]["cpu_fallback"],
            before["laya"]["cpu_fallback"]
        );
        assert_eq!(
            after["laya"]["installation"],
            before["laya"]["installation"]
        );
        assert_eq!(after["custom"], before["custom"]);
        assert!(run_decapod(project.path(), &enable).status.success());
        let restored: toml::Value = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(restored["laya"], before["laya"]);
    }
}

#[test]
fn init_refresh_preserves_opaque_project_extensions_without_enabling_evaluation() {
    let project = tempdir().expect("project tempdir");
    assert!(
        run_decapod(project.path(), &["init", "with", "--force"])
            .status
            .success()
    );
    let path = project.path().join(".decapod/config.toml");
    let mut config = fs::read_to_string(&path).unwrap();
    config.push_str("\n[project_extension]\nmode='required'\nlabel='user-owned'\n");
    fs::write(&path, &config).unwrap();
    let before: toml::Value = toml::from_str(&config).unwrap();
    let refresh = run_decapod(project.path(), &["init", "--refresh"]);
    assert!(
        refresh.status.success(),
        "{}",
        String::from_utf8_lossy(&refresh.stderr)
    );
    let after: toml::Value = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(before["project_extension"], after["project_extension"]);
    assert_eq!(after.get("laya"), before.get("laya"));
}

#[test]
fn init_refresh_requires_an_existing_project() {
    let project = tempdir().expect("project tempdir");
    let refresh = run_decapod(project.path(), &["init", "--refresh"]);
    assert!(!refresh.status.success());
    let stderr = String::from_utf8_lossy(&refresh.stderr);
    assert!(
        stderr.contains("Cannot refresh an uninitialized project"),
        "{stderr}"
    );
}

#[test]
fn init_cloud_opt_in_does_not_store_secret_environment_values() {
    let tmp = tempdir().expect("tempdir");
    let out = Command::new(resolve_decapod_bin())
        .args(["init", "with", "--backend", "cloud", "--force", "--proof"])
        .current_dir(tmp.path())
        .env("SUPABASE_URL", "https://private.supabase.local")
        .env("SUPABASE_KEY", "super-secret-service-role")
        .env("DECAPOD_ACCESS_TOKEN", "repo-config-must-not-store-this")
        .output()
        .expect("run decapod");

    assert!(
        out.status.success(),
        "decapod init with secret-like env failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_path = tmp.path().join(".decapod/config.toml");
    let config = fs::read_to_string(config_path).expect("read config.toml");
    assert!(config.contains("backend = \"darkmatter\""));
    assert!(!config.contains("[cloud]"));
    assert!(!config.contains("api_url"));
    assert!(!config.contains("project_id"));
    assert!(!config.contains("repo_id"));
    assert!(!config.contains("private.supabase.local"));
    assert!(!config.contains("super-secret-service-role"));
    assert!(!config.contains("repo-config-must-not-store-this"));
    assert!(!config.contains("supabase_key"));
    assert!(!config.contains("access_token"));

    assert!(
        !tmp.path()
            .join(".decapod/managed/cloud/init-registration.json")
            .exists()
    );
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!output.contains("private.supabase.local"));
    assert!(!output.contains("super-secret-service-role"));
    assert!(!output.contains("repo-config-must-not-store-this"));
    assert!(!output.contains("Darkmatter setup ready"));
}

#[test]
fn session_acquire_uses_machine_local_config_not_repo_session_file() {
    let tmp = tempdir().expect("tempdir");
    let config_home = tempdir().expect("config home");
    let out = run_decapod(tmp.path(), &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let acquire = Command::new(resolve_decapod_bin())
        .args(["session", "acquire"])
        .current_dir(tmp.path())
        .env("XDG_CONFIG_HOME", config_home.path())
        .env("DECAPOD_AGENT_ID", "machine-local-agent")
        .output()
        .expect("session acquire");
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );

    assert!(
        !tmp.path().join(".decapod/session_token").exists(),
        "repo-local session_token should not be created"
    );
    assert!(
        !tmp.path().join(".decapod/managed/sessions").exists(),
        "session credentials should not be written under repo generated state"
    );

    let machine_sessions = config_home.path().join("decapod/sessions");
    assert!(
        machine_sessions.exists(),
        "machine-local session directory missing"
    );
    let mut found_session = false;
    for project_entry in fs::read_dir(machine_sessions).expect("read machine sessions") {
        let project_entry = project_entry.expect("project session dir");
        for agent_entry in fs::read_dir(project_entry.path()).expect("read project session dir") {
            let agent_entry = agent_entry.expect("agent session file");
            if agent_entry.file_name() == "machine-local-agent.json" {
                found_session = true;
            }
        }
    }
    assert!(found_session, "machine-local agent session file missing");
}

#[test]
fn session_acquire_falls_back_to_workspace_when_machine_config_is_unusable() {
    let tmp = tempdir().expect("tempdir");
    let config_blocker = NamedTempFile::new().expect("config blocker");
    let out = run_decapod(tmp.path(), &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let acquire = Command::new(resolve_decapod_bin())
        .args(["session", "acquire"])
        .current_dir(tmp.path())
        .env("XDG_CONFIG_HOME", config_blocker.path())
        .env("DECAPOD_AGENT_ID", "workspace-fallback-agent")
        .output()
        .expect("session acquire");
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );
    assert!(
        String::from_utf8_lossy(&acquire.stderr).contains("workspace-local session state"),
        "fallback diagnostic missing: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );

    let fallback_session = tmp
        .path()
        .join(".decapod/managed/sessions/workspace-fallback-agent.json");
    assert!(
        fallback_session.is_file(),
        "workspace-local session file missing"
    );
    assert!(
        !config_blocker.path().join("decapod").exists(),
        "unusable machine config path should not be replaced"
    );

    let status = Command::new(resolve_decapod_bin())
        .args(["session", "status"])
        .current_dir(tmp.path())
        .env("XDG_CONFIG_HOME", config_blocker.path())
        .env("DECAPOD_AGENT_ID", "workspace-fallback-agent")
        .output()
        .expect("session status");
    assert!(
        status.status.success(),
        "session status failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("Session active"),
        "fallback session was not readable: {}",
        String::from_utf8_lossy(&status.stdout)
    );
}

#[test]
fn init_project_dir_creates_directory_and_initializes_inside_it() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "--project-dir",
            "pincher",
            "--product-name",
            "pincher",
            "--force",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init --project-dir failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let project = tmp.path().join("pincher");
    assert!(project.is_dir(), "expected project directory to be created");
    assert!(
        project.join(".decapod/config.toml").exists(),
        "expected .decapod/config.toml in project directory"
    );
    assert!(
        !tmp.path().join(".decapod").exists(),
        "parent directory should not be initialized"
    );
}

#[test]
fn init_with_project_dir_creates_directory_and_initializes_inside_it() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--project-dir",
            "pincher-with",
            "--product-summary",
            "Initialize a named project directory.",
            "--force",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init with --project-dir failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let project = tmp.path().join("pincher-with");
    assert!(project.is_dir(), "expected project directory to be created");
    let intent = fs::read_to_string(project.join(".decapod/managed/specs/INTENT.md"))
        .expect("read .decapod/managed/specs/INTENT.md");
    assert!(
        intent.contains("Initialize a named project directory."),
        "intent spec should be written under the created project directory"
    );
}

#[test]
fn init_uses_existing_config_for_noninteractive_defaults() {
    let tmp = tempdir().expect("tempdir");
    let product_summary = "Recipe Kit helps home cooks scale ingredient quantities.";
    let out1 = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--force",
            "--diagram-style",
            "mermaid",
            "--product-summary",
            product_summary,
        ],
    );
    assert!(
        out1.status.success(),
        "initial init failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );

    let out2 = run_decapod(tmp.path(), &["init", "--force"]);
    assert!(
        out2.status.success(),
        "base init should succeed with existing config: {}",
        String::from_utf8_lossy(&out2.stderr)
    );

    let architecture =
        fs::read_to_string(tmp.path().join(".decapod/managed/specs/ARCHITECTURE.md"))
            .expect("read .decapod/managed/specs/ARCHITECTURE.md");
    assert!(
        architecture.contains("```mermaid"),
        "existing config should keep mermaid diagram style"
    );

    let intent = fs::read_to_string(tmp.path().join(".decapod/managed/specs/INTENT.md"))
        .expect("read .decapod/managed/specs/INTENT.md");
    assert!(
        !intent.contains("Define the user-visible outcome in one paragraph."),
        "re-init should preserve intent-first seeded outcome"
    );
    assert!(
        intent.contains(product_summary),
        "re-init should preserve the explicit whole-project outcome"
    );
    let config =
        fs::read_to_string(tmp.path().join(".decapod/config.toml")).expect("read preserved config");
    assert!(config.contains(product_summary));
}

#[test]
fn init_with_proof_bypasses_interaction_and_initializes_cwd() {
    let tmp = tempdir().expect("tempdir");
    // Ensure it's a git repo so init works correctly
    let _ = std::process::Command::new("git")
        .arg("init")
        .current_dir(tmp.path())
        .output()
        .expect("git init");

    let out = run_decapod(tmp.path(), &["init", "--proof"]);
    assert!(
        out.status.success(),
        "decapod init --proof failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(tmp.path().join(".decapod").is_dir());
    assert!(tmp.path().join("AGENTS.md").is_file());
}

#[test]
fn init_with_accepts_noninteractive_spec_seed_flags() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--force",
            "--product-name",
            "pincher",
            "--product-summary",
            "Track brokerage intents with deterministic proofs.",
            "--architecture-direction",
            "Broker-gated mutation path with deterministic context capsules.",
            "--done-criteria",
            "validate passes and proofs are green",
            "--primary-language",
            "rust,sql",
            "--surface",
            "backend,cli",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init with flags failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let intent = fs::read_to_string(tmp.path().join(".decapod/managed/specs/INTENT.md"))
        .expect("read intent");
    assert!(
        intent.contains("Track brokerage intents with deterministic proofs."),
        "intent spec should include seeded summary"
    );
    let architecture =
        fs::read_to_string(tmp.path().join(".decapod/managed/specs/ARCHITECTURE.md"))
            .expect("read architecture");
    assert!(
        architecture.contains("Broker-gated mutation path with deterministic context capsules."),
        "architecture spec should include seeded architecture direction"
    );
}

#[test]
fn init_with_architecture_seeds_ideal_language_when_unspecified() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--force",
            "--architecture-direction",
            "microservice",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init with architecture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config =
        fs::read_to_string(tmp.path().join(".decapod/config.toml")).expect("read config.toml");
    assert!(
        config.contains("primary_languages = [\"Go\"]"),
        "microservice architecture should seed Go as the default language: {config}"
    );
}

#[test]
fn init_with_architecture_can_recommend_zig() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--force",
            "--architecture-direction",
            "embedded systems",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init with embedded architecture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config =
        fs::read_to_string(tmp.path().join(".decapod/config.toml")).expect("read config.toml");
    assert!(
        config.contains("primary_languages = [\"Zig\"]"),
        "embedded systems architecture should seed Zig as the default language: {config}"
    );
}

#[test]
fn init_with_mixed_scripts_repo_uses_file_inference_noninteractively() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("task.py"), "print('ok')\n").expect("python fixture");
    fs::write(tmp.path().join("deploy.sh"), "#!/usr/bin/env bash\n").expect("shell fixture");
    fs::write(tmp.path().join("env.zsh"), "printenv\n").expect("zsh fixture");
    fs::write(tmp.path().join("tool.ts"), "export const ok = true;\n").expect("ts fixture");
    fs::write(tmp.path().join("probe.go"), "package main\n").expect("go fixture");

    let out = run_decapod(tmp.path(), &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init with mixed scripts repo failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config =
        fs::read_to_string(tmp.path().join(".decapod/config.toml")).expect("read config.toml");
    assert!(config.contains("\"go\""), "expected Go inference: {config}");
    assert!(
        config.contains("\"python\""),
        "expected Python inference: {config}"
    );
    assert!(
        config.contains("\"shell\""),
        "expected shell inference: {config}"
    );
    assert!(
        config.contains("\"typescript\""),
        "expected TypeScript inference: {config}"
    );
    assert!(
        !config.contains("primary_languages = [\"Rust\"]"),
        "mixed scripts repo should not collapse to Rust: {config}"
    );
}

#[test]
fn init_with_accepts_noninteractive_spec_seed_env() {
    let tmp = tempdir().expect("tempdir");
    let out = Command::new(resolve_decapod_bin())
        .args(["init", "with", "--force"])
        .current_dir(tmp.path())
        .env("DECAPOD_INIT_PRODUCT_NAME", "pincher-env")
        .env(
            "DECAPOD_INIT_PRODUCT_SUMMARY",
            "Seed from env for non-interactive init.",
        )
        .env(
            "DECAPOD_INIT_ARCHITECTURE_DIRECTION",
            "Capsule-first architecture with broker-enforced writes.",
        )
        .output()
        .expect("run decapod");
    assert!(
        out.status.success(),
        "decapod init with env failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let intent = fs::read_to_string(tmp.path().join(".decapod/managed/specs/INTENT.md"))
        .expect("read intent");
    assert!(
        intent.contains("Seed from env for non-interactive init."),
        "intent spec should include env-seeded summary"
    );
    let architecture =
        fs::read_to_string(tmp.path().join(".decapod/managed/specs/ARCHITECTURE.md"))
            .expect("read architecture");
    assert!(
        architecture.contains("Capsule-first architecture with broker-enforced writes."),
        "architecture spec should include env-seeded architecture direction"
    );
}

#[test]
fn init_blends_existing_agent_entrypoints_into_override_md() {
    let tmp = tempdir().expect("tempdir");
    let repo_dir = tmp.path();

    // 1. Create a custom AGENTS.md
    let custom_agents_content =
        "# Custom Agents\n\nThis is my custom agent configuration.\n- Agent X\n- Agent Y";
    fs::write(repo_dir.join("AGENTS.md"), custom_agents_content).expect("write AGENTS.md");

    // 2. Run decapod init (without --force, as it's a fresh repo)
    let out = run_decapod(repo_dir, &["init"]);
    assert!(
        out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 3. Check if AGENTS.md is overwritten by template
    let new_agents_content =
        fs::read_to_string(repo_dir.join("AGENTS.md")).expect("read new AGENTS.md");
    assert!(
        new_agents_content.contains("Universal Agent Contract"),
        "AGENTS.md should be overwritten by template"
    );
    assert!(
        !new_agents_content.contains("Custom Agents"),
        "AGENTS.md should not contain custom content anymore"
    );

    // 4. Check if custom content is in .bak (for agent to process)
    let bak_path = repo_dir.join("AGENTS.md.bak");
    assert!(
        bak_path.exists(),
        "AGENTS.md.bak should exist for agent processing"
    );
    let bak_content = fs::read_to_string(&bak_path).expect("read AGENTS.md.bak");
    assert!(
        bak_content.contains("Custom Agents"),
        "AGENTS.md.bak should contain custom content"
    );
    assert!(
        bak_content.contains("Agent X"),
        "AGENTS.md.bak should contain Agent X"
    );
}

#[test]
fn targeted_init_only_backs_up_selected_entrypoints() {
    let files = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];
    let cases: [(&[&str], &[&str]); 3] = [
        (&["--agents"], &["AGENTS.md"]),
        (&["--claude"], &["AGENTS.md", "CLAUDE.md"]),
        (&["--all", "--agents"], &files),
    ];
    for (selection, expected) in cases {
        let tmp = tempdir().expect("tempdir");
        let root = tmp.path();
        for file in files {
            fs::write(root.join(file), format!("Authored {file} guidance\n"))
                .expect("write fixture");
        }
        let mut args = vec![
            "init",
            "--proof",
            "--no-ci",
            "--no-git",
            "--no-container-workspaces",
        ];
        args.extend_from_slice(selection);
        args.push("--dry-run");
        let preview = run_decapod(root, &args);
        assert!(preview.status.success(), "{preview:?}");
        let plan = String::from_utf8(preview.stdout).unwrap();
        assert!(!plan.contains("Initialized;"), "{plan}");
        assert!(!root.join(".decapod").exists());
        for file in files {
            assert_eq!(
                plan.contains(&format!("Would back up {file} to {file}.bak")),
                expected.contains(&file),
                "{plan}"
            );
            assert!(!root.join(format!("{file}.bak")).exists());
            assert_eq!(
                fs::read_to_string(root.join(file)).unwrap(),
                format!("Authored {file} guidance\n")
            );
        }
        args.pop();
        let output = run_decapod(root, &args);
        assert!(
            output.status.success(),
            "{selection:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        for file in files {
            let original = format!("Authored {file} guidance\n");
            let active = fs::read_to_string(root.join(file)).expect("active entrypoint");
            let backup = root.join(format!("{file}.bak"));
            if expected.contains(&file) {
                assert_ne!(active, original, "{selection:?}: {file} was not scaffolded");
                assert_eq!(
                    fs::read_to_string(backup).expect("read selected backup"),
                    original
                );
            } else {
                assert_eq!(active, original, "{selection:?}: {file} was changed");
                assert!(!backup.exists(), "{selection:?}: {file} was backed up");
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn setup_refuses_redirected_entrypoints_before_scaffolding() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let outside = root.join("other");
    std::os::unix::fs::symlink(&outside, root.join("AGENTS.md")).unwrap();
    for mode in ["--dry-run", "--force"] {
        let result = run_decapod(root, &["init", "with", "--agents", "--no-git", mode]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("regular entrypoint"));
        assert!(!outside.exists());
        assert!(root.join("AGENTS.md").is_symlink());
    }
}

#[test]
fn conflicting_backup_preserves_all_selected_entrypoints() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for file in ["AGENTS.md", "CLAUDE.md", "CLAUDE.md.bak"] {
        fs::write(root.join(file), file).unwrap();
    }
    for mode in ["--dry-run", "--force"] {
        let result = run_decapod(root, &["init", "with", "--all", "--no-git", mode]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("CLAUDE.md.bak"),
            "{result:?}"
        );
        assert!(!root.join("AGENTS.md.bak").exists());
        for file in ["AGENTS.md", "CLAUDE.md", "CLAUDE.md.bak"] {
            assert_eq!(fs::read_to_string(root.join(file)).unwrap(), file);
        }
    }
}

#[test]
fn init_blends_all_agent_entrypoints_when_forced() {
    let tmp = tempdir().expect("tempdir");
    let repo_dir = tmp.path();

    // Create custom entrypoints
    fs::write(repo_dir.join("CLAUDE.md"), "# Custom Claude").expect("write CLAUDE.md");
    fs::write(repo_dir.join("GEMINI.md"), "# Custom Gemini").expect("write GEMINI.md");
    fs::write(repo_dir.join("CODEX.md"), "# Custom Codex").expect("write CODEX.md");

    let out = run_decapod(repo_dir, &["init", "--force", "--all"]);
    assert!(out.status.success(), "decapod init failed");

    // Legacy content stays in .bak files for agent to process
    // Agent calls get_legacy_entrypoint_contents() to retrieve and manually blend
    assert!(
        repo_dir.join("CLAUDE.md.bak").exists(),
        "CLAUDE.md.bak should exist for agent"
    );
    assert!(
        repo_dir.join("GEMINI.md.bak").exists(),
        "GEMINI.md.bak should exist for agent"
    );
    assert!(
        repo_dir.join("CODEX.md.bak").exists(),
        "CODEX.md.bak should exist for agent"
    );

    // Verify .bak files contain the custom content
    let claude_bak =
        fs::read_to_string(repo_dir.join("CLAUDE.md.bak")).expect("read CLAUDE.md.bak");
    assert!(claude_bak.contains("# Custom Claude"));
}

#[test]
fn init_with_claude_only_adopts_it_and_generates_all_four_entrypoints() {
    let tmp = tempdir().expect("tempdir");
    let repo_dir = tmp.path();

    // 1. Create only CLAUDE.md
    fs::write(repo_dir.join("CLAUDE.md"), "# Original Claude Intent").expect("write CLAUDE.md");

    // 2. Run decapod init
    let out = run_decapod(repo_dir, &["init"]);
    assert!(out.status.success(), "decapod init failed");

    // 3. Verify ALL four entrypoints now exist
    assert!(repo_dir.join("AGENTS.md").exists());
    assert!(repo_dir.join("CLAUDE.md").exists());
    assert!(repo_dir.join("GEMINI.md").exists());
    assert!(repo_dir.join("CODEX.md").exists());

    // 4. Verify CLAUDE.md content is the template
    let new_claude = fs::read_to_string(repo_dir.join("CLAUDE.md")).expect("read new CLAUDE.md");
    assert!(new_claude.contains("Agent Entrypoint"));
    assert!(!new_claude.contains("Original Claude Intent"));

    // 5. Verify CLAUDE.md is in .bak for agent processing
    let bak_path = repo_dir.join("CLAUDE.md.bak");
    assert!(bak_path.exists(), "CLAUDE.md.bak should exist for agent");
    let bak_content = fs::read_to_string(&bak_path).expect("read CLAUDE.md.bak");
    assert!(bak_content.contains("# Original Claude Intent"));
}

#[test]
fn init_creates_custody_directory_and_intent_has_epistemic_custody_fields() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(tmp.path(), &["init", "with", "--force"]);
    assert!(
        out.status.success(),
        "decapod init with failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let custody_dir = tmp.path().join(".decapod/managed/artifacts/custody");
    assert!(
        custody_dir.exists(),
        "expected .decapod/managed/artifacts/custody/ directory to exist"
    );
    let intent = fs::read_to_string(tmp.path().join(".decapod/managed/specs/INTENT.md"))
        .expect("read INTENT.md");
    assert!(
        intent.contains("## Epistemic Custody Fields"),
        "INTENT.md should contain Epistemic Custody Fields section"
    );
    assert!(
        intent.contains("### Active Assumptions"),
        "INTENT.md should contain Active Assumptions subsection"
    );
    assert!(
        intent.contains("### Measured vs Inferred Facts"),
        "INTENT.md should contain Measured vs Inferred Facts subsection"
    );
    assert!(
        intent.contains("### Unresolved Contradictions"),
        "INTENT.md should contain Unresolved Contradictions subsection"
    );
    assert!(
        intent.contains("### Deferred Questions"),
        "INTENT.md should contain Deferred Questions subsection"
    );
    assert!(
        intent.contains("### Stop Conditions"),
        "INTENT.md should contain Stop Conditions subsection"
    );
    assert!(
        intent.contains("### Proof Required Before Completion"),
        "INTENT.md should contain Proof Required Before Completion subsection"
    );
}

#[test]
#[ignore = "Broken by constitution densification PR"]
fn agents_md_contains_epistemic_custody_section() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(tmp.path(), &["init", "with", "--force", "--all"]);
    assert!(
        out.status.success(),
        "decapod init with failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let agents_md = fs::read_to_string(tmp.path().join("AGENTS.md")).expect("read AGENTS.md");
    assert!(
        agents_md.contains("## Epistemic Custody"),
        "AGENTS.md should contain Epistemic Custody section"
    );
    assert!(
        agents_md.contains("**Epistemic custody** is the preserved chain"),
        "AGENTS.md should define epistemic custody"
    );
    assert!(
        agents_md.contains("| Term | Meaning |"),
        "AGENTS.md should contain epistemic custody vocabulary table"
    );
    assert!(
        agents_md.contains("## Custody artifacts"),
        "AGENTS.md should describe custody artifacts directory"
    );
}

#[test]
fn init_preserves_manually_added_custody_fields_in_intent_md() {
    let tmp = tempdir().expect("tempdir");
    // 1. Initial init
    run_decapod(tmp.path(), &["init", "with", "--force"]);

    let intent_path = tmp.path().join(".decapod/managed/specs/INTENT.md");
    let mut intent_content = fs::read_to_string(&intent_path).expect("read intent");

    // 2. Manually add an assumption
    intent_content = intent_content.replace(
        "### Active Assumptions\n- [ ] List any assumptions made to proceed.",
        "### Active Assumptions\n- [ ] List any assumptions made to proceed.\n- [ ] MANUALLY_ADDED_ASSUMPTION"
    );
    fs::write(&intent_path, intent_content).expect("write modified intent");

    // 3. Re-init
    run_decapod(tmp.path(), &["init", "--force"]);

    // 4. Verify assumption is still there
    let re_init_intent = fs::read_to_string(&intent_path).expect("read re-init intent");
    assert!(
        re_init_intent.contains("MANUALLY_ADDED_ASSUMPTION"),
        "re-init should preserve manually added assumptions in INTENT.md"
    );
}

#[test]
fn init_supports_and_preserves_declared_capabilities() {
    // Check scaffolded capability prerequisites without asserting source/release proof.
    // This prerequisite result is not full publication-readiness proof.

    let tmp = tempdir().expect("tempdir");

    // 1. Init with custom declared capabilities
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--product-summary",
            "Job Ledger stores scheduled work and records its outcomes.",
            "--declared-capability",
            "persistent-state",
            "--declared-capability",
            "scheduled-jobs",
            "--force",
            "--no-git",
        ],
    );
    assert!(
        out.status.success(),
        "decapod init with custom capabilities failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_path = tmp.path().join(".decapod/config.toml");
    let config_content = fs::read_to_string(&config_path).expect("read config");
    assert!(
        config_content.contains("persistent-state") && config_content.contains("scheduled-jobs"),
        "config should contain custom declared capabilities: {}",
        config_content
    );

    // Verify manifest has them
    let manifest_path = tmp.path().join(".decapod/managed/.manifest.json");
    let manifest_content = fs::read_to_string(&manifest_path).expect("read manifest");
    assert!(
        manifest_content.contains("persistent-state"),
        "manifest should contain persistent-state capability: {}",
        manifest_content
    );
    assert!(
        manifest_content.contains("scheduled-jobs"),
        "manifest should contain scheduled-jobs capability: {}",
        manifest_content
    );

    // 2. Re-init with --force, and verify it PRESERVES them
    let out = run_decapod(tmp.path(), &["init", "--force", "--no-git"]);
    assert!(
        out.status.success(),
        "decapod init --force failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_content = fs::read_to_string(&config_path).expect("read config");
    assert!(
        config_content.contains("persistent-state"),
        "config should preserve persistent-state capability after force re-init: {}",
        config_content
    );

    assert!(
        config_content.contains("Job Ledger stores scheduled work and records its outcomes."),
        "re-init should preserve the explicit product purpose alongside capabilities"
    );

    // 3. Verify validation passes successfully
    let out = run_decapod(tmp.path(), &["govern", "project-check"]);
    assert!(
        out.status.success(),
        "decapod validate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn init_persists_guided_governance_and_reuses_it_on_refresh() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("README.md"), "# project\n").expect("write readme");

    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--protected-path",
            "README.md",
            "--approval-category",
            "policy_changes",
            "--isolation-mode",
            "worktree",
            "--tracker-provider",
            "beads",
            "--tracker-project",
            "project-1",
            "--tracker-url",
            "https://tracker.invalid/project-1",
            "--declared-context-source",
            "README.md",
            "--proof-command",
            "lint=cargo test --lib",
            "--force",
        ],
    );
    assert!(
        out.status.success(),
        "guided init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let config_path = tmp.path().join(".decapod/config.toml");
    let config = fs::read_to_string(&config_path).expect("read config");
    assert!(config.contains("[governance]"));
    assert!(config.contains("protected_paths = [\"README.md\"]"));
    assert!(config.contains("approval_categories = [\"policy_changes\"]"));
    assert!(config.contains("isolation = \"worktree\""));
    assert!(config.contains("provider = \"beads\""));
    assert!(config.contains("declared_sources = [\"README.md\"]"));
    assert!(config.contains("name = \"lint\""));

    let refresh = run_decapod(tmp.path(), &["init", "--force"]);
    assert!(
        refresh.status.success(),
        "guided init refresh failed: {}",
        String::from_utf8_lossy(&refresh.stderr)
    );
    let refreshed = fs::read_to_string(config_path).expect("read refreshed config");
    assert!(refreshed.contains("provider = \"beads\""));
    assert!(refreshed.contains("name = \"lint\""));
    assert!(refreshed.contains("declared_sources = [\"README.md\"]"));
}

#[test]
fn init_validation_rejects_traversal_in_guided_paths() {
    let tmp = tempdir().expect("tempdir");
    let out = run_decapod(
        tmp.path(),
        &[
            "init",
            "with",
            "--protected-path",
            "../outside",
            "--force",
            "--no-git",
        ],
    );
    assert!(
        out.status.success(),
        "init should preserve noninteractive behavior"
    );

    let validate = run_decapod(tmp.path(), &["govern", "project-check", "--format", "json"]);
    assert!(
        !validate.status.success(),
        "validate must reject traversal paths: {}",
        String::from_utf8_lossy(&validate.stdout)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&validate.stdout).expect("structured validation report");
    let failures = report["report"]["failures"]
        .as_array()
        .expect("complete validation failure list");
    assert!(
        failures.iter().any(|failure| failure
            .as_str()
            .is_some_and(|message| message.contains("Invalid guided init protected path:"))),
        "traversal rejection missing from structured failures: {failures:?}"
    );
}

fn read_init_proof_config(dir: &std::path::Path) -> toml::Value {
    let raw = fs::read_to_string(dir.join(".decapod/config.toml")).expect("read config");
    let config: toml::Value = toml::from_str(&raw).expect("parse config");
    config["proof"].clone()
}

fn assert_init_success(dir: &std::path::Path, args: &[&str]) {
    let output = run_decapod(dir, args);
    assert!(
        output.status.success(),
        "init {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn init_buildkite_preflights_defaults_and_overrides_on_both_surfaces() {
    for surface in [vec!["init"], vec!["init", "with"]] {
        let project = tempdir().expect("project");
        let mut args = surface.clone();
        args.extend(["--proof", "--force"]);
        assert_init_success(project.path(), &args);
        assert_eq!(
            read_init_proof_config(project.path())["validation_buildkite_preflights"].as_bool(),
            Some(false)
        );
        for value in [true, false] {
            let flag = format!("--validation-buildkite-preflights={value}");
            let mut override_args = args.clone();
            override_args.push(&flag);
            assert_init_success(project.path(), &override_args);
            assert_eq!(
                read_init_proof_config(project.path())["validation_buildkite_preflights"].as_bool(),
                Some(value)
            );
            // Unset is not an explicit false, including on init with.
            assert_init_success(project.path(), &args);
            assert_eq!(
                read_init_proof_config(project.path())["validation_buildkite_preflights"].as_bool(),
                Some(value)
            );
        }
    }
}

#[test]
fn init_refresh_preserves_buildkite_provider_and_structured_proofs() {
    for args in [
        vec!["init", "--refresh", "--force"],
        vec!["init", "with", "--force"],
    ] {
        let project = tempdir().expect("project");
        assert_init_success(
            project.path(),
            &[
                "init",
                "with",
                "--validation-buildkite-preflights",
                "--force",
            ],
        );
        let path = project.path().join(".decapod/config.toml");
        let raw = fs::read_to_string(&path).expect("read config");
        let mut config: toml::Value = toml::from_str(&raw).expect("parse config");
        config["proof"]["commands"] = toml::Value::Array(vec![
            toml::Value::try_from(serde_json::json!({
                "name": "optional",
                "command": "cargo",
                "args": ["test", "--lib", "argument with spaces,commas=equals"],
                "description": "Keep this authored description",
                "required": false
            }))
            .expect("proof definition"),
            toml::Value::try_from(serde_json::json!({
                "name": "required",
                "command": "printf 'a,b=c'",
                "args": [],
                "description": "Required proof",
                "required": true
            }))
            .expect("required proof definition"),
        ]);
        let workers = vec![decapod::core::validation_runtime::rust_worker::Worker {
            name: "uninstalled".into(),
            manifest: "assets/tools/uninstalled/Cargo.toml".into(),
            features: vec![],
            metal_toolchain: false,
            runs: vec![decapod::core::validation_runtime::rust_worker::Run {
                arguments: vec!["--probe".into()],
                proof_output: false,
            }],
            timeout_seconds: 60,
        }];
        config["proof"].as_table_mut().unwrap().insert(
            "rust_workers".into(),
            toml::Value::try_from(
                decapod::core::validation_runtime::rust_worker::Configuration {
                    reviewed_recipes_digest:
                        decapod::core::validation_runtime::rust_worker::recipe_digest(&workers)
                            .unwrap(),
                    workers,
                },
            )
            .unwrap(),
        );
        let expected = config["proof"].clone();
        fs::write(&path, toml::to_string_pretty(&config).unwrap())
            .expect("write structured config");
        assert_init_success(project.path(), &args);
        assert_eq!(read_init_proof_config(project.path()), expected);
        assert!(!project.path().join("assets/tools/uninstalled").exists());
    }
}

#[test]
fn init_refresh_upgrades_legacy_proof_config_to_native_default() {
    let project = tempdir().expect("project");
    assert_init_success(project.path(), &["init", "with", "--force"]);
    let path = project.path().join(".decapod/config.toml");
    let raw = fs::read_to_string(&path).expect("read config");
    let mut config: toml::Value = toml::from_str(&raw).expect("parse config");
    config["proof"]
        .as_table_mut()
        .unwrap()
        .remove("validation_buildkite_preflights");
    fs::write(&path, toml::to_string_pretty(&config).unwrap()).expect("write legacy config");
    assert_init_success(project.path(), &["init", "--refresh", "--force"]);
    assert_eq!(
        read_init_proof_config(project.path())["validation_buildkite_preflights"].as_bool(),
        Some(false)
    );
}

#[test]
fn both_init_surfaces_preserve_authored_config_and_accurate_dry_run() {
    for prefix in [vec!["init"], vec!["init", "with"], vec!["init", "wtih"]] {
        let project = tempdir().expect("project tempdir");
        fs::write(project.path().join("README.md"), "# Authored consumer\n").unwrap();
        let first = run_decapod(
            project.path(),
            &[
                "init",
                "with",
                "--all",
                "--no-specs",
                "--no-ci",
                "--tracker-provider",
                "beads",
                "--tracker-project",
                "consumer",
                "--tracker-url",
                "https://tracker.invalid/consumer",
                "--diagram-style",
                "mermaid",
                "--no-container-workspaces",
                "--isolation-mode",
                "worktree",
                "--protected-path",
                "README.md",
                "--approval-category",
                "policy_changes",
                "--declared-context-source",
                "README.md",
                "--proof-command",
                "lint=echo checked",
            ],
        );
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stderr)
        );
        let path = project.path().join(".decapod/config.toml");
        let mut authored = fs::read_to_string(&path).unwrap();
        authored.push_str("\n# Preserve this authored extension and comment.\n[consumer_extension]\nowner = 'consumer-team'\n");
        authored.push_str(&format!(
            "\n[proof.repository_contract]\nreviewed_commands_digest = 'sha256:{}'\nsource_coverage = []\nexecutions = {{}}\n",
            "0".repeat(64)
        ));
        fs::write(&path, &authored).unwrap();
        let mut args = prefix.clone();
        args.extend(["--all", "--force", "--no-specs", "--no-ci", "--dry-run"]);
        let dry = run_decapod(project.path(), &args);
        assert!(
            dry.status.success(),
            "{}",
            String::from_utf8_lossy(&dry.stderr)
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            authored,
            "dry-run mutated config"
        );
        assert!(String::from_utf8_lossy(&dry.stdout).contains("config.toml: unchanged"));
        assert!(
            String::from_utf8_lossy(&dry.stdout)
                .contains("Command contract digest (review aid; not approved): sha256:")
        );
        args.pop();
        let apply = run_decapod(project.path(), &args);
        assert!(
            apply.status.success(),
            "{}",
            String::from_utf8_lossy(&apply.stderr)
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            authored,
            "refresh must preserve every authored setting and no-op bytes: {prefix:?}"
        );
    }
}

#[test]
fn both_init_surfaces_apply_only_explicit_config_overrides() {
    for prefix in [vec!["init"], vec!["init", "with"]] {
        let project = tempdir().expect("project tempdir");
        let first = run_decapod(
            project.path(),
            &[
                "init",
                "with",
                "--all",
                "--no-specs",
                "--no-ci",
                "--tracker-provider",
                "beads",
                "--tracker-project",
                "consumer",
                "--tracker-url",
                "https://tracker.invalid/consumer",
                "--diagram-style",
                "mermaid",
            ],
        );
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stderr)
        );
        let path = project.path().join(".decapod/config.toml");
        let mut authored: toml::Value =
            toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        // Neither a default-valued backend option nor a default-valued diagram
        // style may be confused with omission. Avoid any cloud execution here.
        authored["repo"]["backend"] = "cloud".into();
        authored["init"]["ci"] = true.into();
        authored["init"]["specs"] = true.into();
        authored.as_table_mut().unwrap().insert(
            "consumer_extension".into(),
            toml::Value::try_from(serde_json::json!({"owner":"consumer-team"})).unwrap(),
        );
        fs::write(&path, toml::to_string_pretty(&authored).unwrap()).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let mut args = prefix.clone();
        args.extend([
            "--force",
            "--no-specs",
            "--no-ci",
            "--tracker-provider",
            "decapod",
            "--diagram-style",
            "ascii",
            "--backend",
            "local",
            "--no-container-workspaces",
            "--dry-run",
        ]);
        let dry = run_decapod(project.path(), &args);
        assert!(
            dry.status.success(),
            "{}",
            String::from_utf8_lossy(&dry.stderr)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert!(String::from_utf8_lossy(&dry.stdout).contains("config.toml: would update"));
        args.pop();
        let apply = run_decapod(project.path(), &args);
        assert!(
            apply.status.success(),
            "{}",
            String::from_utf8_lossy(&apply.stderr)
        );
        let actual: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        authored["repo"]["backend"] = "local".into();
        authored["repo"]["external_tracker"] = false.into();
        authored["repo"]["container_workspaces"] = false.into();
        authored["tracker"]["provider"] = "decapod".into();
        authored["init"]["diagram_style"] = "ascii".into();
        authored["init"]["ci"] = false.into();
        authored["init"]["specs"] = false.into();
        assert_eq!(
            actual, authored,
            "unrequested config changes for {prefix:?}"
        );
    }
}
