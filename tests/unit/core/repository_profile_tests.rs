//! Regression tests for #1531: `repo.pr-readiness.v1` source_coverage rows
//! can declare a reviewed CI-only limitation (`ci_only = true` + `reason`),
//! which is pinned by `reviewed_commands_digest`, reported as a NonApplicable
//! limitation stage, and never counted as a passed check.

use super::*;
use crate::core::proof::ProofDef;
use crate::core::readiness_evidence::ApplicabilityFacts;
use crate::core::readiness_profile::{ProfileDeclaration, SourceInventory};

const LINT_WORKFLOW: &str = ".github/workflows/lint.yml";
const CI_ONLY_WORKFLOW: &str = ".github/workflows/ci-only.yml";

fn digest_of(content: &str) -> String {
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest;
    hasher.update(content.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

fn inventory() -> SourceInventory {
    let mut files = BTreeMap::new();
    files.insert(LINT_WORKFLOW.to_string(), digest_of("lint"));
    files.insert(CI_ONLY_WORKFLOW.to_string(), digest_of("nix eval"));
    files.insert("src/main.rs".to_string(), digest_of("fn main() {}"));
    SourceInventory { files }
}

fn declaration(sources: &SourceInventory) -> ProfileDeclaration {
    ProfileDeclaration {
        id: REQUIRED_PROFILE.into(),
        reviewed_sources_digest: sources.digest().unwrap(),
    }
}

fn commands() -> Vec<ProofDef> {
    vec![ProofDef {
        name: "lint".into(),
        command: "shellcheck".into(),
        args: vec!["scripts/hello.sh".into()],
        description: String::new(),
        required: true,
    }]
}

fn execution() -> RepositoryExecution {
    let mut toolchain_files = BTreeMap::new();
    toolchain_files.insert("shellcheck".to_string(), "/usr/bin/shellcheck".into());
    RepositoryExecution {
        program: "/usr/bin/shellcheck".into(),
        toolchain_files,
        platforms: BTreeMap::new(),
        environment: BTreeMap::new(),
        directory: ".".into(),
        timeout_seconds: 60,
    }
}

fn contract(coverage: Vec<SourceCoverage>) -> RepositoryContract {
    let mut executions = BTreeMap::new();
    executions.insert("lint".to_string(), execution());
    let mut contract = RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: String::new(),
        source_coverage: coverage,
        executions,
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    };
    contract.reviewed_commands_digest = command_contract_digest(&commands(), &contract).unwrap();
    contract
}

fn facts() -> ApplicabilityFacts {
    ApplicabilityFacts {
        event: "pull_request".into(),
        target_branch: "master".into(),
        changed_paths: BTreeSet::new(),
    }
}

fn mapped_coverage() -> Vec<SourceCoverage> {
    vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: None,
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: Some("runs nix eval, which has no local proof profile".into()),
        },
    ]
}

#[test]
fn ci_only_row_with_reason_passes_contract_validation() {
    let sources = inventory();
    let contract = contract(mapped_coverage());
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();
}

#[test]
fn ci_only_row_is_a_non_applicable_limitation_stage_and_not_a_check() {
    let sources = inventory();
    let contract = contract(mapped_coverage());
    let catalog = required_catalog(
        &declaration(&sources),
        &sources,
        &facts(),
        &commands(),
        &contract,
    )
    .unwrap();

    // The ci-only workflow produces no obligation: it is never a required
    // check and can never be counted as a passed one.
    assert_eq!(catalog.obligations().len(), 1);
    assert_eq!(catalog.obligations()[0].key.job, "lint");

    let stages = catalog.stage_dispositions();
    let limitation = stages
        .iter()
        .find(|row| row.stage == CI_ONLY_WORKFLOW)
        .expect("ci-only workflow must appear as a stage disposition");
    assert_eq!(limitation.disposition, StageDispositionKind::NonApplicable);
    assert!(limitation.key.is_none());
    assert!(limitation.reason.contains("runs nix eval"));
    assert!(
        limitation
            .reason
            .contains("never counted as a passed check")
    );
    // The real mapping stays Real.
    assert!(
        stages
            .iter()
            .any(|row| row.stage == "lint" && row.disposition == StageDispositionKind::Real)
    );
}

#[test]
fn ci_only_without_reason_fails_closed() {
    let sources = inventory();
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: None,
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: None,
        },
    ];
    let contract = contract(coverage);
    let error =
        validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("ci_only coverage requires a nonempty reviewed reason"),
        "unexpected error: {error}"
    );
}

#[test]
fn ci_only_with_mapped_commands_fails_closed_as_false_mapping() {
    let sources = inventory();
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: None,
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: true,
            reason: Some("claims shellcheck covers nix eval".into()),
        },
    ];
    let contract = contract(coverage);
    let error =
        validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap_err();
    assert!(
        error.to_string().contains("must not map local commands"),
        "unexpected error: {error}"
    );
}

#[test]
fn reason_without_ci_only_fails_closed() {
    let sources = inventory();
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: Some("stray reason".into()),
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: Some("nix eval".into()),
        },
    ];
    let contract = contract(coverage);
    let error =
        validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("reason is only valid together with ci_only"),
        "unexpected error: {error}"
    );
}

#[test]
fn legacy_rows_without_ci_only_fields_parse_and_serialize_identically() {
    // Pre-#1531 declarations keep their exact digest: the new fields default
    // and are skipped during serialization.
    let legacy = r#"{"source":".github/workflows/lint.yml","commands":["lint"]}"#;
    let row: SourceCoverage = serde_json::from_str(legacy).unwrap();
    assert!(!row.ci_only);
    assert_eq!(row.reason, None);
    assert_eq!(serde_json::to_string(&row).unwrap(), legacy);
}

#[test]
fn ci_only_row_serializes_with_new_fields() {
    let row: SourceCoverage = serde_json::from_str(
        r#"{"source":".github/workflows/ci-only.yml","commands":[],"ci_only":true,"reason":"nix eval has no local profile"}"#,
    )
    .unwrap();
    let value = serde_json::to_value(&row).unwrap();
    assert_eq!(value["ci_only"], true);
    assert_eq!(value["reason"], "nix eval has no local profile");
}

#[test]
fn ci_only_row_may_omit_commands_in_toml_config() {
    // The #1531 reproducer declares the row without a `commands` key:
    // `source_coverage = [ { source = "...", ci_only = true, reason = "..." } ]`.
    #[derive(serde::Deserialize)]
    struct CoverageDoc {
        source_coverage: Vec<SourceCoverage>,
    }
    let doc: CoverageDoc = toml::from_str(
        r#"source_coverage = [ { source = ".github/workflows/ci-only.yml", ci_only = true, reason = "runs nix eval, which has no local proof profile" } ]"#,
    )
    .unwrap();
    let mut rows = doc.source_coverage;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].commands.is_empty());
    assert!(rows[0].ci_only);
    assert_eq!(
        rows[0].reason.as_deref(),
        Some("runs nix eval, which has no local proof profile")
    );

    // The omitted-commands row validates like an explicit empty list.
    let sources = inventory();
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: None,
        },
        rows.pop().unwrap(),
    ];
    let contract = contract(coverage);
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();
}

#[test]
fn all_workflows_ci_only_keeps_local_commands_executing() {
    // #1531 follow-up: a repository whose discovered workflows are all
    // legitimately CI-only still has a real local build/test contract. The
    // mapped-commands invariant must not reject it, the local commands must
    // still produce obligations (they execute normally), and every workflow
    // must surface as a NonApplicable limitation stage.
    let sources = inventory();
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: Some("lint workflow only runs in CI".into()),
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: Some("runs nix eval, which has no local proof profile".into()),
        },
    ];
    let contract = contract(coverage);
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();

    let catalog = required_catalog(
        &declaration(&sources),
        &sources,
        &facts(),
        &commands(),
        &contract,
    )
    .unwrap();
    // Required local commands still execute: one obligation per command.
    assert_eq!(catalog.obligations().len(), 1);
    assert_eq!(catalog.obligations()[0].key.job, "lint");
    // Every discovered workflow is an explicit limitation, never a check.
    for workflow in [LINT_WORKFLOW, CI_ONLY_WORKFLOW] {
        let stage = catalog
            .stage_dispositions()
            .iter()
            .find(|row| row.stage == workflow)
            .expect("ci-only workflow must appear as a stage disposition");
        assert_eq!(stage.disposition, StageDispositionKind::NonApplicable);
        assert!(stage.key.is_none());
    }
    // Only real local command executions are Real stages; no ci_only workflow
    // is ever a Real (or any) check.
    let real: Vec<_> = catalog
        .stage_dispositions()
        .iter()
        .filter(|row| row.disposition == StageDispositionKind::Real)
        .map(|row| row.stage.as_str())
        .collect();
    assert_eq!(real, vec!["lint"]);
}

#[test]
fn reviewed_commands_digest_pins_the_ci_only_reason() {
    let sources = inventory();
    let mut contract = contract(mapped_coverage());
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();

    // Editing the reviewed reason without re-reviewing the digest fails closed.
    contract.source_coverage[1].reason = Some("different reason".into());
    let error =
        validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap_err();
    assert!(
        error.to_string().contains("STALE_COMMAND_CONTRACT"),
        "unexpected error: {error}"
    );
}

#[test]
fn canonical_local_target_is_review_bound_and_cannot_replace_accepted_authority() {
    let commands = commands();
    let accepted = contract(mapped_coverage());
    let legacy = crate::core::readiness_evidence::digest(&(
        REQUIRED_PROFILE,
        &commands,
        &accepted.source_coverage,
        &accepted.executions,
    ))
    .unwrap();
    assert_eq!(accepted.reviewed_commands_digest, legacy);
    assert!(
        serde_json::to_value(&accepted)
            .unwrap()
            .get("canonical_local_target")
            .is_none()
    );
    let mut local = accepted.clone();
    local.canonical_local_target = true;
    local.reviewed_commands_digest = command_contract_digest(&commands, &local).unwrap();
    assert_ne!(
        local.reviewed_commands_digest,
        accepted.reviewed_commands_digest
    );
    assert!(preserve_accepted(&commands, Some(&local), &commands, Some(&accepted)).is_err());
    assert!(preserve_accepted(&commands, Some(&accepted), &commands, Some(&local)).is_err());
    preserve_accepted(&commands, Some(&local), &commands, Some(&local)).unwrap();
}

fn multi_target_commands() -> Vec<ProofDef> {
    vec![
        ProofDef {
            name: "check-shared".into(),
            command: "shellcheck".into(),
            args: vec!["shared/check.sh".into()],
            description: String::new(),
            required: true,
        },
        ProofDef {
            name: "check-linux".into(),
            command: "shellcheck".into(),
            args: vec!["linux/check.sh".into()],
            description: String::new(),
            required: true,
        },
        ProofDef {
            name: "check-macos".into(),
            command: "shellcheck".into(),
            args: vec!["macos/check.sh".into()],
            description: String::new(),
            required: true,
        },
    ]
}

