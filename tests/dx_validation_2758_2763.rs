#![cfg(unix)]

use decapod::core::bounded_process::{BoundedCommand, Cancellation};
use decapod::core::proof::{ProjectProofConfig, ProofDef};
use decapod::core::readiness_profile::ProfileDeclaration;
use decapod::core::repository_profile::{
    self, RepositoryContract, RepositoryExecution, SourceCoverage,
};
use decapod::core::validation_epoch::ValidationEpochMetadata;
use decapod::core::validation_rules::{
    RuleEvaluationContext, RuleId, RuleRegistry, RuleVerdict, evaluate_rule,
};
use decapod::core::validation_runtime as runtime;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;
use tempfile::TempDir;

const CONFIG: &str = ".decapod/config.toml";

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
        .env("GIT_AUTHOR_NAME", "DX Validation Fixture")
        .env("GIT_COMMITTER_NAME", "DX Validation Fixture")
        .env("GIT_AUTHOR_EMAIL", "dx-fixture@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "dx-fixture@example.invalid")
        .bounded_output(Duration::from_secs(20))
        .expect("git execution");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: stdout={} stderr={}",
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn python_runtime() -> (String, BTreeMap<String, String>) {
    let program = ["/usr/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find_map(|p| Path::new(p).canonicalize().ok())
        .expect("python3 required for proof contract fixture");
    let out = Command::new(&program)
        .args([
            "-I",
            "-S",
            "-B",
            "-c",
            "import os, encodings, encodings.utf_8; print(os.path.realpath(os.__file__)); print(os.path.realpath(encodings.__file__)); print(os.path.realpath(encodings.utf_8.__file__))",
        ])
        .bounded_output(Duration::from_secs(10))
        .unwrap();
    assert!(out.status.success());
    let files = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .enumerate()
        .map(|(i, p)| (format!("python-runtime-{i}"), p.to_string()))
        .collect();
    (program.to_string_lossy().into_owned(), files)
}

struct SessionCreds {
    agent_id: String,
    password: String,
}

struct FixtureRepo {
    temp: TempDir,
    home: PathBuf,
    xdg: PathBuf,
    root: PathBuf,
    upstream: PathBuf,
}

impl FixtureRepo {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let xdg = temp.path().join("xdg");
        let root = temp.path().join("repo");
        let upstream = temp.path().join("upstream.git");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&upstream).unwrap();

        fs::write(root.join("README.md"), "# DX Validation Fixture\n").unwrap();
        fs::write(
            root.join(".gitignore"),
            ".decapod/data/\n.decapod/managed/governance-document.lock\n.decapod/backups/\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(
            root.join(".github/workflows/decapod-validate.yml"),
            "name: Validate\non: [pull_request]\njobs:\n  validate:\n    runs-on: ubuntu-latest\n    steps:\n      - run: decapod validate\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("scripts/check.py"), "print('ok')\n").unwrap();

        git(&root, &["init", "-b", "master"]);
        git(&upstream, &["init", "--bare"]);
        git(
            &root,
            &["remote", "add", "origin", upstream.to_str().unwrap()],
        );

        let fixture = Self {
            temp,
            home,
            xdg,
            root: root.canonicalize().unwrap(),
            upstream: upstream.canonicalize().unwrap(),
        };

        let init = fixture.run(
            &fixture.root,
            &[
                "init",
                "--proof",
                "--no-ci",
                "--no-container-workspaces",
                "--product-name",
                "dx-fixture",
                "--product-summary",
                "Fixture repository for DX validation regression tests.",
                "--architecture-direction",
                "Local CLI governed repository",
                "--backend",
                "sqlite",
            ],
            None,
        );
        assert!(
            init.status.success(),
            "init failed: {}\n{}",
            String::from_utf8_lossy(&init.stdout),
            String::from_utf8_lossy(&init.stderr)
        );

        fixture.update_toml(&fixture.root, |doc| {
            doc["repo"]["base_branch"] = toml::Value::String("master".into());
            let ws = doc
                .as_table_mut()
                .unwrap()
                .entry("workspace")
                .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
                .as_table_mut()
                .unwrap();
            ws.insert("min_free_bytes".into(), toml::Value::Integer(0));
        });

        git(&fixture.root, &["add", "-A"]);
        git(&fixture.root, &["commit", "-m", "chore: baseline master"]);
        git(&fixture.root, &["push", "-u", "origin", "master"]);
        git(
            &fixture.upstream,
            &["symbolic-ref", "HEAD", "refs/heads/master"],
        );
        git(&fixture.root, &["remote", "set-head", "origin", "master"]);

        fixture
    }

    fn run(&self, dir: &Path, args: &[&str], creds: Option<&SessionCreds>) -> Output {
        let mut cmd = Command::new(decapod_bin());
        for var in CLEAR_ENVS {
            cmd.env_remove(var);
        }
        cmd.current_dir(dir)
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1");
        if let Some(c) = creds {
            cmd.env("DECAPOD_AGENT_ID", &c.agent_id);
            if !c.password.is_empty() {
                cmd.env("DECAPOD_SESSION_PASSWORD", &c.password);
            }
        }
        cmd.bounded_output(Duration::from_secs(120))
            .unwrap_or_else(|e| panic!("decapod {args:?} failed: {e}"))
    }

    fn run_ok(&self, dir: &Path, args: &[&str], creds: Option<&SessionCreds>) -> Output {
        let out = self.run(dir, args, creds);
        assert!(
            out.status.success(),
            "decapod {args:?} in {} failed:\nstdout: {}\nstderr: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn acquire_session(&self, agent_id: &str) -> SessionCreds {
        let seed = SessionCreds {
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
        SessionCreds {
            agent_id: agent_id.to_string(),
            password,
        }
    }

    fn update_toml(&self, dir: &Path, f: impl FnOnce(&mut toml::Value)) {
        let path = dir.join(CONFIG);
        let mut doc: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        f(&mut doc);
        fs::write(&path, toml::to_string_pretty(&doc).unwrap()).unwrap();
    }

    fn install_local_proof_contract(&self, proof_args: Vec<String>) -> ProjectProofConfig {
        let (program, toolchain_files) = python_runtime();
        let def = ProofDef {
            name: "check-script".into(),
            command: program.clone(),
            args: proof_args,
            description: "Run committed source check script".into(),
            required: true,
        };
        let mut contract = RepositoryContract {
            canonical_local_target: true,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/decapod-validate.yml".into(),
                commands: vec!["check-script".into()],
                ci_only: false,
                reason: None,
            }],
            executions: BTreeMap::from([(
                "check-script".into(),
                RepositoryExecution {
                    program,
                    toolchain_files,
                    platforms: BTreeMap::new(),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 60,
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: vec![],
        };
        let cmd_digest =
            repository_profile::command_contract_digest(std::slice::from_ref(&def), &contract)
                .unwrap();
        contract.reviewed_commands_digest = cmd_digest;

        let mut proof = ProjectProofConfig {
            commands: vec![def],
            required_profile: Some(ProfileDeclaration {
                id: repository_profile::REQUIRED_PROFILE.into(),
                reviewed_sources_digest: String::new(),
            }),
            repository_contract: Some(contract),
            ..ProjectProofConfig::default()
        };
        let opts = runtime::Options {
            root: self.root.clone(),
            git: Path::new("/usr/bin/git").canonicalize().unwrap(),
            repository: "fixture/dx".into(),
            base_branch: "master".into(),
            accepted_base_ref: "refs/remotes/origin/master".into(),
            evidence_parent: self.temp.path().join("evidence"),
            timeout: Duration::from_secs(30),
            max_input_bytes: 32 * 1024 * 1024,
            max_files: 5000,
            max_output_bytes: 512 * 1024,
            target: None,
        };
        fs::create_dir_all(&opts.evidence_parent).unwrap();
        let sources = runtime::discover_source_inventory(&opts, &Cancellation::default()).unwrap();
        proof
            .required_profile
            .as_mut()
            .unwrap()
            .reviewed_sources_digest = sources.digest().unwrap();

        self.update_toml(&self.root, |doc| {
            doc["proof"] = toml::Value::try_from(&proof).unwrap();
        });
        git(&self.root, &["add", "-A"]);
        git(
            &self.root,
            &[
                "commit",
                "-m",
                "chore: accept local repo.pr-readiness.v1 contract",
            ],
        );
        git(&self.root, &["push", "origin", "master"]);
        proof
    }

    fn claim_and_ensure_worktree(&self, creds: &SessionCreds, topic: &str) -> (String, PathBuf) {
        self.run_ok(&self.root, &["docs", "ingest"], Some(creds));
        let add = self.run_ok(
            &self.root,
            &["todo", "add", "DX validation task", "--format", "json"],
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
        let ensure = self.run_ok(
            &self.root,
            &["workspace", "ensure", "--branch", &branch],
            Some(creds),
        );
        let ensure_out = String::from_utf8_lossy(&ensure.stdout);
        let ws_root = self.root.join(".decapod/workspaces");
        let worktree = fs::read_dir(&ws_root)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_dir() && p.to_string_lossy().contains(topic))
            .unwrap_or_else(|| panic!("worktree for {topic} not found; ensure out:\n{ensure_out}"));
        (task_id, worktree)
    }
}

#[test]
fn issue_2759_fast_structural_checks_fail_before_spawning_proof_suite() {
    let fixture = FixtureRepo::new();
    let marker = fixture.temp.path().join("proof_suite_ran.marker");
    let script = format!(
        "open({:?}, 'w').write('ran')\nprint('ok')\n",
        marker.to_string_lossy()
    );
    fixture.install_local_proof_contract(vec![
        "-I".into(),
        "-S".into(),
        "-B".into(),
        "-c".into(),
        script,
    ]);

    let creds = fixture.acquire_session("agent-2759");
    let (_task_id, worktree) = fixture.claim_and_ensure_worktree(&creds, "fast-fail-2759");

    // Make a material edit + commit WITHOUT reviewing specs so STALE_SPEC_REVIEW triggers.
    fs::write(worktree.join("README.md"), "# Updated README for 2759\n").unwrap();
    git(&worktree, &["add", "-A"]);
    git(&worktree, &["reset", "--", ".decapod/governance.json"]);
    let ckpt = fixture.run(
        &worktree,
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "ckpt-2759",
            "--summary",
            "Material README edit without spec review",
        ],
        Some(&creds),
    );
    assert!(
        ckpt.status.success(),
        "checkpoint failed: {}\n{}",
        String::from_utf8_lossy(&ckpt.stdout),
        String::from_utf8_lossy(&ckpt.stderr)
    );
    git(&worktree, &["add", ".decapod/governance.json"]);
    git(
        &worktree,
        &[
            "commit",
            "-m",
            "docs: material update without spec review\n\nDecapod-Checkpoint: ckpt-2759",
        ],
    );

    let out = fixture.run(&worktree, &["validate"], Some(&creds));
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success(),
        "validate must fail fast when spec review is missing:\n{combined}"
    );
    assert!(
        combined.contains("STALE_SPEC_REVIEW")
            || combined.contains("SPEC_REVIEW")
            || combined.contains("STALE_SPECS_MANIFEST"),
        "expected fast structural spec failure before proof suite, got:\n{combined}"
    );
    assert!(
        !marker.exists(),
        "proof suite marker {} must NOT be created when fast structural checks fail:\n{combined}",
        marker.display()
    );
}

#[test]
fn issue_2760_accepted_repository_contract_diagnostic_lists_paths_digests_and_classification() {
    let fixture = FixtureRepo::new();
    fixture.install_local_proof_contract(vec![
        "-I".into(),
        "-S".into(),
        "-B".into(),
        "scripts/check.py".into(),
    ]);

    let creds = fixture.acquire_session("agent-2760");
    let (_task_id, worktree) = fixture.claim_and_ensure_worktree(&creds, "diag-2760");

    // Edit proof-relevant source file without updating reviewed_sources_digest.
    fs::write(
        worktree.join("scripts/check.py"),
        "print('ok from modified check script')\n",
    )
    .unwrap();
    git(&worktree, &["add", "scripts/check.py"]);
    git(
        &worktree,
        &[
            "commit",
            "-m",
            "chore: modify proof-relevant script without digest bump",
        ],
    );

    let mut registry = RuleRegistry::new();
    let resolved = registry.resolve_effective_rules();
    let rule = resolved
        .get(&RuleId::new("decapod.policy.accepted_repository_contract"))
        .expect("accepted_repository_contract rule registered");

    let context = RuleEvaluationContext {
        changed_paths: BTreeSet::from(["scripts/check.py".to_string()]),
        task_type: Some("bugfix".to_string()),
        git_ref: Some("refs/heads/agent/agent-2760/test".to_string()),
        is_ci: false,
        evidence_artifacts: BTreeMap::new(),
        validation_epoch: ValidationEpochMetadata {
            schema_version: "1.0.0".to_string(),
            epoch_id: "test-epoch-2760".to_string(),
            evaluator_identity: "test".to_string(),
            evaluator_set_hash: "test".to_string(),
            constitution_version: "1.0.0".to_string(),
            constitution_hash: "test".to_string(),
            validation_profile: "test".to_string(),
            validation_profile_hash: "test".to_string(),
            proof_rubric: "test".to_string(),
            proof_rubric_hash: "test".to_string(),
            generated_specs_manifest_hash: "test".to_string(),
            generated_specs_fingerprint: "test".to_string(),
            material_hashes: BTreeMap::new(),
        },
        policy_fingerprint: "fp-2760".to_string(),
        repo_root: Some(worktree.clone()),
        include_publication: false,
        governing_identity: None,
        evidence_identity: BTreeMap::new(),
        terminal_evidence: None,
    };

    let result = evaluate_rule(rule, &context);
    assert_eq!(
        result.verdict,
        RuleVerdict::Fail,
        "message={}",
        result.message
    );
    assert!(
        result.message.len() > 250,
        "diagnostic should carry complete untruncated context: {}",
        result.message
    );
    for needle in [
        "classification=unreviewed_source_inventory_change",
        "contract_field=proof.required_profile.reviewed_sources_digest",
        "declared_reviewed_sources_digest=sha256:",
        "observed_sources_digest=sha256:",
        "scripts/check.py",
        "no obligation weakening detected",
    ] {
        assert!(
            result.message.contains(needle),
            "missing '{needle}' in accepted_repository_contract diagnostic:\n{}",
            result.message
        );
    }
}

#[test]
fn issue_2761_unset_agent_id_skips_unknown_auto_session_and_reports_worktree_custody() {
    let fixture = FixtureRepo::new();
    let creds = fixture.acquire_session("custody-owner-2761");
    let (task_id, worktree) = fixture.claim_and_ensure_worktree(&creds, "custody-2761");

    // 1. Run `decapod validate --format json` with DECAPOD_AGENT_ID unset.
    let val_out = fixture.run(&worktree, &["validate", "--format", "json"], None);
    let val_combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&val_out.stdout),
        String::from_utf8_lossy(&val_out.stderr)
    );
    assert!(
        !val_out.status.success(),
        "validate with unset DECAPOD_AGENT_ID must fail:\n{val_combined}"
    );
    assert!(
        !val_combined.contains("auto-acquired for agent 'unknown'"),
        "validate must NOT auto-acquire a throwaway 'unknown' session before rejecting:\n{val_combined}"
    );
    assert!(
        val_combined.contains("AUTHORING_ACTOR_REQUIRED"),
        "expected AUTHORING_ACTOR_REQUIRED:\n{val_combined}"
    );
    assert!(
        val_combined.contains(&task_id) && val_combined.contains("custody-owner-2761"),
        "expected recorded task_id ({task_id}) and lease_owner (custody-owner-2761) in error:\n{val_combined}"
    );

    // 2. Run `decapod todo claim` with DECAPOD_AGENT_ID unset.
    let claim_out = fixture.run(
        &worktree,
        &["todo", "claim", "--id", &task_id, "--format", "json"],
        None,
    );
    let claim_combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&claim_out.stdout),
        String::from_utf8_lossy(&claim_out.stderr)
    );
    assert!(
        !claim_out.status.success(),
        "todo claim with unset DECAPOD_AGENT_ID must fail:\n{claim_combined}"
    );
    assert!(
        !claim_combined.contains("auto-acquired for agent 'unknown'"),
        "todo claim must NOT auto-acquire a session for 'unknown':\n{claim_combined}"
    );

    // 3. Run `decapod workspace status` (JSON output) with DECAPOD_AGENT_ID unset.
    let status_out = fixture.run(&worktree, &["workspace", "status"], None);
    assert!(
        status_out.status.success(),
        "workspace status failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let status_text = String::from_utf8_lossy(&status_out.stdout);
    assert!(
        status_text.contains("AUTHORING_ACTOR_REQUIRED")
            && status_text.contains(&task_id)
            && status_text.contains("custody-owner-2761"),
        "workspace status resolve_hint should surface recorded task_id and lease_owner:\n{status_text}"
    );

    // 4. Verify no `unknown` session token file was persisted.
    let sessions_dir = fixture.root.join(".decapod/data/sessions");
    if sessions_dir.is_dir() {
        for entry in fs::read_dir(&sessions_dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            assert!(
                !name.contains("unknown"),
                "unexpected throwaway 'unknown' session file created: {name}"
            );
        }
    }
}