fn multi_target_contract() -> RepositoryContract {
    let mut executions = BTreeMap::new();
    for name in ["check-shared", "check-linux", "check-macos"] {
        executions.insert(name.into(), execution());
    }
    let coverage = vec![
        SourceCoverage {
            source: LINT_WORKFLOW.into(),
            commands: vec![
                "check-shared".into(),
                "check-linux".into(),
                "check-macos".into(),
            ],
            ci_only: false,
            reason: None,
        },
        SourceCoverage {
            source: CI_ONLY_WORKFLOW.into(),
            commands: vec![],
            ci_only: true,
            reason: Some("ci only".into()),
        },
    ];
    let targets = BTreeMap::from([
        (
            "shared".into(),
            DeploymentTargetContract {
                commands: vec!["check-shared".into()],
                depends_on: vec![],
                shared_inputs: vec!["shared/".into()],
                platforms: vec![],
            },
        ),
        (
            "linux".into(),
            DeploymentTargetContract {
                commands: vec!["check-linux".into()],
                depends_on: vec!["shared".into()],
                shared_inputs: vec!["deploy/linux/".into()],
                platforms: vec!["linux-x86_64".into()],
            },
        ),
        (
            "macos".into(),
            DeploymentTargetContract {
                commands: vec!["check-macos".into()],
                depends_on: vec!["shared".into()],
                shared_inputs: vec!["deploy/macos/".into(), "**/*.nix".into()],
                platforms: vec!["macos-aarch64".into()],
            },
        ),
    ]);
    let mut contract = RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: String::new(),
        source_coverage: coverage,
        executions,
        targets,
        non_verification_paths: Vec::new(),
    };
    contract.reviewed_commands_digest =
        command_contract_digest(&multi_target_commands(), &contract).unwrap();
    contract
}

#[test]
fn empty_targets_preserve_command_contract_digest_and_nonempty_targets_bind_digest() {
    let _commands = commands();
    let accepted = contract(mapped_coverage());
    let serialized = serde_json::to_value(&accepted).unwrap();
    assert!(serialized.get("targets").is_none());

    let mut target_contract = multi_target_contract();
    let sources = inventory();
    validate_contract(
        &declaration(&sources),
        &sources,
        &multi_target_commands(),
        &target_contract,
    )
    .unwrap();

    target_contract
        .targets
        .get_mut("linux")
        .unwrap()
        .shared_inputs
        .push("extra/".into());
    let error = validate_contract(
        &declaration(&sources),
        &sources,
        &multi_target_commands(),
        &target_contract,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("STALE_COMMAND_CONTRACT"),
        "unexpected error: {error}"
    );
}

#[test]
fn invalid_deployment_target_definitions_fail_closed() {
    let sources = inventory();
    let cmds = multi_target_commands();
    for defect in [
        "empty-commands",
        "unknown-command",
        "unknown-dep",
        "self-dep",
        "cycle",
        "bad-platform",
        "bad-glob-parent",
        "bad-glob-abs",
        "bad-glob-double-star",
    ] {
        let mut contract = multi_target_contract();
        match defect {
            "empty-commands" => contract.targets.get_mut("linux").unwrap().commands.clear(),
            "unknown-command" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .commands
                .push("nonexistent-cmd".into()),
            "unknown-dep" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .depends_on
                .push("missing-target".into()),
            "self-dep" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .depends_on
                .push("linux".into()),
            "cycle" => {
                contract
                    .targets
                    .get_mut("shared")
                    .unwrap()
                    .depends_on
                    .push("macos".into());
            }
            "bad-platform" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .platforms
                .push("windows-x86_64".into()),
            "bad-glob-parent" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .shared_inputs
                .push("../escape".into()),
            "bad-glob-abs" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .shared_inputs
                .push("/etc/passwd".into()),
            "bad-glob-double-star" => contract
                .targets
                .get_mut("linux")
                .unwrap()
                .shared_inputs
                .push("a**b".into()),
            _ => unreachable!(),
        }
        contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();
        let error =
            validate_contract(&declaration(&sources), &sources, &cmds, &contract).unwrap_err();
        assert!(
            error.to_string().contains("REPOSITORY_CONTRACT_INVALID"),
            "{defect}: unexpected error {error}"
        );
    }
}

#[test]
fn target_closure_resolves_depends_on_and_shared_inputs_and_fails_on_missing_diff() {
    let sources = inventory();
    let cmds = multi_target_commands();
    let contract = multi_target_contract();

    let missing_diff = resolve_target_closure(&contract, "linux", None).unwrap_err();
    assert!(
        missing_diff
            .to_string()
            .contains("MISSING_SHARED_INPUT_DIFF_CONTEXT"),
        "{missing_diff}"
    );

    let unknown = resolve_target_closure(&contract, "unknown", Some(&BTreeSet::new())).unwrap_err();
    assert!(
        unknown.to_string().contains("UNKNOWN_DEPLOYMENT_TARGET"),
        "{unknown}"
    );

    // Unrelated file change only activates `linux` + its `depends_on` (`shared`).
    let mut facts_linux = facts();
    facts_linux
        .changed_paths
        .insert("deploy/linux/app.sh".into());
    let scope =
        resolve_target_closure(&contract, "linux", Some(&facts_linux.changed_paths)).unwrap();
    assert_eq!(scope.resolved_targets, vec!["linux", "shared"]);
    assert_eq!(
        scope.commands,
        BTreeSet::from(["check-linux".into(), "check-shared".into()])
    );

    let catalog = required_catalog_for_target(
        &declaration(&sources),
        &sources,
        &facts_linux,
        &cmds,
        &contract,
        Some("linux"),
    )
    .unwrap();
    let jobs: BTreeSet<_> = catalog
        .obligations()
        .iter()
        .map(|o| o.key.job.as_str())
        .collect();
    assert_eq!(jobs, BTreeSet::from(["check-linux", "check-shared"]));
    assert!(catalog.stage_dispositions().iter().any(|stage| {
        stage.stage == "check-macos"
            && stage.disposition == StageDispositionKind::NonApplicable
            && stage.evidence_scope == "out_of_target_scope_no_assurance"
    }));

    // Shared input glob change (`**/*.nix`) expands closure to include `macos`.
    let mut facts_nix = facts();
    facts_nix
        .changed_paths
        .insert("nix/modules/base.nix".into());
    let expanded =
        resolve_target_closure(&contract, "linux", Some(&facts_nix.changed_paths)).unwrap();
    assert_eq!(expanded.resolved_targets, vec!["linux", "macos", "shared"]);
    assert!(expanded.shared_input_targets.contains("macos"));
    assert_eq!(
        expanded.commands,
        BTreeSet::from([
            "check-linux".into(),
            "check-macos".into(),
            "check-shared".into()
        ])
    );
}

#[test]
fn preserve_accepted_rejects_candidate_target_map_changes() {
    let cmds = multi_target_commands();
    let accepted = multi_target_contract();

    for defect in [
        "remove-target",
        "remove-command",
        "remove-depends-on",
        "narrow-shared-inputs",
        "change-platforms",
        "expand-shared-inputs",
        "add-target",
    ] {
        let mut candidate = accepted.clone();
        match defect {
            "remove-target" => {
                candidate.targets.remove("macos");
            }
            "remove-command" => {
                candidate.targets.get_mut("macos").unwrap().commands.clear();
                candidate
                    .targets
                    .get_mut("macos")
                    .unwrap()
                    .commands
                    .push("check-shared".into());
            }
            "remove-depends-on" => {
                candidate
                    .targets
                    .get_mut("linux")
                    .unwrap()
                    .depends_on
                    .clear();
            }
            "narrow-shared-inputs" => {
                candidate
                    .targets
                    .get_mut("macos")
                    .unwrap()
                    .shared_inputs
                    .retain(|p| p != "**/*.nix");
            }
            "change-platforms" => {
                candidate
                    .targets
                    .get_mut("macos")
                    .unwrap()
                    .platforms
                    .push("linux-x86_64".into());
            }
            "expand-shared-inputs" => {
                candidate
                    .targets
                    .get_mut("linux")
                    .unwrap()
                    .shared_inputs
                    .push("deploy/common/".into());
            }
            "add-target" => {
                candidate.targets.insert(
                    "edge".into(),
                    DeploymentTargetContract {
                        commands: vec!["check-shared".into()],
                        depends_on: vec![],
                        shared_inputs: vec![],
                        platforms: vec![],
                    },
                );
            }
            _ => unreachable!(),
        }
        candidate.reviewed_commands_digest = command_contract_digest(&cmds, &candidate).unwrap();
        let error = preserve_accepted(&cmds, Some(&candidate), &cmds, Some(&accepted)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{defect}: unexpected error {error}"
        );
    }
}

#[test]
fn repo_policy_transition_id_is_deterministic_and_binds_all_inputs() {
    let base = "a".repeat(40);
    let head = "b".repeat(40);
    let src_a = digest_of("src-a");
    let src_b = digest_of("src-b");
    let cmd_a = digest_of("cmd-a");
    let cmd_b = digest_of("cmd-b");

    let id1 = repo_policy_transition_id(&base, &head, &src_a, &src_b, &cmd_a, &cmd_b).unwrap();
    let id2 = repo_policy_transition_id(&base, &head, &src_a, &src_b, &cmd_a, &cmd_b).unwrap();
    assert_eq!(id1, id2);
    assert_eq!(id1.len(), 64);
    assert!(
        id1.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );

    assert_ne!(
        id1,
        repo_policy_transition_id(&"c".repeat(40), &head, &src_a, &src_b, &cmd_a, &cmd_b).unwrap()
    );
    assert_ne!(
        id1,
        repo_policy_transition_id(&base, &"d".repeat(40), &src_a, &src_b, &cmd_a, &cmd_b).unwrap()
    );
    assert_ne!(
        id1,
        repo_policy_transition_id(&base, &head, &digest_of("src-x"), &src_b, &cmd_a, &cmd_b)
            .unwrap()
    );
    assert_ne!(
        id1,
        repo_policy_transition_id(&base, &head, &src_a, &digest_of("src-y"), &cmd_a, &cmd_b)
            .unwrap()
    );
    assert_ne!(
        id1,
        repo_policy_transition_id(&base, &head, &src_a, &src_b, &digest_of("cmd-x"), &cmd_b)
            .unwrap()
    );
    assert_ne!(
        id1,
        repo_policy_transition_id(&base, &head, &src_a, &src_b, &cmd_a, &digest_of("cmd-y"))
            .unwrap()
    );
}

#[test]
fn policy_transition_approval_requires_exact_scope_actor_and_live_expiry() {
    use clap::Parser;
    use decapod::core::store::{Store, StoreKind};
    use decapod::plugins::policy::{
        PolicyCli, approve_action, approve_action_with_expiry, policy_db_path, run_policy_cli_as,
    };

    let tmp = tempfile::tempdir().unwrap();
    let repo_root = tmp.path();
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("/usr/bin/git")
            .current_dir(repo_root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
    };
    run_git(&["init", "-b", "main"]);
    let data_root = repo_root.join(".decapod/data");
    std::fs::create_dir_all(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root.clone(),
    };
    let transition_id = repo_policy_transition_id(
        &"1".repeat(40),
        &"2".repeat(40),
        &digest_of("s1"),
        &digest_of("s2"),
        &digest_of("c1"),
        &digest_of("c2"),
    )
    .unwrap();

    // Missing DB -> false (and never initializes DB during read-only check).
    assert!(!has_active_policy_transition_approval(repo_root, &transition_id).unwrap());
    assert!(!policy_db_path(&data_root).exists());

    // Wrong scope ("global") -> false.
    crate::core::todo::initialize_todo_db(&data_root).unwrap();
    crate::plugins::policy::initialize_policy_db(&data_root).unwrap();
    run_policy_cli_as(
        &store,
        PolicyCli::try_parse_from([
            "policy",
            "approve",
            "--id",
            &transition_id,
            "--scope",
            "global",
        ])
        .unwrap(),
        "operator",
    )
    .unwrap();
    assert!(!has_active_policy_transition_approval(repo_root, &transition_id).unwrap());

    // Unbounded expiry (expires_at = None) -> false.
    approve_action(
        &store,
        &transition_id,
        None,
        "operator",
        POLICY_TRANSITION_SCOPE,
    )
    .unwrap();
    assert!(!has_active_policy_transition_approval(repo_root, &transition_id).unwrap());

    // Unknown actor -> rejected by CLI and ignored if inserted directly.
    assert!(
        run_policy_cli_as(
            &store,
            PolicyCli::try_parse_from([
                "policy",
                "approve",
                "--id",
                &transition_id,
                "--scope",
                POLICY_TRANSITION_SCOPE,
                "--actor",
                "unknown",
            ])
            .unwrap(),
            "operator",
        )
        .is_err()
    );
    let future = format!(
        "{}Z",
        crate::core::time::now_epoch_z()
            .trim_end_matches('Z')
            .parse::<u64>()
            .unwrap()
            + 600
    );
    assert!(
        approve_action_with_expiry(
            &store,
            &transition_id,
            None,
            "unknown",
            POLICY_TRANSITION_SCOPE,
            Some(&future),
        )
        .is_err()
    );
    // Even if an "unknown" actor row is injected directly into SQLite, the
    // read-side check must reject it fail-closed.
    let conn = crate::core::db::Connection::open(policy_db_path(&data_root)).unwrap();
    conn.execute(
        "INSERT INTO approvals(approval_id, action_fingerprint, actor, ts, scope, expires_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        crate::core::db::params![
            crate::core::ulid::new_ulid(),
            transition_id,
            "unknown",
            crate::core::time::now_epoch_z(),
            POLICY_TRANSITION_SCOPE,
            future
        ],
    )
    .unwrap();
    drop(conn);
    assert!(!has_active_policy_transition_approval(repo_root, &transition_id).unwrap());

    // Valid policy.control-authorized bounded approval -> true.
    run_policy_cli_as(
        &store,
        PolicyCli::try_parse_from([
            "policy",
            "approve",
            "--id",
            &transition_id,
            "--scope",
            POLICY_TRANSITION_SCOPE,
        ])
        .unwrap(),
        "operator",
    )
    .unwrap();
    assert!(has_active_policy_transition_approval(repo_root, &transition_id).unwrap());
}

fn per_platform_execution() -> RepositoryExecution {
    RepositoryExecution {
        program: String::new(),
        toolchain_files: BTreeMap::new(),
        platforms: BTreeMap::from([
            (
                "linux-x86_64".into(),
                PlatformExecution {
                    program: "/nix/store/aaaa-shellcheck-linux/bin/shellcheck".into(),
                    toolchain_files: BTreeMap::from([(
                        "shellcheck".into(),
                        "/nix/store/aaaa-shellcheck-linux/bin/shellcheck".into(),
                    )]),
                },
            ),
            (
                "macos-aarch64".into(),
                PlatformExecution {
                    program: "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck".into(),
                    toolchain_files: BTreeMap::from([(
                        "shellcheck".into(),
                        "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck".into(),
                    )]),
                },
            ),
        ]),
        environment: BTreeMap::new(),
        directory: ".".into(),
        timeout_seconds: 60,
    }
}

fn per_platform_contract() -> RepositoryContract {
    let mut executions = BTreeMap::new();
    executions.insert("lint".to_string(), per_platform_execution());
    let mut contract = RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: String::new(),
        source_coverage: mapped_coverage(),
        executions,
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    };
    contract.reviewed_commands_digest = command_contract_digest(&commands(), &contract).unwrap();
    contract
}

#[test]
fn legacy_single_platform_execution_preserves_json_and_digest() {
    let legacy_json = r#"{"program":"/usr/bin/shellcheck","toolchain_files":{"shellcheck":"/usr/bin/shellcheck"},"environment":{},"directory":".","timeout_seconds":60}"#;
    let parsed: RepositoryExecution = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed, execution());
    assert_eq!(serde_json::to_string(&parsed).unwrap(), legacy_json);

    let sources = inventory();
    let contract = contract(mapped_coverage());
    let expected = crate::core::readiness_evidence::digest(&(
        REQUIRED_PROFILE,
        &commands(),
        &contract.source_coverage,
        &contract.executions,
    ))
    .unwrap();
    assert_eq!(contract.reviewed_commands_digest, expected);
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();
}

#[test]
fn per_platform_execution_parses_from_toml_validates_and_pins_all_platforms_in_digest() {
    #[derive(serde::Deserialize)]
    struct ConfigDoc {
        executions: BTreeMap<String, RepositoryExecution>,
    }
    let doc: ConfigDoc = toml::from_str(
        r#"
[executions.lint]
directory = "."
timeout_seconds = 60

[executions.lint.platforms.linux-x86_64]
program = "/nix/store/aaaa-shellcheck-linux/bin/shellcheck"
toolchain_files = { shellcheck = "/nix/store/aaaa-shellcheck-linux/bin/shellcheck" }

[executions.lint.platforms.macos-aarch64]
program = "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck"
toolchain_files = { shellcheck = "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck" }
"#,
    )
    .unwrap();
    let contract = per_platform_contract();
    assert_eq!(doc.executions, contract.executions);

    let sources = inventory();
    validate_contract(&declaration(&sources), &sources, &commands(), &contract).unwrap();
    let catalog = required_catalog(
        &declaration(&sources),
        &sources,
        &facts(),
        &commands(),
        &contract,
    )
    .unwrap();
    assert_eq!(catalog.obligations().len(), 1);

    // Deterministic across repeated invocations.
    assert_eq!(
        command_contract_digest(&commands(), &contract).unwrap(),
        contract.reviewed_commands_digest
    );

    // Mutating any platform entry (program, toolchain_files, or adding/removing a platform)
    // invalidates the reviewed digest.
    for mutation in ["program", "toolchain", "add-platform", "remove-platform"] {
        let mut mutated = contract.clone();
        let platforms = &mut mutated.executions.get_mut("lint").unwrap().platforms;
        match mutation {
            "program" => {
                platforms.get_mut("linux-x86_64").unwrap().program =
                    "/nix/store/cccc-shellcheck-linux/bin/shellcheck".into();
            }
            "toolchain" => {
                platforms
                    .get_mut("macos-aarch64")
                    .unwrap()
                    .toolchain_files
                    .insert(
                        "libc".into(),
                        "/nix/store/dddd/lib/libSystem.B.dylib".into(),
                    );
            }
            "add-platform" => {
                platforms.insert(
                    "linux-aarch64".into(),
                    PlatformExecution {
                        program: "/nix/store/eeee-shellcheck-arm64/bin/shellcheck".into(),
                        toolchain_files: BTreeMap::from([(
                            "shellcheck".into(),
                            "/nix/store/eeee-shellcheck-arm64/bin/shellcheck".into(),
                        )]),
                    },
                );
            }
            "remove-platform" => {
                platforms.remove("macos-aarch64");
            }
            _ => unreachable!(),
        }
        assert_ne!(
            command_contract_digest(&commands(), &mutated).unwrap(),
            contract.reviewed_commands_digest,
            "{mutation} must change command_contract_digest"
        );
        let error =
            validate_contract(&declaration(&sources), &sources, &commands(), &mutated).unwrap_err();
        assert!(
            error.to_string().contains("STALE_COMMAND_CONTRACT"),
            "{mutation}: unexpected error: {error}"
        );
    }
}

#[test]
fn per_platform_schema_rejects_unknown_fields_and_duplicate_keys_in_toml() {
    let unknown_field = toml::from_str::<RepositoryExecution>(
        r#"
directory = "."
timeout_seconds = 60

[platforms.linux-x86_64]
program = "/nix/store/aaaa/bin/shellcheck"
toolchain_files = { shellcheck = "/nix/store/aaaa/bin/shellcheck" }
extra = "forbidden"
"#,
    );
    assert!(unknown_field.is_err());

    let duplicate_key = toml::from_str::<RepositoryExecution>(
        r#"
directory = "."
timeout_seconds = 60

[platforms.linux-x86_64]
program = "/nix/store/aaaa/bin/shellcheck"
toolchain_files = { shellcheck = "/nix/store/aaaa/bin/shellcheck" }

[platforms.linux-x86_64]
program = "/nix/store/bbbb/bin/shellcheck"
toolchain_files = { shellcheck = "/nix/store/bbbb/bin/shellcheck" }
"#,
    );
    assert!(duplicate_key.is_err());
}

#[test]
fn per_platform_validation_rejects_invalid_keys_mixed_fields_relative_paths_and_substitution() {
    let sources = inventory();
    for bad_key in [
        "",
        "linux",
        "darwin-arm64",
        "linux-x86_64 ",
        "Linux-X86_64",
        "windows-x86_64",
        "x86_64-unknown-linux-gnu",
    ] {
        let mut contract = per_platform_contract();
        let entry = contract
            .executions
            .get_mut("lint")
            .unwrap()
            .platforms
            .remove("linux-x86_64")
            .unwrap();
        contract
            .executions
            .get_mut("lint")
            .unwrap()
            .platforms
            .insert(bad_key.into(), entry);
        contract.reviewed_commands_digest =
            command_contract_digest(&commands(), &contract).unwrap();
        let err = validate_contract(&declaration(&sources), &sources, &commands(), &contract)
            .unwrap_err();
        assert!(
            err.to_string().contains("unsupported platform key"),
            "{bad_key:?}: {err}"
        );
    }

    // Mixing top-level program/toolchain_files with platforms is forbidden.
    for mix in ["program", "toolchain_files"] {
        let mut contract = per_platform_contract();
        let exec = contract.executions.get_mut("lint").unwrap();
        match mix {
            "program" => exec.program = "/usr/bin/shellcheck".into(),
            "toolchain_files" => {
                exec.toolchain_files
                    .insert("extra".into(), "/usr/bin/shellcheck".into());
            }
            _ => unreachable!(),
        }
        contract.reviewed_commands_digest =
            command_contract_digest(&commands(), &contract).unwrap();
        let err = validate_contract(&declaration(&sources), &sources, &commands(), &contract)
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("cannot mix top-level program/toolchain_files with platforms"),
            "{mix}: {err}"
        );
    }

    // Empty platforms with omitted program/toolchain_files is forbidden.
    let mut empty_platforms = per_platform_contract();
    empty_platforms
        .executions
        .get_mut("lint")
        .unwrap()
        .platforms
        .clear();
    empty_platforms.reviewed_commands_digest =
        command_contract_digest(&commands(), &empty_platforms).unwrap();
    assert!(
        validate_contract(
            &declaration(&sources),
            &sources,
            &commands(),
            &empty_platforms
        )
        .is_err()
    );

    // Relative paths, empty toolchain_files, reserved label, and executable substitution fail closed.
    for defect in [
        "rel-program",
        "rel-toolchain",
        "empty-toolchain",
        "program-label",
        "substituted-binary",
    ] {
        let mut contract = per_platform_contract();
        let entry = contract
            .executions
            .get_mut("lint")
            .unwrap()
            .platforms
            .get_mut("macos-aarch64")
            .unwrap();
        match defect {
            "rel-program" => entry.program = "bin/shellcheck".into(),
            "rel-toolchain" => {
                entry
                    .toolchain_files
                    .insert("runtime".into(), "lib/runtime.so".into());
            }
            "empty-toolchain" => entry.toolchain_files.clear(),
            "program-label" => {
                entry
                    .toolchain_files
                    .insert("program".into(), "/usr/bin/shellcheck".into());
            }
            "substituted-binary" => {
                entry.program = "/nix/store/bbbb-bash/bin/sh".into();
            }
            _ => unreachable!(),
        }
        contract.reviewed_commands_digest =
            command_contract_digest(&commands(), &contract).unwrap();
        assert!(
            validate_contract(&declaration(&sources), &sources, &commands(), &contract).is_err(),
            "{defect} should fail validation"
        );
    }
}