#[test]
fn issue_2762_version_flags_outside_repo_and_error_code_docs_search() {
    let empty_dir = tempfile::tempdir().unwrap();
    let expected_version = env!("CARGO_PKG_VERSION");

    for args in [&["--version"][..], &["-V"][..], &["version"][..]] {
        let mut cmd = Command::new(decapod_bin());
        for var in CLEAR_ENVS {
            cmd.env_remove(var);
        }
        let out = cmd
            .current_dir(empty_dir.path())
            .args(args)
            .bounded_output(Duration::from_secs(15))
            .unwrap();
        assert!(
            out.status.success(),
            "decapod {args:?} failed outside repo: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains(expected_version),
            "decapod {args:?} stdout missing {expected_version}: {stdout}"
        );
        assert!(
            !empty_dir.path().join(".decapod").exists(),
            "decapod {args:?} must not create .decapod outside repo"
        );
    }

    let fixture = FixtureRepo::new();
    for code in [
        "VALIDATE_TIMEOUT_OR_LOCK",
        "AUTHORING_ACTOR_REQUIRED",
        "STALE_SPEC_REVIEW",
        "LOCAL_VALIDATION_REQUIRED_BEFORE_PR",
    ] {
        let out = fixture.run_ok(
            &fixture.root,
            &["docs", "search", "--query", code, "--format", "json"],
            None,
        );
        let json: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "invalid json from docs search {code}: {e}\n{}",
                String::from_utf8_lossy(&out.stdout)
            )
        });
        let hits = json["results"]
            .as_array()
            .or_else(|| json["fragments"].as_array())
            .or_else(|| json["matches"].as_array())
            .unwrap_or_else(|| panic!("unexpected docs search json shape for {code}: {json}"));
        assert!(
            !hits.is_empty(),
            "expected at least one docs search hit for {code}: {json}"
        );
        let top = hits[0].to_string();
        assert!(
            top.contains("error-recovery.md") && top.contains(code),
            "expected top hit for {code} to be error-recovery.md containing {code}, got: {top}"
        );
    }
}