#[test]
fn preserve_accepted_rejects_candidate_platform_add_remove_or_modify_and_allows_additive_check() {
    let accepted_commands = commands();
    let accepted = per_platform_contract();
    preserve_accepted(
        &accepted_commands,
        Some(&accepted),
        &accepted_commands,
        Some(&accepted),
    )
    .unwrap();

    for change in [
        "add-platform",
        "remove-platform",
        "modify-program",
        "modify-toolchain",
        "switch-to-single",
    ] {
        let mut candidate = accepted.clone();
        let exec = candidate.executions.get_mut("lint").unwrap();
        match change {
            "add-platform" => {
                exec.platforms.insert(
                    "macos-x86_64".into(),
                    PlatformExecution {
                        program: "/nix/store/cccc-shellcheck/bin/shellcheck".into(),
                        toolchain_files: BTreeMap::from([(
                            "shellcheck".into(),
                            "/nix/store/cccc-shellcheck/bin/shellcheck".into(),
                        )]),
                    },
                );
            }
            "remove-platform" => {
                exec.platforms.remove("linux-x86_64");
            }
            "modify-program" => {
                exec.platforms.get_mut("linux-x86_64").unwrap().program =
                    "/nix/store/evil-shellcheck/bin/shellcheck".into();
            }
            "modify-toolchain" => {
                exec.platforms
                    .get_mut("macos-aarch64")
                    .unwrap()
                    .toolchain_files
                    .insert("extra".into(), "/nix/store/evil/lib/x".into());
            }
            "switch-to-single" => {
                exec.platforms.clear();
                exec.program = "/usr/bin/shellcheck".into();
                exec.toolchain_files
                    .insert("shellcheck".into(), "/usr/bin/shellcheck".into());
            }
            _ => unreachable!(),
        }
        candidate.reviewed_commands_digest =
            command_contract_digest(&accepted_commands, &candidate).unwrap();
        let err = preserve_accepted(
            &accepted_commands,
            Some(&candidate),
            &accepted_commands,
            Some(&accepted),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{change}: {err}"
        );
    }

    // Switching an accepted single-platform contract to per-platform also fails closed.
    let accepted_single = contract(mapped_coverage());
    let err = preserve_accepted(
        &accepted_commands,
        Some(&accepted),
        &accepted_commands,
        Some(&accepted_single),
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
    );

    // Additive new required check with per-platform declarations preserves accepted checks.
    let mut additive_commands = accepted_commands.clone();
    additive_commands.push(ProofDef {
        name: "lint-extra".into(),
        command: "shellcheck".into(),
        args: vec!["scripts/extra.sh".into()],
        description: String::new(),
        required: true,
    });
    let mut additive_contract = accepted.clone();
    additive_contract
        .executions
        .insert("lint-extra".into(), per_platform_execution());
    additive_contract.source_coverage[0]
        .commands
        .push("lint-extra".into());
    additive_contract.reviewed_commands_digest =
        command_contract_digest(&additive_commands, &additive_contract).unwrap();
    preserve_accepted(
        &additive_commands,
        Some(&additive_contract),
        &accepted_commands,
        Some(&accepted),
    )
    .unwrap();
}

#[test]
fn resolve_for_platform_selects_only_matching_host_and_fails_closed_otherwise() {
    use crate::core::native_proof::NativePlatform;

    let exec = per_platform_execution();
    let (linux_prog, linux_tc) = exec
        .resolve_for_platform(NativePlatform::LinuxX86_64)
        .unwrap();
    assert_eq!(
        linux_prog,
        "/nix/store/aaaa-shellcheck-linux/bin/shellcheck"
    );
    assert_eq!(
        linux_tc["shellcheck"],
        "/nix/store/aaaa-shellcheck-linux/bin/shellcheck"
    );

    let (macos_prog, macos_tc) = exec
        .resolve_for_platform(NativePlatform::MacosAarch64)
        .unwrap();
    assert_eq!(
        macos_prog,
        "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck"
    );
    assert_eq!(
        macos_tc["shellcheck"],
        "/nix/store/bbbb-shellcheck-darwin/bin/shellcheck"
    );

    let missing_err = exec
        .resolve_for_platform(NativePlatform::LinuxAarch64)
        .unwrap_err();
    assert!(
        missing_err
            .to_string()
            .contains("MISSING_PLATFORM_EXECUTION")
    );

    let unsupported_err = exec
        .resolve_for_platform(NativePlatform::WindowsX86_64)
        .unwrap_err();
    assert!(unsupported_err.to_string().contains("UNSUPPORTED_PLATFORM"));
}

mod release_only_inventory_transition_tests {
    use super::*;
    use crate::core::init_reconciliation::discover_source_inventory;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(repo)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("utf8 git output")
            .trim()
            .to_owned()
    }

    fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        git(dir.path(), &["init", "-b", "main"]);
        git(
            dir.path(),
            &["config", "user.email", "release@example.test"],
        );
        git(dir.path(), &["config", "user.name", "Release Bot"]);
        dir
    }

    fn commit_all(repo: &Path, message: &str) -> String {
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-m", message]);
        git(repo, &["rev-parse", "HEAD"])
    }

    fn cargo_toml(name: &str, version: &str, extra_dep: &str) -> String {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n\n[dependencies]\nserde = \"1.0\"\n{extra_dep}"
        )
    }

    fn cargo_lock(name: &str, version: &str, dep_version: &str) -> String {
        format!(
            "version = 4\n\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\ndependencies = [\n \"serde\",\n]\n\n[[package]]\nname = \"serde\"\nversion = \"{dep_version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n"
        )
    }

    fn setup_dactyl_style_repo() -> (tempfile::TempDir, String, String) {
        let dir = init_repo();
        let root = dir.path();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(
            root.join(".github/workflows/rust-contract.yml"),
            "name: Rust Contract\non: [push, pull_request]\n",
        )
        .unwrap();
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.17.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.17.0", "1.0.210"),
        )
        .unwrap();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 1 }\n").unwrap();
        let prior_sha = commit_all(root, "chore: baseline 0.17.0");
        let prior_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        (dir, prior_sha, prior_digest)
    }

    fn approval_input(ci_local: bool) -> transition_approval::ApprovalInput {
        transition_approval::ApprovalInput {
            ci_local,
            signed: None,
            cloud_decision: None,
            ci_target: if ci_local { Some("main".into()) } else { None },
        }
    }

    fn dactyl_contract() -> (Vec<ProofDef>, RepositoryContract) {
        let cmds = commands();
        let cov = vec![SourceCoverage {
            source: ".github/workflows/rust-contract.yml".into(),
            commands: vec!["lint".into()],
            ci_only: false,
            reason: None,
        }];
        let c = contract(cov);
        (cmds, c)
    }

    #[test]
    fn release_only_semver_bump_qualifies_in_local_and_ci_local_without_approval() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        // Simulate release-please / release-plz cutting 0.17.0 -> 0.18.0 on main.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.18.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.18.0", "1.0.210"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: release 0.18.0");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        assert_ne!(prior_digest, base_digest);

        // Candidate branch modifies non-inventory source only and reconciles digest.
        fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 2 }\n").unwrap();
        let head_sha = commit_all(root, "feat: runtime selector update");

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!("expected release-only bump to qualify (ci_local={ci_local}): {e}")
            });
        }
    }

    #[cfg(unix)]
    #[test]
    fn git_tree_inventory_matches_filesystem_discovery_including_toolchain_alias() {
        let (dir, _prior_sha, _prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        fs::create_dir_all(root.join(".config/build")).unwrap();
        fs::write(
            root.join(".config/build/rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.96.1\"\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(
            ".config/build/rust-toolchain.toml",
            root.join("rust-toolchain.toml"),
        )
        .unwrap();
        let head = commit_all(root, "chore: add reviewed toolchain symlink alias");

        let fs_inv = discover_source_inventory(root).unwrap();
        let mut cache = BTreeMap::new();
        let git_inv =
            compute_git_tree_source_inventory(root, &head, &mut cache).expect("git tree inventory");
        assert_eq!(git_inv.inventory, fs_inv);
        assert_eq!(
            git_inv.inventory.digest().unwrap(),
            fs_inv.digest().unwrap()
        );
    }

    #[test]
    fn release_bump_with_modified_workflow_fails_closed() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.18.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.18.0", "1.0.210"),
        )
        .unwrap();
        fs::write(
            root.join(".github/workflows/rust-contract.yml"),
            "name: Rust Contract\non: [push]\n",
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: release 0.18.0 + sneaky workflow change");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(true),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn release_bump_with_cargo_toml_dependency_change_fails_closed() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.18.0", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.18.0", "1.0.210"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: release 0.18.0 + new dep");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn release_bump_with_cargo_lock_dependency_change_fails_closed() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.18.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.18.0", "1.0.215"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: release 0.18.0 + serde bump");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(true),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn candidate_modified_cargo_toml_fails_closed() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        // Main cuts 0.18.0.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.18.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.18.0", "1.0.210"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: release 0.18.0");

        // Candidate modifies Cargo.toml further (0.19.0) and sets its reviewed digest to match HEAD.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.19.0", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.19.0", "1.0.210"),
        )
        .unwrap();
        let head_sha = commit_all(root, "feat: candidate tries self-bumping Cargo.toml");
        let candidate_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: candidate_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        let err = verify_accepted_transition(
            root,
            &base_sha,
            &head_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn version_downgrade_and_missing_ancestor_fail_closed() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        // Downgrade 0.17.0 -> 0.16.9 must not qualify.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.16.9", ""),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("dactyl-db", "0.16.9", "1.0.210"),
        )
        .unwrap();
        let downgrade_sha = commit_all(root, "chore: downgrade 0.16.9");
        let downgrade_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: downgrade_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        let err = verify_accepted_transition(
            root,
            &downgrade_sha,
            &downgrade_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(true),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );

        // Missing ancestor digest (unknown accepted digest) must not qualify.
        let unknown_accepted = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: format!("sha256:{}", "f".repeat(64)),
        };
        let err = verify_accepted_transition(
            root,
            &downgrade_sha,
            &downgrade_sha,
            Some(&unknown_accepted),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(true),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "unexpected error: {err}"
        );
    }

    fn clack_style_swift_repo() -> (
        tempfile::TempDir,
        String,
        String,
        Vec<ProofDef>,
        RepositoryContract,
    ) {
        let dir = init_repo();
        let root = dir.path();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("scripts/Info.plist"), "<string>0.9.17</string>\n").unwrap();
        fs::write(
            root.join("scripts/release-app.sh"),
            "#!/bin/sh\necho release\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/check_helper.sh"),
            "#!/bin/sh\necho check\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: baseline clack-style repo");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let cmds = vec![ProofDef {
            name: "swift-tests".into(),
            command: "/usr/bin/swift".into(),
            args: vec!["test".into()],
            description: "Run swift test".into(),
            required: true,
        }];
        let mut toolchain_files = BTreeMap::new();
        toolchain_files.insert("swift".to_string(), "/usr/bin/swift".into());
        let mut executions = BTreeMap::new();
        executions.insert(
            "swift-tests".to_string(),
            RepositoryExecution {
                program: "/usr/bin/swift".into(),
                toolchain_files,
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 720,
            },
        );
        let mut repo_contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        repo_contract.reviewed_commands_digest =
            command_contract_digest(&cmds, &repo_contract).unwrap();
        (dir, base_sha, base_digest, cmds, repo_contract)
    }

    #[test]
    fn unreferenced_scripts_transition_qualifies_without_manual_approval() {
        let (dir, base_sha, base_digest, cmds, repo_contract) = clack_style_swift_repo();
        let root = dir.path();

        fs::write(root.join("scripts/Info.plist"), "<string>0.9.18</string>\n").unwrap();
        fs::write(
            root.join("scripts/release-app.sh"),
            "#!/bin/sh\nbash ./scripts/package-dmg.sh\n",
        )
        .unwrap();
        fs::write(root.join("scripts/package-dmg.sh"), "#!/bin/sh\necho dmg\n").unwrap();
        fs::write(
            root.join("scripts/render-dmg-background.swift"),
            "print(\"bg\")\n",
        )
        .unwrap();
        let head_sha = commit_all(root, "chore(release): bump to v0.9.18 with mascot DMG");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: head_digest,
        };

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!(
                    "expected unreferenced scripts transition to qualify (ci_local={ci_local}): {e}"
                )
            });
        }
    }

    #[test]
    fn proof_referenced_script_and_transitively_referenced_helper_still_fail_closed_with_diagnostics()
     {
        // 1. Direct proof.commands script reference must fail closed.
        let (dir, _prior_sha, _prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("scripts/hello.sh"), "#!/bin/sh\necho hi\n").unwrap();
        fs::write(
            root.join("scripts/lib_helper.sh"),
            "#!/bin/sh\necho helper\n",
        )
        .unwrap();
        fs::write(
            root.join("Justfile"),
            "check:\n    sh scripts/lib_helper.sh\n",
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: add proof-referenced scripts");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let (cmds, repo_contract) = dactyl_contract();

        fs::write(root.join("scripts/hello.sh"), "#!/bin/sh\necho tampered\n").unwrap();
        let head1 = commit_all(root, "chore: modify direct proof script");
        let head1_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err1 = verify_accepted_transition(
            root,
            &base_sha,
            &head1,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: head1_digest.clone(),
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        let expected_tid1 = repo_policy_transition_id(
            &base_sha,
            &head1,
            &base_digest,
            &head1_digest,
            &repo_contract.reviewed_commands_digest,
            &repo_contract.reviewed_commands_digest,
        )
        .unwrap();
        assert!(
            err1.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err1}"
        );
        assert!(
            err1.contains(&format!("transition_id={expected_tid1}")),
            "{err1}"
        );
        assert!(err1.contains("scripts/hello.sh"), "{err1}");

        // 2. Helper transitively referenced from Justfile must also fail closed.
        let root2 = init_repo();
        let r2 = root2.path();
        fs::create_dir_all(r2.join(".github/workflows")).unwrap();
        fs::write(
            r2.join(".github/workflows/rust-contract.yml"),
            "name: Rust Contract\non: [push]\n",
        )
        .unwrap();
        fs::create_dir_all(r2.join(".decapod")).unwrap();
        fs::write(
            r2.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();
        fs::create_dir_all(r2.join("scripts")).unwrap();
        fs::write(r2.join("scripts/lib_helper.sh"), "#!/bin/sh\necho ok\n").unwrap();
        fs::write(
            r2.join("Justfile"),
            "check:\n    sh scripts/lib_helper.sh\n",
        )
        .unwrap();
        let b2 = commit_all(r2, "chore: baseline justfile helper");
        let b2_digest = discover_source_inventory(r2).unwrap().digest().unwrap();
        fs::write(r2.join("scripts/lib_helper.sh"), "#!/bin/sh\necho edited\n").unwrap();
        let h2 = commit_all(r2, "chore: modify justfile-referenced helper");
        let h2_digest = discover_source_inventory(r2).unwrap().digest().unwrap();
        let err2 = verify_accepted_transition(
            r2,
            &b2,
            &h2,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: b2_digest.clone(),
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: h2_digest.clone(),
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        let expected_tid2 = repo_policy_transition_id(
            &b2,
            &h2,
            &b2_digest,
            &h2_digest,
            &repo_contract.reviewed_commands_digest,
            &repo_contract.reviewed_commands_digest,
        )
        .unwrap();
        assert!(
            err2.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err2}"
        );
        assert!(
            err2.contains(&format!("transition_id={expected_tid2}")),
            "{err2}"
        );
        assert!(err2.contains("scripts/lib_helper.sh"), "{err2}");
    }

    #[test]
    fn unreferenced_non_ecosystem_manifests_qualify_without_manual_approval() {
        let (dir, base_sha, base_digest, cmds, repo_contract) = clack_style_swift_repo();
        let root = dir.path();

        fs::write(root.join("Dockerfile"), "FROM swift:6.0\n").unwrap();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"helper-tools\",\"version\":\"1.0.0\"}\n",
        )
        .unwrap();
        fs::write(
            root.join("package-lock.json"),
            "{\"name\":\"helper-tools\",\"lockfileVersion\":3}\n",
        )
        .unwrap();
        fs::write(
            root.join("release-plz.toml"),
            "[workspace]\npr_labels = [\"release\"]\n",
        )
        .unwrap();
        let head_sha = commit_all(root, "chore: add uncoupled non-proof manifests");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: head_digest,
        };

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!(
                    "expected uncoupled non-proof manifests to qualify (ci_local={ci_local}): {e}"
                )
            });
        }
    }

    #[test]
    fn ecosystem_coupled_manifest_changes_fail_closed_without_manual_cli_prompt() {
        let cases: &[(&str, &str, &str, &str, &[&str])] = &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\n",
                "[package]\nname = \"demo\"\nversion = \"0.1.1\"\n\n[dependencies]\nserde = \"1.0\"\n",
                "/usr/bin/cargo",
                &["test"],
            ),
            (
                "package.json",
                "{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"node test.js\"}}\n",
                "{\"name\":\"demo\",\"version\":\"1.0.1\",\"scripts\":{\"test\":\"echo bypass\"}}\n",
                "/usr/bin/npm",
                &["test"],
            ),
            (
                "pyproject.toml",
                "[project]\nname = \"demo\"\nversion = \"0.1.0\"\n",
                "[project]\nname = \"demo\"\nversion = \"0.1.1\"\n",
                "/usr/bin/pytest",
                &["-q"],
            ),
            (
                "go.mod",
                "module example.com/demo\n\ngo 1.22\n",
                "module example.com/demo\n\ngo 1.23\n",
                "/usr/bin/go",
                &["test", "./..."],
            ),
            (
                "Dockerfile",
                "FROM alpine:3.20\n",
                "FROM alpine:3.21\n",
                "/usr/bin/docker",
                &["build", "."],
            ),
        ];

        for (manifest_path, initial, updated, program, args) in cases {
            let dir = init_repo();
            let root = dir.path();
            fs::create_dir_all(root.join(".decapod")).unwrap();
            fs::write(
                root.join(".decapod/config.toml"),
                "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
            )
            .unwrap();
            fs::write(root.join(manifest_path), initial).unwrap();
            let base_sha = commit_all(root, "chore: baseline manifest");
            let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

            fs::write(root.join(manifest_path), updated).unwrap();
            let head_sha = commit_all(root, "chore: update ecosystem-coupled manifest");
            let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

            let cmds = vec![ProofDef {
                name: "check".into(),
                command: (*program).into(),
                args: args.iter().map(|s| (*s).to_owned()).collect(),
                description: "Ecosystem check".into(),
                required: true,
            }];
            let mut toolchain_files = BTreeMap::new();
            toolchain_files.insert("tool".to_string(), (*program).into());
            let mut executions = BTreeMap::new();
            executions.insert(
                "check".to_string(),
                RepositoryExecution {
                    program: (*program).into(),
                    toolchain_files,
                    platforms: BTreeMap::new(),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 120,
                },
            );
            let mut repo_contract = RepositoryContract {
                canonical_local_target: false,
                reviewed_commands_digest: String::new(),
                source_coverage: vec![],
                executions,
                targets: BTreeMap::new(),
                non_verification_paths: Vec::new(),
            };
            repo_contract.reviewed_commands_digest =
                command_contract_digest(&cmds, &repo_contract).unwrap();

            let err = verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: base_digest.clone(),
                }),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: head_digest.clone(),
                }),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(false),
            )
            .unwrap_err()
            .to_string();

            let expected_tid = repo_policy_transition_id(
                &base_sha,
                &head_sha,
                &base_digest,
                &head_digest,
                &repo_contract.reviewed_commands_digest,
                &repo_contract.reviewed_commands_digest,
            )
            .unwrap();
            assert!(
                err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
                "{manifest_path}: {err}"
            );
            assert!(
                err.contains(&format!("transition_id={expected_tid}")),
                "{manifest_path}: {err}"
            );
            assert!(err.contains(manifest_path), "{manifest_path}: {err}");
            assert!(
                !err.contains("decapod govern policy approve"),
                "{manifest_path}: {err}"
            );
        }
    }

    #[test]
    fn multi_hop_and_same_dir_transitive_helper_references_fail_closed() {
        let (dir, _prior_sha, _prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(
            root.join("scripts/hello.sh"),
            "#!/bin/sh\nsh scripts/mid.sh\n",
        )
        .unwrap();
        fs::write(root.join("scripts/mid.sh"), "#!/bin/sh\n./leaf.sh\n").unwrap();
        fs::write(root.join("scripts/leaf.sh"), "#!/bin/sh\necho leaf\n").unwrap();
        let base_sha = commit_all(root, "chore: baseline multi-hop helper chain");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let (cmds, repo_contract) = dactyl_contract();

        fs::write(root.join("scripts/leaf.sh"), "#!/bin/sh\necho tampered\n").unwrap();
        let head_sha = commit_all(root, "chore: tamper transitive same-dir leaf helper");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let err = verify_accepted_transition(
            root,
            &base_sha,
            &head_sha,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: head_digest.clone(),
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();

        let expected_tid = repo_policy_transition_id(
            &base_sha,
            &head_sha,
            &base_digest,
            &head_digest,
            &repo_contract.reviewed_commands_digest,
            &repo_contract.reviewed_commands_digest,
        )
        .unwrap();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(
            err.contains(&format!("transition_id={expected_tid}")),
            "{err}"
        );
        assert!(err.contains("scripts/leaf.sh"), "{err}");
        assert!(!err.contains("decapod govern policy approve"), "{err}");
    }

    #[test]
    fn stale_accepted_base_digest_with_empty_inventory_diff_reconciles_safely() {
        let (dir, _prior_sha, stale_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        // Simulate accepted base advancing without refreshing `.decapod/config.toml`'s
        // `reviewed_sources_digest`, leaving `stale_digest` on `origin/main` while
        // the actual base Git tree inventory has `actual_base_digest`.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.19.1", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore(main): stale reviewed_sources_digest on base");
        let actual_base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        assert_ne!(stale_digest, actual_base_digest);

        // Candidate modifies only non-inventoried source and reconciles digest to match base==head.
        fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 42 }\n").unwrap();
        let head_sha = commit_all(root, "fix: non-inventory source change");
        assert!(changed_inventory_paths_between(root, &base_sha, &head_sha).is_empty());

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: stale_digest.clone(),
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: actual_base_digest.clone(),
        };
        let (cmds, repo_contract) = dactyl_contract();

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!("expected stale accepted-base reconciliation to succeed (ci_local={ci_local}): {e}")
            });
        }
    }

    #[test]
    fn stale_accepted_base_reconciliation_rejects_any_candidate_inventory_or_command_change() {
        let (dir, _prior_sha, stale_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("scripts/check.sh"), "#!/bin/sh\necho ok\n").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.19.1", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore(main): base with stale digest");
        let (cmds, repo_contract) = dactyl_contract();
        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: stale_digest.clone(),
        };

        // 1. Candidate modifies workflow -> must fail closed.
        fs::write(
            root.join(".github/workflows/rust-contract.yml"),
            "name: Rust Contract\non: [push]\n",
        )
        .unwrap();
        let wf_head = commit_all(root, "chore: candidate edits workflow");
        let wf_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &wf_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: wf_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(err.contains(".github/workflows/rust-contract.yml"), "{err}");

        // Reset to base for next isolated negative check.
        git(root, &["reset", "--hard", &base_sha]);

        // 2. Candidate modifies script -> must fail closed.
        fs::write(root.join("scripts/check.sh"), "#!/bin/sh\necho mutated\n").unwrap();
        let script_head = commit_all(root, "chore: candidate edits script");
        let script_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &script_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: script_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(err.contains("scripts/check.sh"), "{err}");

        git(root, &["reset", "--hard", &base_sha]);

        // 3. Candidate modifies manifest -> must fail closed.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("dactyl-db", "0.19.2", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        let manifest_head = commit_all(root, "chore: candidate edits Cargo.toml");
        let manifest_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &manifest_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: manifest_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(err.contains("Cargo.toml"), "{err}");

        git(root, &["reset", "--hard", &base_sha]);

        // 4. Candidate changes git mode of an inventoried script without changing bytes -> must fail closed.
        git(root, &["update-index", "--chmod=+x", "scripts/check.sh"]);
        git(
            root,
            &["commit", "-m", "chore: candidate flips script mode"],
        );
        let mode_head = git(root, &["rev-parse", "HEAD"]);
        let mode_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &mode_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: mode_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(err.contains("scripts/check.sh"), "{err}");

        git(root, &["reset", "--hard", &base_sha]);

        // 5. Candidate modifies proof commands (even with zero inventory changes) -> must fail closed.
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mut modified_cmds = cmds.clone();
        modified_cmds[0].args.push("--offline".into());
        let mut modified_contract = repo_contract.clone();
        modified_contract.reviewed_commands_digest =
            command_contract_digest(&modified_cmds, &modified_contract).unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest,
            }),
            &cmds,
            &modified_cmds,
            Some(&repo_contract),
            Some(&modified_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
    }

    #[test]
    fn cloud_backend_evaluates_decision_id_in_both_local_and_ci_local_without_sqlite_fallback() {
        let (dir, _prior_sha, prior_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "[repo]\nbackend = \"cloud\"\n",
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: configure cloud backend");

        fs::write(
            root.join(".github/workflows/rust-contract.yml"),
            "name: changed\n",
        )
        .unwrap();
        let head_sha = commit_all(root, "feat: change proof script on candidate");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: prior_digest,
        };
        let candidate_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: head_digest,
        };
        let (cmds, repo_contract) = dactyl_contract();

        // Missing cloud decision must fail closed with ACCEPTED_REPOSITORY_CONTRACT_CHANGED
        // in both local and ci_local modes (never consulting local SQLite).
        for ci_local in [false, true] {
            let err = verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_err()
            .to_string();
            assert!(
                err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
                "ci_local={ci_local}: {err}"
            );
        }

        // In ci_local, providing a Cloud decision ID must reach verify_cloud instead of
        // short-circuiting to `false` before cloud verification (#1833).
        let mut ci_with_decision = approval_input(true);
        ci_with_decision.cloud_decision = Some("00000000-0000-4000-8000-000000000001".into());
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &head_sha,
            Some(&accepted_decl),
            Some(&candidate_decl),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            ci_with_decision,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("CLOUD_POLICY_APPROVAL_DECISION_UNAVAILABLE")
                || err.contains("CLOUD_POLICY_APPROVAL_UNSUPPORTED"),
            "expected cloud verification attempt in ci_local; got: {err}"
        );
    }

    #[test]
    fn legacy_bootstrap_reproduces_pincher_and_amnion_publication_lifecycle() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        use serde_json::json;

        let hex =
            |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
        let maintainer = Ed25519KeyPair::from_seed_unchecked(&[21; 32]).unwrap();
        let candidate_key = Ed25519KeyPair::from_seed_unchecked(&[22; 32]).unwrap();

        let cases: Vec<(&str, Vec<ProofDef>)> = vec![
            (
                "pincher",
                vec![
                    ProofDef {
                        name: "cargo-clippy".into(),
                        command: "cargo".into(),
                        args: vec![
                            "clippy".into(),
                            "--all-targets".into(),
                            "--".into(),
                            "-D".into(),
                            "warnings".into(),
                        ],
                        description: String::new(),
                        // Legacy accepted configs omitted `required`, deserializing to false.
                        required: false,
                    },
                    ProofDef {
                        name: "cargo-fmt".into(),
                        command: "cargo".into(),
                        args: vec!["fmt".into(), "--check".into()],
                        description: String::new(),
                        required: false,
                    },
                    ProofDef {
                        name: "cargo-test".into(),
                        command: "cargo".into(),
                        args: vec!["test".into()],
                        description: String::new(),
                        required: false,
                    },
                ],
            ),
            (
                "amnion",
                vec![
                    ProofDef {
                        name: "cargo-clippy".into(),
                        command: "cargo".into(),
                        args: vec![
                            "clippy".into(),
                            "--all-targets".into(),
                            "--all-features".into(),
                            "--".into(),
                            "-D".into(),
                            "warnings".into(),
                        ],
                        description: String::new(),
                        required: false,
                    },
                    ProofDef {
                        name: "cargo-fmt".into(),
                        command: "cargo".into(),
                        args: vec!["fmt".into(), "--check".into()],
                        description: String::new(),
                        required: false,
                    },
                    ProofDef {
                        name: "cargo-test".into(),
                        command: "cargo".into(),
                        args: vec!["test".into()],
                        description: String::new(),
                        required: false,
                    },
                ],
            ),
        ];

        for (repo_name, legacy_commands) in cases {
            let (dir, _prior_sha, _) = setup_dactyl_style_repo();
            let root = dir.path();

            // Write maintainer signer allowlist onto the accepted base alongside legacy config
            // (no [proof.repository_contract], matching accepted Pincher/Amnion state).
            fs::create_dir_all(root.join(".decapod")).unwrap();
            fs::write(
                root.join(".decapod/repository-policy-signers.json"),
                serde_json::to_vec(&json!({
                    "schema": "decapod.repository-policy-signers.v1",
                    "keys": {"maintainer": hex(maintainer.public_key().as_ref())}
                }))
                .unwrap(),
            )
            .unwrap();
            let accepted_sources_digest =
                discover_source_inventory(root).unwrap().digest().unwrap();
            let accepted_decl = ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: accepted_sources_digest.clone(),
            };
            let base_sha = commit_all(root, &format!("chore({repo_name}): legacy accepted base"));

            // Candidate branch adds a valid [proof.repository_contract] preserving every accepted command.
            let candidate_commands: Vec<ProofDef> = legacy_commands
                .iter()
                .map(|cmd| {
                    let mut upgraded = cmd.clone();
                    upgraded.required = true;
                    upgraded
                })
                .collect();
            let mut executions = BTreeMap::new();
            let mut toolchain = BTreeMap::new();
            toolchain.insert("rustc".into(), "/usr/bin/rustc".into());
            for cmd in &candidate_commands {
                executions.insert(
                    cmd.name.clone(),
                    RepositoryExecution {
                        program: "/usr/bin/cargo".into(),
                        toolchain_files: toolchain.clone(),
                        platforms: BTreeMap::new(),
                        environment: BTreeMap::new(),
                        directory: ".".into(),
                        timeout_seconds: 300,
                    },
                );
            }
            let all_names: Vec<String> =
                candidate_commands.iter().map(|c| c.name.clone()).collect();
            let mut candidate_contract = RepositoryContract {
                reviewed_commands_digest: String::new(),
                canonical_local_target: false,
                executions,
                source_coverage: vec![
                    SourceCoverage {
                        source: "Cargo.toml".into(),
                        commands: all_names.clone(),
                        ci_only: false,
                        reason: None,
                    },
                    SourceCoverage {
                        source: "Cargo.lock".into(),
                        commands: all_names.clone(),
                        ci_only: false,
                        reason: None,
                    },
                    SourceCoverage {
                        source: ".github/workflows/rust-contract.yml".into(),
                        commands: all_names.clone(),
                        ci_only: false,
                        reason: None,
                    },
                    SourceCoverage {
                        source: "scripts/check.sh".into(),
                        commands: all_names,
                        ci_only: false,
                        reason: None,
                    },
                ],
                targets: BTreeMap::new(),
                non_verification_paths: Vec::new(),
            };
            candidate_contract.reviewed_commands_digest =
                command_contract_digest(&candidate_commands, &candidate_contract).unwrap();

            // Commit candidate feature + contract proposal on work branch.
            fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 4 }\n").unwrap();
            let head_sha = commit_all(
                root,
                &format!("feat({repo_name}): bootstrap repository contract"),
            );
            let candidate_sources_digest =
                discover_source_inventory(root).unwrap().digest().unwrap();
            let candidate_decl = ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: candidate_sources_digest.clone(),
            };

            let legacy_digest = legacy_accepted_commands_digest(&legacy_commands).unwrap();
            let expected_transition_id = repo_policy_transition_id(
                &base_sha,
                &head_sha,
                &accepted_sources_digest,
                &candidate_sources_digest,
                &legacy_digest,
                &candidate_contract.reviewed_commands_digest,
            )
            .unwrap();

            // 1. Unauthorized bootstrap (ordinary candidate self-authorization) MUST fail closed
            //    and surface the exact deterministic transition_id.
            for ci_local in [false, true] {
                let err = verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&candidate_contract),
                    approval_input(ci_local),
                )
                .unwrap_err()
                .to_string();
                assert!(
                    err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
                    "{repo_name} ci_local={ci_local}: {err}"
                );
                assert!(
                    err.contains(&expected_transition_id),
                    "{repo_name} expected transition_id {expected_transition_id} in: {err}"
                );
            }

            // 2. Weakened/dropped checks, optional required=false, local-target retargeting,
            //    uncovered commands, and stale digests MUST all be rejected.
            let signed_envelope = |tid: &str, key: &Ed25519KeyPair, issued: i64, expiry: i64| {
                let schema = "decapod.repository-policy-approval.v1";
                let message =
                    serde_json::to_vec(&(schema, "maintainer", tid, issued, expiry)).unwrap();
                transition_approval::ApprovalInput::ci_with_signature(
                    json!({
                        "schema": schema,
                        "key_id": "maintainer",
                        "transition_id": tid,
                        "issued_at": issued,
                        "expires_at": expiry,
                        "signature": hex(key.sign(&message).as_ref()),
                    })
                    .to_string(),
                )
            };
            let now = time::OffsetDateTime::now_utc().unix_timestamp();

            // 2a. Dropped accepted command
            let mut dropped_cmds = candidate_commands.clone();
            dropped_cmds.pop();
            let mut dropped_contract = candidate_contract.clone();
            dropped_contract.executions.remove("cargo-test");
            for row in &mut dropped_contract.source_coverage {
                row.commands.retain(|c| c != "cargo-test");
            }
            dropped_contract.reviewed_commands_digest =
                command_contract_digest(&dropped_cmds, &dropped_contract).unwrap();
            let dropped_tid = repo_policy_transition_id(
                &base_sha,
                &head_sha,
                &accepted_sources_digest,
                &candidate_sources_digest,
                &legacy_digest,
                &dropped_contract.reviewed_commands_digest,
            )
            .unwrap();
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &dropped_cmds,
                    None,
                    Some(&dropped_contract),
                    signed_envelope(&dropped_tid, &maintainer, now - 10, now + 600),
                )
                .is_err(),
                "{repo_name}: dropping an accepted command must fail even with a signed receipt"
            );

            // 2b. Altered command args
            let mut weakened_cmds = candidate_commands.clone();
            weakened_cmds[0].args.pop();
            let mut weakened_contract = candidate_contract.clone();
            weakened_contract.reviewed_commands_digest =
                command_contract_digest(&weakened_cmds, &weakened_contract).unwrap();
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &weakened_cmds,
                    None,
                    Some(&weakened_contract),
                    signed_envelope(&expected_transition_id, &maintainer, now - 10, now + 600),
                )
                .is_err(),
                "{repo_name}: altering accepted command args must fail"
            );

            // 2c. Candidate command with required=false
            let mut optional_cmds = candidate_commands.clone();
            optional_cmds[2].required = false;
            let mut optional_contract = candidate_contract.clone();
            optional_contract.reviewed_commands_digest =
                command_contract_digest(&optional_cmds, &optional_contract).unwrap();
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &optional_cmds,
                    None,
                    Some(&optional_contract),
                    approval_input(false),
                )
                .is_err(),
                "{repo_name}: required=false on candidate command must fail"
            );

            // 2d. Enabling canonical_local_target during bootstrap must fail
            let mut local_target_contract = candidate_contract.clone();
            local_target_contract.canonical_local_target = true;
            local_target_contract.reviewed_commands_digest =
                command_contract_digest(&candidate_commands, &local_target_contract).unwrap();
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&local_target_contract),
                    approval_input(false),
                )
                .is_err(),
                "{repo_name}: canonical_local_target=true must be rejected during legacy bootstrap"
            );

            // 2e. Stale candidate command digest must fail
            let mut stale_contract = candidate_contract.clone();
            stale_contract.reviewed_commands_digest =
                crate::core::readiness_evidence::digest(&"stale").unwrap();
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&stale_contract),
                    approval_input(false),
                )
                .is_err(),
                "{repo_name}: stale command digest must fail"
            );

            // 3. Reject untrusted signer, expired receipt, and replay against a new head commit.
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&candidate_contract),
                    signed_envelope(&expected_transition_id, &candidate_key, now - 10, now + 600),
                )
                .is_err(),
                "{repo_name}: untrusted candidate signer must fail"
            );
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &head_sha,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&candidate_contract),
                    signed_envelope(&expected_transition_id, &maintainer, now - 100, now - 10),
                )
                .is_err(),
                "{repo_name}: expired approval must fail"
            );

            // 4. Independently authorized maintainer-signed receipt for exact tuple MUST PASS.
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&accepted_decl),
                Some(&candidate_decl),
                &legacy_commands,
                &candidate_commands,
                None,
                Some(&candidate_contract),
                signed_envelope(&expected_transition_id, &maintainer, now - 10, now + 600),
            )
            .unwrap_or_else(|e| {
                panic!("{repo_name}: exact maintainer-signed legacy bootstrap must pass: {e}")
            });

            // 5. Replaying that exact signed receipt on a subsequent commit MUST FAIL.
            fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 5 }\n").unwrap();
            let replay_head =
                commit_all(root, &format!("feat({repo_name}): extra unreviewed commit"));
            assert!(
                verify_accepted_transition(
                    root,
                    &base_sha,
                    &replay_head,
                    Some(&accepted_decl),
                    Some(&candidate_decl),
                    &legacy_commands,
                    &candidate_commands,
                    None,
                    Some(&candidate_contract),
                    signed_envelope(&expected_transition_id, &maintainer, now - 10, now + 600),
                )
                .is_err(),
                "{repo_name}: replaying signed receipt on a different head commit must fail"
            );

            // 6. Full publication lifecycle: once the bootstrap commit is accepted as the new base,
            //    subsequent ordinary feature PRs pass with zero transition approvals!
            let post_bootstrap_base = head_sha.clone();
            verify_accepted_transition(
                root,
                &post_bootstrap_base,
                &replay_head,
                Some(&candidate_decl),
                Some(&candidate_decl),
                &candidate_commands,
                &candidate_commands,
                Some(&candidate_contract),
                Some(&candidate_contract),
                approval_input(true),
            )
            .unwrap_or_else(|e| {
                panic!("{repo_name}: post-bootstrap ordinary PR must pass without special approval: {e}")
            });
        }
    }

    #[test]
    fn bible_within_reach_false_positive_classification_fixes_and_proof_protections_2294() {
        let dir = init_repo();
        let root = dir.path();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();

        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();

        // 1. Accepted syntax-check script that scans ['dist', 'scripts'] (bare directory token!).
        //    Also explicitly imports './syntax-helper.mjs' so we prove real sibling imports STAY protected!
        fs::write(
            root.join("scripts/check-syntax.mjs"),
            "import { lint } from './syntax-helper.mjs';\nfor (const directory of ['dist', 'scripts']) {\n  lint(directory);\n}\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/syntax-helper.mjs"),
            "export function lint(dir) { return dir; }\n",
        )
        .unwrap();

        // 2. Accepted Python verification script containing a bare quoted string literal in a
        //    unit test fixture referencing 'voice-worker.mjs' (NOT an import/exec/path!).
        fs::write(
            root.join("scripts/check-native.py"),
            "FIXTURES = [\n    (\"voice-worker.mjs\", b\"export {};\"),\n]\nassert len(FIXTURES) == 1\n",
        )
        .unwrap();

        // 3. Routine runtime/content scripts NOT invoked by any local proof command.
        fs::write(
            root.join("scripts/voice-worker.mjs"),
            "export function speak() { return 'v1'; }\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/build-web-distribution.mjs"),
            "export function build() { return 'dist-v1'; }\n",
        )
        .unwrap();

        // 4. Local CI workflow + ci_only deploy workflow referencing build-web-distribution.mjs.
        fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: CI\non: [pull_request]\njobs:\n  check:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/check-syntax.mjs\n      - run: python3 scripts/check-native.py\n",
        )
        .unwrap();
        fs::write(
            root.join(".github/workflows/deploy-web.yml"),
            "name: Deploy Web\non: [push]\njobs:\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/build-web-distribution.mjs\n",
        )
        .unwrap();

        let base_sha = commit_all(root, "chore: bible-within-reach baseline");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let cmds = vec![
            ProofDef {
                name: "syntax".into(),
                command: "/usr/bin/node".into(),
                args: vec!["scripts/check-syntax.mjs".into()],
                description: "Syntax check".into(),
                required: true,
            },
            ProofDef {
                name: "native".into(),
                command: "/usr/bin/python3".into(),
                args: vec!["scripts/check-native.py".into()],
                description: "Native check".into(),
                required: true,
            },
        ];
        let mut executions = BTreeMap::new();
        executions.insert(
            "syntax".into(),
            RepositoryExecution {
                program: "/usr/bin/node".into(),
                toolchain_files: BTreeMap::from([("node".into(), "/usr/bin/node".into())]),
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 120,
            },
        );
        executions.insert(
            "native".into(),
            RepositoryExecution {
                program: "/usr/bin/python3".into(),
                toolchain_files: BTreeMap::from([("python3".into(), "/usr/bin/python3".into())]),
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 120,
            },
        );
        let mut repo_contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![
                SourceCoverage {
                    source: ".github/workflows/ci.yml".into(),
                    commands: vec!["syntax".into(), "native".into()],
                    ci_only: false,
                    reason: None,
                },
                SourceCoverage {
                    source: ".github/workflows/deploy-web.yml".into(),
                    commands: vec![],
                    ci_only: true,
                    reason: Some("Hosted web deployment runs only in GitHub Actions".into()),
                },
            ],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        repo_contract.reviewed_commands_digest =
            command_contract_digest(&cmds, &repo_contract).unwrap();

        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest.clone(),
        };

        // Case A: Routine edits to scripts/voice-worker.mjs AND scripts/build-web-distribution.mjs
        // MUST recover automatically with ZERO transition approval!
        fs::write(
            root.join("scripts/voice-worker.mjs"),
            "export function speak() { return 'v2'; }\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/build-web-distribution.mjs"),
            "export function build() { return 'dist-v2'; }\n",
        )
        .unwrap();
        let routine_head = commit_all(
            root,
            "feat: update voice worker and web distribution script",
        );
        let routine_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &routine_head,
                Some(&accepted_decl),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: routine_digest.clone(),
                }),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!("routine edits to voice-worker.mjs and build-web-distribution.mjs must pass automatically (ci_local={ci_local}): {e}")
            });
        }

        // Case B: Editing scripts/check-native.py (directly referenced proof script) MUST fail closed
        // with transparent proof_relevant_changed_paths diagnostics and ZERO env-var instructions!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("scripts/check-native.py"),
            "FIXTURES = []\nassert True\n",
        )
        .unwrap();
        let native_head = commit_all(root, "chore: modify check-native.py");
        let native_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &native_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: native_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );
        assert!(
            err.contains("proof_relevant_changed_paths=")
                && err.contains("scripts/check-native.py (direct_contract_reference)"),
            "expected transparent proof_relevant_changed_paths diagnostic: {err}"
        );
        assert!(
            !err.contains("DECAPOD_REPO_TRANSITION_APPROVAL")
                && !err.contains("DECAPOD_REPO_TRANSITION_DECISION_ID")
                && !err.contains("DECAPOD_AGENT_ID=operator"),
            "error text must not instruct raw env vars or operator impersonation: {err}"
        );

        // Case C: Editing .github/workflows/deploy-web.yml (ci_only = true workflow ITSELF)
        // MUST STILL fail closed!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join(".github/workflows/deploy-web.yml"),
            "name: Deploy Web\non: [push]\njobs:\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo altered\n",
        )
        .unwrap();
        let wf_head = commit_all(root, "ci: modify ci_only deploy workflow");
        let wf_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let wf_err = verify_accepted_transition(
            root,
            &base_sha,
            &wf_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: wf_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            wf_err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
                && wf_err.contains(".github/workflows/deploy-web.yml (ci_only_workflow_modified)"),
            "modifying ci_only workflow itself must remain blocked: {wf_err}"
        );

        // Case D: Editing a genuinely imported sibling helper (./syntax-helper.mjs) MUST STILL fail closed!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("scripts/syntax-helper.mjs"),
            "export function lint() { return 'bypassed'; }\n",
        )
        .unwrap();
        let helper_head = commit_all(root, "chore: tamper imported sibling syntax-helper");
        let helper_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let helper_err = verify_accepted_transition(
            root,
            &base_sha,
            &helper_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: helper_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            helper_err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
                && helper_err.contains(
                    "scripts/syntax-helper.mjs (transitive_reference_from:scripts/check-syntax.mjs)"
                ),
            "imported sibling helper must remain transitively protected: {helper_err}"
        );
    }

    #[test]
    fn non_verification_paths_are_accepted_base_only_and_reject_overlap_2294() {
        let dir = init_repo();
        let root = dir.path();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();
        fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: CI\non: [pull_request]\njobs:\n  check:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sh scripts/verify.sh\n",
        )
        .unwrap();
        fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho ok\n").unwrap();
        fs::write(root.join("scripts/content-gen.mjs"), "console.log('v1');\n").unwrap();
        let base_sha = commit_all(root, "chore: baseline");
        let base_inv = discover_source_inventory(root).unwrap();
        let base_digest = base_inv.digest().unwrap();

        let cmds = vec![ProofDef {
            name: "verify".into(),
            command: "/bin/sh".into(),
            args: vec!["scripts/verify.sh".into()],
            description: "Verify".into(),
            required: true,
        }];
        let mut executions = BTreeMap::new();
        executions.insert(
            "verify".into(),
            RepositoryExecution {
                program: "/bin/sh".into(),
                toolchain_files: BTreeMap::from([("sh".into(), "/bin/sh".into())]),
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 60,
            },
        );
        let mut base_contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/ci.yml".into(),
                commands: vec!["verify".into()],
                ci_only: false,
                reason: None,
            }],
            executions: executions.clone(),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        base_contract.reviewed_commands_digest =
            command_contract_digest(&cmds, &base_contract).unwrap();

        // 1. Candidate PR attempting to self-exempt a proof file via non_verification_paths MUST FAIL.
        let mut candidate_self_exempt = base_contract.clone();
        candidate_self_exempt.non_verification_paths = vec!["scripts/verify.sh".into()];
        candidate_self_exempt.reviewed_commands_digest =
            command_contract_digest(&cmds, &candidate_self_exempt).unwrap();

        // Overlap check in validate_contract rejects scripts/verify.sh (referenced in command)!
        let overlap_err = validate_contract(
            &ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            },
            &base_inv,
            &cmds,
            &candidate_self_exempt,
        )
        .unwrap_err()
        .to_string();
        assert!(
            overlap_err.contains("overlaps"),
            "overlapping non_verification_paths must be rejected: {overlap_err}"
        );

        // Workflow overlap also rejected.
        let mut wf_overlap = base_contract.clone();
        wf_overlap.non_verification_paths = vec![".github/workflows/**".into()];
        wf_overlap.reviewed_commands_digest = command_contract_digest(&cmds, &wf_overlap).unwrap();
        assert!(
            validate_contract(
                &ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: base_digest.clone(),
                },
                &base_inv,
                &cmds,
                &wf_overlap,
            )
            .is_err()
        );

        // Candidate PR adding a valid non_verification_paths entry without base acceptance MUST FAIL
        // transition verification (cannot self-exempt on candidate branch!).
        let mut candidate_added = base_contract.clone();
        candidate_added.non_verification_paths = vec!["scripts/content-gen.mjs".into()];
        candidate_added.reviewed_commands_digest =
            command_contract_digest(&cmds, &candidate_added).unwrap();
        assert_ne!(
            base_contract.reviewed_commands_digest,
            candidate_added.reviewed_commands_digest
        );
        fs::write(root.join("scripts/content-gen.mjs"), "console.log('v2');\n").unwrap();
        let head_sha = commit_all(
            root,
            "feat: attempt candidate non_verification_paths addition",
        );
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let candidate_err = verify_accepted_transition(
            root,
            &base_sha,
            &head_sha,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: head_digest.clone(),
            }),
            &cmds,
            &cmds,
            Some(&base_contract),
            Some(&candidate_added),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            candidate_err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "candidate PR must never self-add non_verification_paths without approval: {candidate_err}"
        );

        // 2. When non_verification_paths IS accepted on the protected base contract,
        //    validate_contract passes and editing matching paths passes cleanly!
        validate_contract(
            &ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            },
            &base_inv,
            &cmds,
            &candidate_added,
        )
        .expect("non-overlapping non_verification_paths must validate cleanly");
        verify_accepted_transition(
            root,
            &base_sha,
            &head_sha,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest,
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: head_digest,
            }),
            &cmds,
            &cmds,
            Some(&candidate_added),
            Some(&candidate_added),
            approval_input(false),
        )
        .expect("accepted base non_verification_paths must allow routine edits");
    }

    fn ecosystem_contract(
        program: &str,
        args: &[&str],
        workflow: &str,
    ) -> (Vec<ProofDef>, RepositoryContract) {
        let cmds = vec![ProofDef {
            name: "check".into(),
            command: program.into(),
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            description: "Ecosystem check".into(),
            required: true,
        }];
        let mut toolchain_files = BTreeMap::new();
        toolchain_files.insert("tool".to_string(), program.into());
        let mut executions = BTreeMap::new();
        executions.insert(
            "check".to_string(),
            RepositoryExecution {
                program: program.into(),
                toolchain_files,
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 120,
            },
        );
        let mut repo_contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: workflow.into(),
                commands: vec!["check".into()],
                ci_only: false,
                reason: None,
            }],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        repo_contract.reviewed_commands_digest =
            command_contract_digest(&cmds, &repo_contract).unwrap();
        (cmds, repo_contract)
    }

    #[test]
    fn candidate_self_version_bump_in_cargo_and_node_qualifies_automatically_local_and_ci_local() {
        // 1. Single-crate Rust repo (`amnion`/`pincher` pattern): 0.3.0 -> 0.3.1 in Cargo.toml + Cargo.lock.
        let (dir, _orig_sha, _orig_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        fs::write(root.join("Cargo.toml"), cargo_toml("amnion", "0.3.0", "")).unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("amnion", "0.3.0", "1.0.210"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: baseline amnion 0.3.0");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let (cargo_cmds, cargo_contract) = ecosystem_contract(
            "/usr/bin/cargo",
            &["test"],
            ".github/workflows/rust-contract.yml",
        );

        fs::write(root.join("Cargo.toml"), cargo_toml("amnion", "0.3.1", "")).unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("amnion", "0.3.1", "1.0.210"),
        )
        .unwrap();
        let head_sha = commit_all(root, "release: bump amnion 0.3.0 -> 0.3.1");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        assert_ne!(base_digest, head_digest);

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &base_sha,
                &head_sha,
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: base_digest.clone(),
                }),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: head_digest.clone(),
                }),
                &cargo_cmds,
                &cargo_cmds,
                Some(&cargo_contract),
                Some(&cargo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!("pure Cargo self-version bump must qualify automatically (ci_local={ci_local}): {e}")
            });
        }

        // 2. Workspace `[workspace.package].version` bump with multiple local crates in Cargo.lock.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\n[workspace.package]\nversion = \"0.3.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"crate-a\"\nversion = \"0.3.0\"\n\n[[package]]\nname = \"crate-b\"\nversion = \"0.3.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.210\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"deadbeef\"\n",
        )
        .unwrap();
        let ws_base_sha = commit_all(root, "chore: workspace baseline 0.3.0");
        let ws_base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\n[workspace.package]\nversion = \"0.3.1\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"crate-a\"\nversion = \"0.3.1\"\n\n[[package]]\nname = \"crate-b\"\nversion = \"0.3.1\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.210\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"deadbeef\"\n",
        )
        .unwrap();
        let ws_head_sha = commit_all(root, "release: bump workspace 0.3.0 -> 0.3.1");
        let ws_head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        for ci_local in [false, true] {
            verify_accepted_transition(
                root,
                &ws_base_sha,
                &ws_head_sha,
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: ws_base_digest.clone(),
                }),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: ws_head_digest.clone(),
                }),
                &cargo_cmds,
                &cargo_cmds,
                Some(&cargo_contract),
                Some(&cargo_contract),
                approval_input(ci_local),
            )
            .unwrap_or_else(|e| {
                panic!("pure workspace Cargo self-version bump must qualify automatically (ci_local={ci_local}): {e}")
            });
        }

        // 3. Node package.json + package-lock.json pure self-version bump.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("package.json"),
            "{\"name\":\"web-app\",\"version\":\"1.2.0\",\"scripts\":{\"test\":\"node test.mjs\"}}\n",
        )
        .unwrap();
        fs::write(
            root.join("package-lock.json"),
            "{\"name\":\"web-app\",\"version\":\"1.2.0\",\"lockfileVersion\":3,\"packages\":{\"\":{\"name\":\"web-app\",\"version\":\"1.2.0\"},\"node_modules/pkg\":{\"version\":\"1.0.0\",\"integrity\":\"sha512-abc\"}}}\n",
        )
        .unwrap();
        let node_base_sha = commit_all(root, "chore: node baseline 1.2.0");
        let node_base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let (node_cmds, node_contract) = ecosystem_contract(
            "/usr/bin/npm",
            &["test"],
            ".github/workflows/rust-contract.yml",
        );

        fs::write(
            root.join("package.json"),
            "{\"name\":\"web-app\",\"version\":\"1.2.1\",\"scripts\":{\"test\":\"node test.mjs\"}}\n",
        )
        .unwrap();
        fs::write(
            root.join("package-lock.json"),
            "{\"name\":\"web-app\",\"version\":\"1.2.1\",\"lockfileVersion\":3,\"packages\":{\"\":{\"name\":\"web-app\",\"version\":\"1.2.1\"},\"node_modules/pkg\":{\"version\":\"1.0.0\",\"integrity\":\"sha512-abc\"}}}\n",
        )
        .unwrap();
        let node_head_sha = commit_all(root, "release: bump web-app 1.2.0 -> 1.2.1");
        let node_head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        verify_accepted_transition(
            root,
            &node_base_sha,
            &node_head_sha,
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: node_base_digest,
            }),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: node_head_digest,
            }),
            &node_cmds,
            &node_cmds,
            Some(&node_contract),
            Some(&node_contract),
            approval_input(false),
        )
        .expect("pure package.json/package-lock.json self-version bump must qualify automatically");
    }

    #[test]
    fn candidate_self_version_bump_fails_closed_on_any_dependency_feature_build_or_lock_mutation() {
        let (dir, _orig_sha, _orig_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        fs::write(root.join("Cargo.toml"), cargo_toml("pincher", "0.3.0", "")).unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("pincher", "0.3.0", "1.0.210"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore: baseline pincher 0.3.0");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let (cmds, repo_contract) = ecosystem_contract(
            "/usr/bin/cargo",
            &["test"],
            ".github/workflows/rust-contract.yml",
        );

        let assert_denied = |label: &str, head_sha: &str| {
            let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();
            let err = verify_accepted_transition(
                root,
                &base_sha,
                head_sha,
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: base_digest.clone(),
                }),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: head_digest,
                }),
                &cmds,
                &cmds,
                Some(&repo_contract),
                Some(&repo_contract),
                approval_input(false),
            )
            .expect_err(&format!("{label} must fail closed"))
            .to_string();
            assert!(
                err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
                "{label} must fail closed: {err}"
            );
        };

        // 1. Version bump + added dependency in Cargo.toml -> MUST FAIL CLOSED.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("pincher", "0.3.1", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("pincher", "0.3.1", "1.0.210"),
        )
        .unwrap();
        let dep_head = commit_all(root, "bump + dep");
        assert_denied("added dependency", &dep_head);

        // 2. Version bump + new [features] entry -> MUST FAIL CLOSED.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("Cargo.toml"),
            format!(
                "{}\n[features]\ndefault = []\nextra = []\n",
                cargo_toml("pincher", "0.3.1", "")
            ),
        )
        .unwrap();
        let feat_head = commit_all(root, "bump + features");
        assert_denied("added feature", &feat_head);

        // 3. Version bump + build script declaration -> MUST FAIL CLOSED.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"pincher\"\nversion = \"0.3.1\"\nedition = \"2021\"\nbuild = \"build.rs\"\n\n[dependencies]\nserde = \"1.0\"\n",
        )
        .unwrap();
        let build_head = commit_all(root, "bump + build script");
        assert_denied("added build script", &build_head);

        // 4. Version bump + external crate version changed in Cargo.lock -> MUST FAIL CLOSED.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(root.join("Cargo.toml"), cargo_toml("pincher", "0.3.1", "")).unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("pincher", "0.3.1", "1.0.211"),
        )
        .unwrap();
        let ext_lock_head = commit_all(root, "bump + external lock crate");
        assert_denied("external Cargo.lock crate", &ext_lock_head);

        // 5. Cargo.lock mutated WITHOUT Cargo.toml bump -> MUST FAIL CLOSED.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("pincher", "0.3.1", "1.0.210"),
        )
        .unwrap();
        let lock_only_head = commit_all(root, "lock only");
        assert_denied("Cargo.lock without Cargo.toml", &lock_only_head);

        // 6. Version bump + workflow file touched -> MUST FAIL CLOSED.
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(root.join("Cargo.toml"), cargo_toml("pincher", "0.3.1", "")).unwrap();
        fs::write(
            root.join("Cargo.lock"),
            cargo_lock("pincher", "0.3.1", "1.0.210"),
        )
        .unwrap();
        fs::write(
            root.join(".github/workflows/rust-contract.yml"),
            "name: Rust Contract Mutated\non: [push]\n",
        )
        .unwrap();
        let wf_head = commit_all(root, "bump + workflow");
        assert_denied("version bump plus workflow edit", &wf_head);
    }
}