#[test]
fn local_validation_pr_gate_skip_validation_anti_self_auth_and_pre_push_hook() {
    // Repo with validation_github_actions_preflights = true must still enforce local
    // validation before PR submission AND reject candidate-only skip_validation = true.
    let fixture = FixtureRepo::new();
    fixture.update_toml(&fixture.root, |doc| {
        let map = doc.as_table_mut().unwrap();
        let proof = map
            .entry("proof")
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
            .as_table_mut()
            .unwrap();
        proof.insert(
            "validation_github_actions_preflights".into(),
            toml::Value::Boolean(true),
        );
    });
    git(&fixture.root, &["add", "-A"]);
    git(
        &fixture.root,
        &[
            "commit",
            "-m",
            "chore: enable remote github actions preflights",
        ],
    );
    git(&fixture.root, &["push", "origin", "master"]);
    // Add a GitHub network remote so `workspace publish` resolves a GitHub target
    // while keeping `origin` pointing at local bare `upstream` for `origin/master`.
    git(
        &fixture.root,
        &[
            "remote",
            "add",
            "github",
            "https://github.com/fixture/dx-pr-gate.git",
        ],
    );

    let creds = fixture.acquire_session("agent-pr-gate");
    let (_task_id, worktree) = fixture.claim_and_ensure_worktree(&creds, "pr-gate");

    // 2a. Candidate tries to self-authorize `skip_validation = true` (uncommitted working-tree edit).
    fixture.update_toml(&worktree, |doc| {
        doc.as_table_mut()
            .unwrap()
            .insert("skip_validation".into(), toml::Value::Boolean(true));
    });
    let self_auth = fixture.run(&worktree, &["validate"], Some(&creds));
    let self_auth_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&self_auth.stdout),
        String::from_utf8_lossy(&self_auth.stderr)
    );
    assert!(
        !self_auth.status.success(),
        "candidate-only skip_validation must be rejected:\n{self_auth_text}"
    );
    assert!(
        self_auth_text.contains("POLICY_SELF_AUTHORIZATION_REJECTED"),
        "expected POLICY_SELF_AUTHORIZATION_REJECTED:\n{self_auth_text}"
    );

    // 2b. Restore accepted `.decapod/config.toml` and prepare a single governed, spec-reviewed,
    //     checkpointed commit that intentionally violates local health purity (`(health: VERIFIED)`).
    //     Even with `validation_github_actions_preflights = true`, `workspace publish` MUST run
    //     local validation and refuse PR submission with `LOCAL_VALIDATION_REQUIRED_BEFORE_PR`.
    git(&worktree, &["checkout", "--", CONFIG]);
    fs::write(
        worktree.join("README.md"),
        "# Unvalidated PR change (health: VERIFIED)\n",
    )
    .unwrap();
    let intent_path = worktree.join(".decapod/managed/specs/INTENT.md");
    let mut intent = fs::read_to_string(&intent_path).unwrap();
    intent = format!(
        "## PR Gate Fixture Intent\n\nExercises local validation enforcement before PR submission.\n\n{intent}"
    );
    fs::write(&intent_path, intent).unwrap();
    fixture.run_ok(&worktree, &["rpc", "--op", "specs.refresh"], Some(&creds));
    for spec in [
        "INTENT.md",
        "ARCHITECTURE.md",
        "INTERFACES.md",
        "OPERATIONS.md",
        "SECURITY.md",
        "SEMANTICS.md",
        "VALIDATION.md",
        "README.md",
    ] {
        let spec_rel = format!(".decapod/managed/specs/{spec}");
        if worktree.join(&spec_rel).exists() {
            let disposition = if spec == "INTENT.md" {
                "updated"
            } else {
                "unchanged-with-reason"
            };
            let _ = fixture.run(
                &worktree,
                &[
                    "govern",
                    "plan",
                    "review-spec",
                    "--path",
                    &spec_rel,
                    "--disposition",
                    disposition,
                    "--reason",
                    "Reviewed for PR gate fixture.",
                ],
                Some(&creds),
            );
        }
    }
    git(&worktree, &["add", "-A"]);
    git(&worktree, &["reset", "--", ".decapod/governance.json"]);
    fixture.run_ok(
        &worktree,
        &[
            "govern",
            "artifacts",
            "checkpoint",
            "--id",
            "ckpt-pr-gate",
            "--summary",
            "Governed commit with intentional local health-purity failure",
        ],
        Some(&creds),
    );
    git(&worktree, &["add", ".decapod/governance.json"]);
    git(
        &worktree,
        &[
            "commit",
            "-m",
            "docs: unvalidated change\n\nDecapod-Checkpoint: ckpt-pr-gate",
        ],
    );
    let mut publish_cmd = Command::new(decapod_bin());
    for var in CLEAR_ENVS {
        publish_cmd.env_remove(var);
    }
    let publish_blocked = publish_cmd
        .current_dir(&worktree)
        .args(["workspace", "publish"])
        .env("HOME", &fixture.home)
        .env("XDG_CONFIG_HOME", &fixture.xdg)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
        .env("DECAPOD_AGENT_ID", &creds.agent_id)
        .env("DECAPOD_SESSION_PASSWORD", &creds.password)
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .bounded_output(Duration::from_secs(60))
        .expect("run workspace publish");
    let publish_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&publish_blocked.stdout),
        String::from_utf8_lossy(&publish_blocked.stderr)
    );
    assert!(
        !publish_blocked.status.success(),
        "workspace publish must block unvalidated branch:\n{publish_text}"
    );
    assert!(
        publish_text.contains("LOCAL_VALIDATION_REQUIRED_BEFORE_PR"),
        "expected LOCAL_VALIDATION_REQUIRED_BEFORE_PR before PR submission:\n{publish_text}"
    );
    let upstream_branches = git(
        &fixture.upstream,
        &["for-each-ref", "--format=%(refname:short)"],
    );
    assert!(
        !upstream_branches.contains("pr-gate"),
        "failed local validation must prevent pushing branch to upstream: {upstream_branches}"
    );

    // 3. `decapod setup hook --pre-push` install, accepted skip_validation bypass, and uninstall.
    let hook_install = fixture.run_ok(
        &fixture.root,
        &["setup", "hook", "--pre-push"],
        Some(&creds),
    );
    let _ = hook_install;
    let hook_path = fixture.root.join(".git/hooks/pre-push");
    assert!(hook_path.exists(), "pre-push hook must be installed");
    let mode = fs::metadata(&hook_path).unwrap().permissions().mode();
    assert_ne!(mode & 0o111, 0, "pre-push hook must be executable");

    // Verify pre-push hook blocks push when accepted origin/master does not opt into skip_validation.
    let path_with_bin = format!(
        "{}:{}",
        decapod_bin().parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let hook_blocked = Command::new("/bin/sh")
        .arg(&hook_path)
        .current_dir(&fixture.root)
        .env("PATH", &path_with_bin)
        .env("HOME", &fixture.home)
        .env("XDG_CONFIG_HOME", &fixture.xdg)
        .env("DECAPOD_AGENT_ID", &creds.agent_id)
        .env("DECAPOD_SESSION_PASSWORD", &creds.password)
        .bounded_output(Duration::from_secs(30))
        .unwrap();
    assert!(
        !hook_blocked.status.success(),
        "pre-push hook must block push when accepted origin/master has skip_validation=false"
    );

    // Accept `skip_validation = true` on origin/master (bypassing local hook on maintainer push)
    // and verify hook now exits 0 with explicit bypass notice.
    fixture.update_toml(&fixture.root, |doc| {
        doc.as_table_mut()
            .unwrap()
            .insert("skip_validation".into(), toml::Value::Boolean(true));
    });
    git(&fixture.root, &["add", CONFIG]);
    git(
        &fixture.root,
        &[
            "commit",
            "-m",
            "chore: accept skip_validation = true on master",
        ],
    );
    git(
        &fixture.root,
        &["-c", "core.hooksPath=/dev/null", "push", "origin", "master"],
    );

    let hook_run = Command::new("/bin/sh")
        .arg(&hook_path)
        .current_dir(&fixture.root)
        .env("PATH", &path_with_bin)
        .bounded_output(Duration::from_secs(15))
        .unwrap();
    assert!(
        hook_run.status.success(),
        "pre-push hook should exit 0 when accepted master sets skip_validation = true:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&hook_run.stdout),
        String::from_utf8_lossy(&hook_run.stderr)
    );
    assert!(
        String::from_utf8_lossy(&hook_run.stdout).contains("skip_validation = true"),
        "expected bypass note in pre-push stdout: {}",
        String::from_utf8_lossy(&hook_run.stdout)
    );

    fixture.run_ok(
        &fixture.root,
        &["setup", "hook", "--pre-push", "--uninstall"],
        Some(&creds),
    );
    assert!(
        !hook_path.exists(),
        "pre-push hook must be cleanly removed on --uninstall"
    );
}
